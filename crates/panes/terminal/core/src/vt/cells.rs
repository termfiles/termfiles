//! Reading the emulator's cells and images into a [`Screen`].

use libghostty_vt::Terminal;
use libghostty_vt::error::Result as VtResult;
use libghostty_vt::kitty::graphics::{ImageFormat, PlacementIterator};
use libghostty_vt::render::{
    CellIteration, CellIterator, CursorVisualStyle, RowIterator, Snapshot,
};
use libghostty_vt::screen::CellWide;
use libghostty_vt::style::{RgbColor, StyleColor, Underline};
use libghostty_vt::terminal::{Point, PointCoordinate};
use termfiles_terminal_protocol::{
    Attrs, Cell, Cursor, CursorShape, Image, PixelFormat, Placement, Rgb8, Screen, SelectedSpan,
};

use super::{DEFAULT_BG, DEFAULT_CURSOR, DEFAULT_FG};

/// Copy the snapshot's visible grid into `screen`.
///
/// A free function rather than a method so the snapshot's borrow of the render
/// state does not collide with a second borrow of `Vt`.
pub(super) fn rebuild(
    snapshot: &Snapshot<'_, '_>,
    terminal: &Terminal<'_, '_>,
    text_buf: &mut String,
    screen: &mut Screen,
) -> VtResult<()> {
    let colors = snapshot.colors().ok();
    let (fg_default, bg_default, cursor_default) = match &colors {
        Some(colors) => (
            rgb8(colors.foreground),
            rgb8(colors.background),
            colors
                .cursor
                .map(rgb8)
                .unwrap_or_else(|| rgb8(colors.foreground)),
        ),
        None => (DEFAULT_FG, DEFAULT_BG, DEFAULT_CURSOR),
    };
    screen.background = bg_default;
    screen.foreground = fg_default;
    screen.cursor_color = cursor_default;

    let cols = snapshot.cols().unwrap_or(screen.cols).max(1);
    let rows = snapshot.rows().unwrap_or(screen.rows).max(1);
    if cols != screen.cols || rows != screen.rows {
        screen.cols = cols;
        screen.rows = rows;
        screen
            .cells
            .resize(cols as usize * rows as usize, Cell::default());
    }

    screen.selection.clear();
    copy_rows(snapshot, text_buf, screen, 0, usize::from(rows), 0)?;

    screen.cursor_cell = snapshot
        .cursor_viewport()
        .ok()
        .flatten()
        .map(|cursor| (cursor.x, cursor.y));
    screen.cursor = screen
        .cursor_cell
        .filter(|_| snapshot.cursor_visible().unwrap_or(false))
        .map(|(col, row)| Cursor {
            col,
            row,
            shape: cursor_shape(snapshot),
            // Not for the snapshot to say; see `Vt::update_screen`.
            blinking: false,
        });

    screen.images.clear();
    screen.placements.clear();
    if let Err(err) = collect_images(terminal, screen, None) {
        // A malformed image should not blank the text that shares the frame.
        log::warn!("failed to read kitty graphics: {err}");
        screen.images.clear();
        screen.placements.clear();
    }

    Ok(())
}

/// Copy `count` rows of the snapshot's grid, from its row `from`, into
/// `screen` from its row `at`, with what is selected in them.
pub(super) fn copy_rows(
    snapshot: &Snapshot<'_, '_>,
    text_buf: &mut String,
    screen: &mut Screen,
    from: usize,
    count: usize,
    at: usize,
) -> VtResult<()> {
    let colors = snapshot.colors().ok();
    let palette = colors.as_ref().map(|colors| &colors.palette);
    let (fg_default, bg_default) = (screen.foreground, screen.background);
    let cols = screen.cols;
    let rows = usize::from(screen.rows);

    // Allocated per snapshot rather than kept on `Vt`: they are only needed while
    // a frame is being rebuilt, and holding them on the struct would keep a
    // second mutable borrow of the render state alive across the snapshot's.
    let mut rows_iter = RowIterator::new()?;
    let mut cells_iter = CellIterator::new()?;
    let mut row_iter = rows_iter.update(snapshot)?;

    let mut read = 0usize;
    'rows: while let Some(row) = row_iter.next() {
        let index = read;
        read += 1;
        if index < from {
            continue;
        }
        if index >= from + count {
            break;
        }
        let row_index = at + index - from;
        if row_index >= rows {
            break;
        }
        let row_start = row_index * cols as usize;
        let selected = row.selection().ok().flatten();
        let mut cell_iter = cells_iter.update(row)?;
        let mut col_index = 0usize;
        while let Some(cell) = cell_iter.next() {
            if col_index >= cols as usize {
                break 'rows;
            }
            let slot = &mut screen.cells[row_start + col_index];
            if let Err(err) = fill_cell(cell, slot, text_buf, palette, fg_default, bg_default) {
                // A single unreadable cell should not blank the whole frame.
                log::warn!("read cell ({row_index},{col_index}) failed: {err}");
                *slot = Cell::default();
            }
            col_index += 1;
        }
        if let Some(range) = selected {
            let row = row_index as u16;
            let is_wide = |col| screen.cell(row, col).is_some_and(|cell| cell.width == 2);
            // Either half of a wide character is all of it.
            let before = range.start_x.checked_sub(1).filter(|&col| is_wide(col));
            let last = range.end_x + u16::from(is_wide(range.end_x));
            screen.selection.push(SelectedSpan {
                row,
                start: before.unwrap_or(range.start_x),
                end: (last + 1).min(cols),
            });
        }
    }
    Ok(())
}

/// The shape the cursor has now. DECSCUSR can ask for no others, so one
/// libghostty adds is drawn as the block terminals start with.
fn cursor_shape(snapshot: &Snapshot<'_, '_>) -> CursorShape {
    match snapshot.cursor_visual_style() {
        Ok(CursorVisualStyle::Bar) => CursorShape::Bar,
        Ok(CursorVisualStyle::Underline) => CursorShape::Underline,
        _ => CursorShape::Block,
    }
}

/// Copy the Kitty graphics images and their placements out of the terminal.
///
/// Everything is snapped into plain data here: the handles borrow the terminal,
/// and the painter must not inherit that borrow (it runs in a different phase,
/// after the emulator may have been fed again).
///
/// Both the image data and the placement geometry are copied every dirty frame.
/// That looks wasteful — an image can be a megabyte — but images are re-read
/// only when libghostty says the screen is dirty, and a placement moves on every
/// scroll, so there is no cheap per-image staleness signal to key off without
/// caching that would itself have to be invalidated. The upload on the painter's
/// side is cached by image id instead, which is where the real per-frame cost
/// would be.
///
/// `run` is the rows of the viewport to take them from, for a view put together
/// from several: the first, how many, and the row of `screen` they go to. With
/// `None` the viewport is the view.
pub(super) fn collect_images(
    terminal: &Terminal<'_, '_>,
    screen: &mut Screen,
    run: Option<(usize, usize, usize)>,
) -> VtResult<()> {
    let Ok(graphics) = terminal.kitty_graphics() else {
        // No storage on the active screen: nothing was ever transmitted.
        return Ok(());
    };
    // The rows of the viewport in question, how far they are moved, and
    // where they are cut off.
    let (first, end, moved, clip) = match run {
        Some((from, count, at)) => (
            from as i32,
            (from + count) as i32,
            at as i32 - from as i32,
            Some((at as u16, (at + count) as u16)),
        ),
        None => (0, i32::from(screen.rows), 0, None),
    };

    let mut iter = PlacementIterator::new()?;
    let mut placements = iter.update(&graphics)?;
    while let Some(placement) = placements.next() {
        let image_id = placement.image_id()?;
        let Some(image) = graphics.image(image_id) else {
            continue;
        };

        // Fully off-screen placements have no position; the rows that remain
        // visible are handled below by clipping against the viewport.
        let Ok(Some(pos)) = placement.viewport_pos(&image, terminal) else {
            continue;
        };
        let Ok(size) = placement.grid_size(&image, terminal) else {
            continue;
        };
        let z = placement.z()?;

        // The image is collected whether or not the placement is visible: an
        // image that has scrolled off is still in the storage, and the painter
        // keys its texture cache on this list. Filtering it out here would drop
        // and re-upload the texture as it scrolls back in.
        if !screen.images.iter().any(|existing| existing.id == image_id) {
            screen.images.push(Image {
                id: image_id,
                data: image.data()?.to_vec(),
                width: image.width()?,
                height: image.height()?,
                format: pixel_format(image.format()?),
                generation: image.generation()?,
            });
        }

        // The protocol allows a placement to extend past the viewport. Keep its
        // full grid size and true origin: the painter draws it at that size and
        // masks the overflow, so the visible cells stay aligned with the text.
        // A placement that is fully off-screen is the one case not worth a draw.
        if pos.col + size.cols as i32 <= 0
            || pos.row + size.rows as i32 <= first
            || pos.col >= i32::from(screen.cols)
            || pos.row >= end
        {
            continue;
        }

        screen.placements.push(Placement {
            image: image_id,
            col: pos.col,
            row: pos.row + moved,
            cols: size.cols,
            rows: size.rows,
            z,
            clip,
        });
    }

    // Deterministic draw order: the painter relies on this being sorted by z.
    screen.placements.sort_by_key(|placement| placement.z);
    Ok(())
}

/// Map libghostty's image format onto the crate's.
///
/// `Png` appears when the terminal kept the encoded payload instead of decoding
/// it — only when no decoder is installed, which [`super::Vt::new`] prevents — so it is
/// treated as RGBA, the format `render_image` would have produced. The wildcard
/// is required because the upstream enum is `#[non_exhaustive]`; an unknown
/// format is handled as RGBA, and `render_image` normalizes whatever arrives.
fn pixel_format(format: ImageFormat) -> PixelFormat {
    match format {
        ImageFormat::Rgb => PixelFormat::Rgb,
        ImageFormat::GrayAlpha => PixelFormat::GrayAlpha,
        ImageFormat::Gray => PixelFormat::Gray,
        _ => PixelFormat::Rgba,
    }
}

fn fill_cell(
    cell: &CellIteration<'_, '_>,
    slot: &mut Cell,
    text_buf: &mut String,
    palette: Option<&[RgbColor; 256]>,
    fg_default: Rgb8,
    bg_default: Rgb8,
) -> VtResult<()> {
    // The render-state cell exposes style and resolved colors, but not the
    // wide/spacer flag; that only lives on the raw cell.
    let wide = cell.raw_cell()?.wide()?;

    text_buf.clear();
    cell.graphemes_utf8(text_buf)?;

    let style = cell.style().unwrap_or_default();
    // libghostty resolves the effective color itself; the style's own color is
    // the fallback for cells where it hands back nothing.
    let fg = cell
        .fg_color()?
        .map(rgb8)
        .or_else(|| resolve(style.fg_color, palette))
        .or(Some(fg_default));
    let bg = cell
        .bg_color()?
        .map(rgb8)
        .or_else(|| resolve(style.bg_color, palette))
        // Keeping the terminal's own background as `None` lets the painter use
        // one backdrop rect instead of a quad per cell.
        .filter(|bg| *bg != bg_default);

    slot.text.clear();
    slot.text.push_str(text_buf);
    slot.fg = fg;
    slot.bg = bg;
    slot.width = width_of(wide);
    slot.attrs = attrs_of(&style);
    Ok(())
}

/// Row `y` of the screen, one of those just below the view, which are
/// drawn partly.
///
/// The render state only covers the visible rows, so this row is read cell
/// by cell through grid references. libghostty warns that this is too slow
/// for a whole screen, but two rows per rebuild are fine.
pub(super) fn read_row(
    terminal: &Terminal<'_, '_>,
    palette: Option<&[RgbColor; 256]>,
    screen: &Screen,
    y: usize,
) -> Vec<Cell> {
    let mut row = Vec::with_capacity(usize::from(screen.cols));
    let Ok(y) = u32::try_from(y) else {
        return row;
    };
    let (fg_default, bg_default) = (screen.foreground, screen.background);
    let mut chars = ['\0'; 16];
    for x in 0..screen.cols {
        let mut slot = Cell::default();
        let grid = terminal.grid_ref(Point::Screen(PointCoordinate { x, y }));
        let filled = grid.and_then(|grid| {
            let wide = grid.cell()?.wide()?;
            let style = grid.style().unwrap_or_default();
            // A cluster longer than the buffer keeps its first codepoints.
            let len = grid.graphemes(&mut chars).unwrap_or(chars.len());
            slot.text = chars[..len].iter().collect();
            slot.fg = resolve(style.fg_color, palette).or(Some(fg_default));
            slot.bg = resolve(style.bg_color, palette).filter(|bg| *bg != bg_default);
            slot.width = width_of(wide);
            slot.attrs = attrs_of(&style);
            Ok(())
        });
        if let Err(err) = filled {
            log::warn!("read cell ({y},{x}) below the view failed: {err}");
            slot = Cell::default();
        }
        row.push(slot);
    }
    row
}

/// The columns a cell takes: a wide character's spacer takes none.
fn width_of(wide: CellWide) -> u8 {
    match wide {
        CellWide::Wide => 2,
        CellWide::SpacerTail | CellWide::SpacerHead => 0,
        CellWide::Narrow => 1,
    }
}

fn attrs_of(style: &libghostty_vt::style::Style) -> Attrs {
    Attrs {
        bold: style.bold,
        italic: style.italic,
        faint: style.faint,
        blink: style.blink,
        inverse: style.inverse,
        invisible: style.invisible,
        strikethrough: style.strikethrough,
        underline: style.underline != Underline::None,
    }
}

/// Resolve an emulator style color to concrete RGB.
fn resolve(color: StyleColor, palette: Option<&[RgbColor; 256]>) -> Option<Rgb8> {
    match color {
        StyleColor::None => None,
        StyleColor::Rgb(rgb) => Some(rgb8(rgb)),
        StyleColor::Palette(index) => palette
            .and_then(|palette| palette.get(index.0 as usize).copied())
            .map(rgb8),
    }
}

fn rgb8(color: RgbColor) -> Rgb8 {
    Rgb8::new(color.r, color.g, color.b)
}
