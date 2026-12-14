//! The listing as a grid: a tile to each entry, its icon over its name, as
//! many side by side as the pane is wide enough for.
//!
//! How many that is depends on the width the listing is given, which is
//! known only once the window is laid out: so the lines are made then, in
//! the [`canvas`] holding their place, and a pane drawn at a new width has
//! its tiles right in that same frame. Only the lines in view are made.
//!
//! A name is drawn on two lines at most. One that fits neither loses its
//! middle, keeping its start and its extension, and is told whole by a
//! tooltip.

use std::ops::Range;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Div, IntoElement, MouseButton, Pixels, Render, SharedString, Window,
    canvas, div, prelude::*, px, rgb, uniform_list,
};
use termfiles_files_protocol::{Entry, Row};

use super::entry::{Beside, Entries, NAME_MARK, marked_name, selector};
use super::{INSET, RADIUS};
use crate::style::FilesStyle;
use crate::viewport::{Lines, Viewport};

/// The narrowest a tile is. Those on a line share what is left over, so
/// they reach from one side of the pane to the other.
const TILE_WIDTH: f32 = 112.0;

/// The side of a tile's icon.
const TILE_ICON: f32 = 36.0;

/// The room around a tile's surface: half of what is between two.
const TILE_INSET: f32 = 2.0;

/// The room between a tile's surface and what is in it, above and below.
const TILE_PADDING: f32 = 8.0;

/// The same at its sides: less, as a name needs the width.
const TILE_SIDES: f32 = 4.0;

/// The room between a tile's icon and its name.
const NAME_GAP: f32 = 6.0;

/// The entries `shown`, as tiles drawn with `drawing`.
pub(super) fn grid(
    drawing: Entries,
    shown: Vec<Row>,
    entries: Arc<[Entry]>,
    viewport: &Viewport,
) -> impl IntoElement + use<> {
    let viewport = viewport.clone();
    canvas(
        move |bounds, window, cx| {
            let tiles = Tiles::fitting(bounds.size.width, drawing, window);
            viewport.lay_out(tiles.lines, tiles.drawing.picked.place_of_cursor());
            let mut lines = tile_lines(tiles, shown, entries, &viewport)
                .w(bounds.size.width)
                .h(bounds.size.height)
                .into_any_element();
            lines.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
            lines
        },
        |_, mut lines: AnyElement, window, cx| lines.paint(window, cx),
    )
    .w_full()
    .flex_1()
    .min_h_0()
}

/// The lines `tiles` make of the entries `shown`.
fn tile_lines(
    tiles: Tiles,
    shown: Vec<Row>,
    entries: Arc<[Entry]>,
    viewport: &Viewport,
) -> gpui::UniformList {
    let lines = tiles.lines;
    let beside_tiles = tiles.drawing.press_beside();
    uniform_list(
        "file-grid",
        shown.len().div_ceil(lines.across),
        move |range: Range<usize>, window: &mut Window, _cx: &mut App| {
            range
                .map(|line| {
                    let start = line * lines.across;
                    let end = (start + lines.across).min(shown.len());
                    div()
                        .flex()
                        .h(lines.height)
                        .px(lines.margin)
                        .children((start..end).filter_map(|place| {
                            let row = &shown[place];
                            let entry = entries.get(row.entry)?;
                            Some(tiles.tile(place - start, row, entry, window))
                        }))
                })
                .collect::<Vec<_>>()
        },
    )
    .track_scroll(&viewport.scroll)
    .on_mouse_down(MouseButton::Left, beside_tiles)
    .py(lines.padding)
}

/// What every tile of a frame is drawn with.
struct Tiles {
    drawing: Entries,
    lines: Lines,
    /// The width the tiles of a line share.
    width: Pixels,
    /// How tall a line of a name is.
    name_line: Pixels,
}

impl Tiles {
    /// The tiles for a listing `width` wide.
    fn fitting(width: Pixels, drawing: Entries, window: &Window) -> Self {
        let font_size = window.text_style().font_size.to_pixels(window.rem_size());
        let name_line = (font_size * 1.3).ceil();
        // The surfaces at either side under the header's ends.
        let margin = px(INSET - TILE_INSET);
        let width = (width - margin * 2.0).max(px(1.0));
        let height = px((TILE_INSET + TILE_PADDING) * 2.0 + TILE_ICON + NAME_GAP) + name_line * 2.0;
        Self {
            drawing,
            lines: Lines {
                across: ((width / px(TILE_WIDTH)) as usize).max(1),
                height,
                margin,
                padding: px(INSET - TILE_INSET),
            },
            width,
            name_line,
        }
    }

    /// How wide the tile in `column` is: an even share, but ending on a
    /// whole pixel, so that no surface is drawn blurred at its sides.
    fn width_of(&self, column: usize) -> Pixels {
        let edge =
            |column: usize| (self.width * (column as f32 / self.lines.across as f32)).round();
        edge(column + 1) - edge(column)
    }

    /// The tile of `entry`, shown as `row` in `column`.
    fn tile(
        &self,
        column: usize,
        row: &Row,
        entry: &Entry,
        window: &Window,
    ) -> impl IntoElement + use<> {
        let width = self.width_of(column);
        let tile = self
            .drawing
            .holder(
                "file-tile",
                row.entry,
                entry,
                Beside::default(),
                inset_in_tile,
            )
            .flex_none()
            .w(width)
            .h(self.lines.height)
            .px(px(TILE_INSET + TILE_SIDES))
            .py(px(TILE_INSET + TILE_PADDING))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(NAME_GAP))
            .child(self.drawing.icon(entry, TILE_ICON));
        if let Some(field) = self.drawing.field(entry) {
            return tile.child(div().w_full().flex().child(field));
        }
        let room = width - px((TILE_INSET + TILE_SIDES) * 2.0);
        let name = TileName::fitting(&entry.name, &row.marks, room, window);
        let style = self.drawing.style;
        let whole = name.cut.then(|| WholeName {
            name: entry.name.clone().into(),
            font: window.text_style().font_family,
            style,
        });
        tile.child(
            div()
                .w_full()
                .line_height(self.name_line)
                .text_center()
                .text_color(rgb(style.name_color(entry.kind)))
                .debug_selector(selector("file-name", &entry.path))
                .children(name.lines.into_iter().map(|(text, marks)| {
                    div()
                        .w_full()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis_middle()
                        .child(marked_name(&text, &marks))
                })),
        )
        .when_some(whole, |tile, whole| {
            tile.tooltip(move |_window, cx| cx.new(|_| whole.clone()).into())
        })
    }
}

/// What covers a tile but for the room around it.
fn inset_in_tile() -> Div {
    div().absolute().inset(px(TILE_INSET))
}

/// A name as a tile shows it.
#[derive(Debug, PartialEq)]
struct TileName {
    /// Its lines, one or two, each with the byte offsets into it of the
    /// characters the filter matched.
    lines: Vec<(String, Vec<usize>)>,
    /// Whether the second is too long, and so will be drawn without its
    /// middle.
    cut: bool,
}

impl TileName {
    /// `name`, with the characters at `marks` drawn in bold, in lines `room`
    /// wide.
    fn fitting(name: &str, marks: &[usize], room: Pixels, window: &Window) -> Self {
        // One line of text as gpui shapes it: a name can have a line break
        // in it, which is as long in bytes as the space drawn for it.
        let name = name.replace('\n', " ");
        let style = window.text_style();
        let bold = style.clone().highlight(NAME_MARK);
        let runs: Vec<_> = name
            .char_indices()
            .map(|(at, char)| {
                let style = if marks.contains(&at) { &bold } else { &style };
                style.to_run(char.len_utf8())
            })
            .collect();
        let size = style.font_size.to_pixels(window.rem_size());
        let shaped =
            window
                .text_system()
                .shape_line(SharedString::from(name.clone()), size, &runs, None);
        let fits = shaped.index_for_x(room).unwrap_or(name.len());
        Self::broken(&name, marks, fits, |at| {
            shaped.width - shaped.x_for_index(at) <= room
        })
    }

    /// `name` broken after the first `fits` bytes, which are what a line
    /// holds, or a little before, between two words, where the rest still
    /// fits a line of its own, as `rest_fits` tells of the rest from an
    /// offset.
    fn broken(name: &str, marks: &[usize], fits: usize, rest_fits: impl Fn(usize) -> bool) -> Self {
        // A space at the break would push its line off the middle.
        let line = |range: Range<usize>| {
            let text = &name[range.clone()];
            let start = range.start + text.len() - text.trim_start().len();
            let range = start..(start + text.trim().len());
            let marks = marks
                .iter()
                .filter(|at| range.contains(at))
                .map(|at| at - range.start)
                .collect();
            (name[range].to_string(), marks)
        };
        if fits >= name.len() {
            return Self {
                lines: vec![line(0..name.len())],
                cut: false,
            };
        }
        // At least a character, in a tile too narrow for one.
        let first = name.chars().next().map_or(0, char::len_utf8);
        let full = fits.max(first);
        let between_words = break_before(name, full).filter(|&at| rest_fits(at));
        let at = between_words.unwrap_or(full);
        Self {
            lines: vec![line(0..at), line(at..name.len())],
            cut: !rest_fits(at),
        }
    }
}

/// The last place up to `end` where `name` goes from one word to the next:
/// after a space, `-` or `_`, or before a dot, which starts what follows it
/// (an extension). Not in its first third, which would leave the line mostly
/// empty.
fn break_before(name: &str, end: usize) -> Option<usize> {
    (end / 3 + 1..=end)
        .rev()
        .filter(|&at| name.is_char_boundary(at))
        .find(|&at| name[..at].ends_with([' ', '-', '_']) || name[at..].starts_with('.'))
}

/// The tooltip of a tile whose name is cut: the whole of it.
#[derive(Clone)]
struct WholeName {
    name: SharedString,
    font: SharedString,
    style: FilesStyle,
}

impl Render for WholeName {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(480.0))
            .px_2()
            .py_1()
            .rounded(px(RADIUS))
            .shadow_md()
            .border_1()
            .border_color(rgb(self.style.border))
            .bg(rgb(self.style.selection))
            .font_family(self.font.clone())
            .text_sm()
            .text_color(rgb(self.style.text))
            .debug_selector(|| "file-whole-name".to_string())
            .child(self.name.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `name` in lines of `room` characters, each as wide as the next.
    fn broken(name: &str, marks: &[usize], room: usize) -> TileName {
        TileName::broken(name, marks, room.min(name.len()), |at| {
            name.len() - at <= room
        })
    }

    fn lines(name: &str, room: usize) -> Vec<String> {
        let name = broken(name, &[], room);
        name.lines.into_iter().map(|(line, _)| line).collect()
    }

    #[test]
    fn a_name_breaks_between_words_where_it_can() {
        assert_eq!(lines("short", 10), ["short"]);
        assert_eq!(lines("flake-module.nix", 13), ["flake-module", ".nix"]);
        assert_eq!(lines("holiday photos", 10), ["holiday", "photos"]);
        assert_eq!(lines("twenty one", 6), ["twenty", "one"]);
        assert_eq!(lines("node_modules", 10), ["node_", "modules"]);
        assert_eq!(lines("unbreakable", 7), ["unbreak", "able"]);
        assert_eq!(
            lines("a-wordwithoutend", 10),
            ["a-wordwith", "outend"],
            "not after the first two letters"
        );
    }

    #[test]
    fn a_name_too_long_for_two_lines_fills_the_first_and_is_cut() {
        let name = broken("one-two-three-four-five.txt", &[], 10);
        assert!(name.cut);
        assert_eq!(name.lines[0].0, "one-two-th");
        assert_eq!(
            name.lines[1].0, "ree-four-five.txt",
            "its middle goes later"
        );
        assert!(!broken("one-two-three.txt", &[], 10).cut);
    }

    #[test]
    fn what_the_filter_matched_stays_marked_across_the_break() {
        let name = broken("abc-defghi", &[1, 5], 6);
        assert_eq!(
            name.lines,
            [
                ("abc-".to_string(), vec![1]),
                ("defghi".to_string(), vec![1])
            ]
        );
    }
}
