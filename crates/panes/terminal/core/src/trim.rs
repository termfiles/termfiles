//! Dropping rows from the middle of the scrollback.
//!
//! libghostty lets go of the oldest rows only, so one long output pushes out
//! every command before it. [`drop_rows`] takes rows out of the middle: it
//! makes the emulator's screen so tall for a moment that it reaches back to
//! them, scrolls the part of it from there on up, and makes it as tall as it
//! was. The rows below move up as they are, with their styles and the marks
//! on them, and everything libghostty tracks in them with them.
//!
//! Scrolling takes a row out of each page below for every row dropped, some
//! microseconds, which a program printing short lines without end (`yes`)
//! makes hundreds of thousands of. So while rows come that fast they are
//! deleted instead where they can be (`CSI M`), which moves each row below
//! once, however many go. That forgets which rows wrap, and leaves what
//! libghostty tracks where it was: it is for an output with no such rows and
//! no images.
//!
//! **What can go wrong.** libghostty keeps rows in pages, and moving a row
//! into the page before fails where that has no room for the row's styles,
//! links or combined characters; unlike when they are printed, it is not made
//! larger. libghostty reports nothing, and rows are then lost and
//! doubled. Deleting makes it larger, but ends the whole program where a page
//! would have more links than one can. So [`Checked`] looks at the rows first,
//! and where they could come near what a new page has room for, those to keep
//! are printed again instead ([`crate::reprint`]), and the pages grow as they
//! do for any output. Reading the rows for that takes some ten microseconds
//! each, so it is done once, as they come. Which of the three it is to be is
//! [`way`].
//! `rows_are_kept_whole_however_much_is_in_them` checks them together.

use libghostty_vt::Terminal;
use libghostty_vt::error::Result as VtResult;
use libghostty_vt::fmt::{Format, Formatter, FormatterOptions};
use libghostty_vt::kitty::graphics::PlacementIterator;
use libghostty_vt::screen::{CellContentTag, TrackedGridRef};
use libghostty_vt::selection::Selection;
use libghostty_vt::style::Style;
use libghostty_vt::terminal::{Mode, Point, PointCoordinate, PointSpace, ScrollViewport};
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::ops::Range;

use crate::reprint::{self, Printed};
use crate::vt::tracked_row;

type Vt = Terminal<'static, 'static>;

/// How many cells a page of libghostty's holds (215 rows of 215 columns), a
/// little over.
const PAGE_CELLS: usize = 47_000;

/// How many styles there may be in as many rows as a page has. A page has
/// room for a hundred or so, and the rows moved into one can come from two
/// such runs of rows.
const STYLES: usize = 40;

/// How many runs of four code points the combined characters of as many rows
/// as a page has may take. A page has room for 512.
const COMBINED: usize = 128;

/// How rows are dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// They are scrolled up, a row at a time, and those below with them.
    Scroll,
    /// They are deleted, all at once.
    Delete,
    /// The rows below are printed again in their place.
    Reprint,
}

impl Way {
    /// Whether libghostty leaves what it tracks in the rows from the first
    /// dropped on where it was, not moving it with them: nothing but what
    /// [`drop_rows`] is given may be tracked there.
    pub fn leaves_tracked(self) -> bool {
        self != Self::Scroll
    }
}

/// How to drop `count` rows of the output that starts at row `first`, with
/// those that `allowed` says may be. `None` if they cannot be, for now.
pub fn way(
    terminal: &Vt,
    first: usize,
    count: usize,
    checked: &Checked,
    allowed: impl Fn(Way) -> bool,
) -> VtResult<Option<Way>> {
    if first + checked.rows() != terminal.scrollback_rows()? {
        return Ok(None);
    }
    let images = images_in(terminal, first..terminal.total_rows()?)?;
    let way = if !checked.fit(terminal, count)? {
        // An image would not be printed again.
        let keeps_images = images.iter().any(|&row| row >= first + count);
        (!keeps_images).then_some(Way::Reprint)
    } else if allowed(Way::Delete) && images.is_empty() && !checked.wraps(terminal, count)? {
        Some(Way::Delete)
    } else {
        Some(Way::Scroll)
    };
    Ok(way.filter(|&way| allowed(way)))
}

/// Take `count` rows out of the primary screen, which is the active one, from
/// row `first`, counted from the top of the scrollback. `cell` is a cell's
/// size in pixels, and `checked` what is known of the rows from `first` on.
/// No fewer than two rows can go.
///
/// `moved` is what the caller tracks in the rows from `first` on, each with
/// where it goes. `way` is what [`way`] chose. The viewport is to be at the
/// bottom. The output so far has to end between escape sequences, with the
/// cursor not at a prompt, and the rows dropped have to be in the scrollback.
///
/// Returns whether it did; nothing has changed when it did not. `Err` when it
/// has gone wrong on the way.
pub fn drop_rows(
    terminal: &mut Vt,
    first: usize,
    count: usize,
    cell: (u16, u16),
    checked: &mut Checked,
    moved: Vec<(&mut TrackedGridRef, PointCoordinate)>,
    way: Way,
) -> VtResult<bool> {
    let total = terminal.total_rows()?;
    let (cols, rows) = (terminal.cols()?, terminal.rows()?);
    let in_scrollback = first + count + usize::from(rows) <= total;
    // The row before `first` is the tall screen's top: scrolling a part of
    // the screen that starts at its top puts rows in the scrollback.
    let tall = (total + 1)
        .checked_sub(first)
        .and_then(|tall| u16::try_from(tall).ok());
    let Some(tall) = tall.filter(|_| first > 0 && count > 1 && in_scrollback) else {
        return Ok(false);
    };
    let (Some(state), modes) = (State::read(terminal)?, Modes::read(terminal)?) else {
        return Ok(false);
    };
    let images = images_in(terminal, first..first + count)?;
    let printed = match way {
        Way::Reprint => checked.sequences(terminal, first, count)?,
        Way::Scroll | Way::Delete => Vec::new(),
    };

    if way.leaves_tracked() {
        // libghostty goes on tracking the row the viewport was last scrolled to,
        // which is at the bottom again.
        terminal.scroll_viewport(ScrollViewport::Row(first));
        terminal.scroll_viewport(ScrollViewport::Bottom);
    }

    // The program's saved cursor is taken out, as it would keep the rows
    // below what is left from going; it is saved again further down.
    terminal.vt_write(b"\x1b8");
    let saved = State::read(terminal)?;
    let saved_origin = terminal.mode(Mode::ORIGIN)?;
    Modes::NEEDED.set(terminal)?;

    let resize =
        |terminal: &mut Vt, rows| terminal.resize(cols, rows, u32::from(cell.0), u32::from(cell.1));
    // Only with the cursor on the last row does a taller screen reach back
    // into the scrollback.
    terminal.vt_write(format!("\x1b[0m\x1b[0\"q\x1b[r\x1b[{rows};1H").as_bytes());
    resize(terminal, tall)?;
    let mut steps = String::new();
    for row in images {
        // An image whose row goes would stay behind on the row before.
        let y = row + 2 - first;
        _ = write!(steps, "\x1b_Ga=d,d=y,y={y},q=2\x1b\\");
    }
    _ = write!(steps, "\x1b[2;{tall}r\x1b[2;1H");
    match way {
        Way::Delete => _ = write!(steps, "\x1b[{count}M"),
        Way::Scroll => {
            // Emptied first, as a row that goes is moved up page by page until
            // it is at the top: what is in it need not fit then.
            for _ in 0..count {
                steps.push_str("\x1b[K\n");
            }
            _ = write!(steps, "\x1b[{tall};1H");
            steps.extend(std::iter::repeat_n('\n', count));
        }
        // With the usual characters, not those for drawing lines, and out of
        // any link the program has begun.
        Way::Reprint => steps.push_str("\x1b[J\x0f\x1b(B\x1b]8;;\x1b\\"),
    }
    terminal.vt_write(steps.as_bytes());
    terminal.vt_write(&printed);
    // Before the screen is made lower: a row with something tracked in it would
    // not go then.
    checked.forget_first(count);
    checked.track_last(terminal, first)?;
    for (row, to) in moved {
        row.set(terminal, Point::Screen(to))?;
    }
    let mut steps = String::new();
    // Rows below the cursor with nothing on them go as the screen is made
    // lower again, so it is put on the last one to keep.
    //
    // They are used again for new output, and scrolling leaves the marks of
    // rows that wrapped on them. `CSI J` clears those of the rows under the
    // cursor's, and deleting a line those of the cursor's own.
    let last = total - count - first + 1;
    let (below, next) = (last + 1, last + 2);
    _ = write!(
        steps,
        "\x1b[{below};1H\x1b[J\x1b[{below};{next}r\x1b[{below};1H\x1b[M\x1b[r\x1b[{last};1H\x1b7"
    );
    terminal.vt_write(steps.as_bytes());
    resize(terminal, rows)?;

    if let Some(saved) = saved {
        saved.write(terminal);
        terminal.set_mode(Mode::ORIGIN, saved_origin)?;
        terminal.vt_write(b"\x1b7");
        terminal.set_mode(Mode::ORIGIN, false)?;
    }
    state.write(terminal);
    modes.set(terminal)?;
    if terminal.total_rows()? != total - count {
        return Err(libghostty_vt::Error::InvalidValue);
    }
    Ok(true)
}

/// What is known of an output's rows, for telling whether they can be moved
/// into the pages before them, whatever rows those end with.
///
/// Reading a coloured row takes some microseconds, and all that are kept of an
/// output nearly a tenth of a second, so each is read once: when it is in the
/// scrollback, where nothing is written to it any more.
#[derive(Default)]
pub struct Checked {
    /// The rows from the output's first on, in runs of as many as a page has.
    runs: VecDeque<Run>,
    /// What prints the last of them again, from the first on that would not
    /// fit in a page.
    printed: VecDeque<Printed>,
    /// The last row of them.
    last: Option<TrackedGridRef>,
    cols: u16,
}

#[derive(Clone, Default)]
struct Run {
    rows: usize,
    links: bool,
    wraps: bool,
    styles: Vec<Style>,
    combined: usize,
}

impl Checked {
    /// Read more of the rows of the output that starts at row `first`, at
    /// most `most` of them, which is not to take long.
    pub fn read(&mut self, terminal: &Vt, first: usize, most: usize) -> VtResult<()> {
        let cols = terminal.cols()?.max(1);
        let expected = (first + self.rows()).checked_sub(1);
        if self.cols != cols || self.last.as_ref().and_then(tracked_row) != expected {
            *self = Self {
                cols,
                ..Self::default()
            };
        }
        let from = first + self.rows();
        let end = terminal.scrollback_rows()?.min(from + most);
        if from >= end {
            return Ok(());
        }
        let page = PAGE_CELLS / usize::from(cols) + 1;
        let mut reprints = !self.all_fit();
        if !reprints {
            self.printed.clear();
        }
        for y in from..end {
            if self.runs.back().is_none_or(|run| run.rows >= page) {
                self.runs.push_back(Run::default());
            }
            if let Some(run) = self.runs.back_mut() {
                run.read(terminal, y, cols)?;
                reprints |= !run.fits();
            }
            if reprints {
                self.printed.push_back(Printed::read(terminal, y, cols)?);
            }
        }
        self.track_last(terminal, first)
    }

    /// Track the last row, of an output that starts at row `first`.
    fn track_last(&mut self, terminal: &Vt, first: usize) -> VtResult<()> {
        self.last = match (first + self.rows()).checked_sub(1) {
            Some(last) => Some(terminal.track_grid_ref(at(0, last))?),
            None => None,
        };
        Ok(())
    }

    /// Whether any row but the first `count` wraps, or may: those read, and
    /// those on the screen.
    fn wraps(&self, terminal: &Vt, count: usize) -> VtResult<bool> {
        let mut before = 0;
        let above = self.runs.iter().any(|run| {
            before += run.rows;
            before > count && run.wraps
        });
        if above {
            return Ok(true);
        }
        for y in terminal.scrollback_rows()?..terminal.total_rows()? {
            if terminal.grid_ref(at(0, y))?.row()?.is_wrapped()? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Drop it all, the rows having been rewrapped.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    fn rows(&self) -> usize {
        self.runs.iter().map(|run| run.rows).sum()
    }

    /// Whether all the rows read can be moved.
    pub fn all_fit(&self) -> bool {
        self.runs.iter().all(Run::fits)
    }

    /// Whether the rows can be moved but the first `count`. All in the
    /// scrollback have to have been read.
    fn fit(&self, terminal: &Vt, count: usize) -> VtResult<bool> {
        let scrollback = terminal.scrollback_rows()?;
        let mut before = 0;
        for run in &self.runs {
            before += run.rows;
            if before > count && !run.fits() {
                return Ok(false);
            }
        }
        // The rows on the screen can still change, so they are read each
        // time.
        let mut screen = self.runs.back().cloned().unwrap_or_default();
        for y in scrollback..terminal.total_rows()? {
            screen.read(terminal, y, self.cols)?;
        }
        Ok(screen.fits())
    }

    /// What prints the rows again but the first `count`, of an output that
    /// starts at row `first`, with those on the screen.
    fn sequences(&self, terminal: &Vt, first: usize, count: usize) -> VtResult<Vec<u8>> {
        let read = |rows: Range<usize>| -> VtResult<Vec<Printed>> {
            rows.map(|y| Printed::read(terminal, first + y, self.cols))
                .collect()
        };
        let rows = self.rows();
        let from = rows - self.printed.len();
        let before = read(count..from.max(count))?;
        let screen = read(rows..terminal.total_rows()? - first)?;
        let printed = self.printed.iter().skip(count.saturating_sub(from));
        Ok(reprint::sequences(
            before.iter().chain(printed).chain(&screen),
        ))
    }

    /// The first `count` rows are gone.
    fn forget_first(&mut self, mut count: usize) {
        let unprinted = self.rows() - self.printed.len();
        self.printed.drain(..count.saturating_sub(unprinted));
        while let Some(run) = self.runs.front_mut() {
            if run.rows > count {
                run.rows -= count;
                return;
            }
            count -= run.rows;
            self.runs.pop_front();
        }
    }
}

impl Run {
    fn read(&mut self, terminal: &Vt, y: usize, cols: u16) -> VtResult<()> {
        self.rows += 1;
        if !self.fits() {
            return Ok(());
        }
        let row = terminal.grid_ref(at(0, y))?.row()?;
        self.wraps |= row.is_wrapped()? || row.is_wrap_continuation()?;
        self.links |= row.has_hyperlink()?;
        let (is_styled, is_combined) = (row.is_styled()?, row.has_grapheme_cluster()?);
        if !is_styled && !is_combined {
            return Ok(());
        }
        let mut chars = ['\0'; 64];
        let mut before = None;
        for x in 0..cols {
            let grid = terminal.grid_ref(at(x, y))?;
            let cell = grid.cell()?;
            // Ids are each page's own, so the styles are compared.
            if is_styled && before != Some(cell.style_id()?) {
                before = Some(cell.style_id()?);
                let style = grid.style()?;
                if !self.styles.contains(&style) {
                    self.styles.push(style);
                }
            }
            if is_combined && cell.content_tag()? == CellContentTag::CodepointGrapheme {
                // More than fit in `chars` are too many.
                let length = grid.graphemes(&mut chars).unwrap_or(4 * COMBINED + 4);
                self.combined += length.div_ceil(4);
            }
        }
        Ok(())
    }

    fn fits(&self) -> bool {
        !self.links && self.styles.len() <= STYLES && self.combined <= COMBINED
    }
}

/// The rows among `rows` that an image starts on.
fn images_in(terminal: &Vt, rows: Range<usize>) -> VtResult<Vec<usize>> {
    let Ok(graphics) = terminal.kitty_graphics() else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    let mut iter = PlacementIterator::new()?;
    let mut placements = iter.update(&graphics)?;
    while let Some(placement) = placements.next() {
        // One drawn by characters in the text goes with those.
        if placement.is_virtual()? {
            continue;
        }
        let Some(image) = graphics.image(placement.image_id()?) else {
            continue;
        };
        let start = placement.rect(&image, terminal)?.start();
        let start = terminal.point_from_grid_ref(&start, PointSpace::Screen)?;
        found.extend(
            start
                .map(|start| start.y as usize)
                .filter(|y| rows.contains(y)),
        );
    }
    Ok(found)
}

fn at(x: u16, y: usize) -> Point {
    let y = u32::try_from(y).unwrap_or(u32::MAX);
    Point::Screen(PointCoordinate { x, y })
}

/// Where the cursor is, what it writes with, a link too, and the scrolling
/// region.
#[derive(Debug, PartialEq, Eq)]
struct State {
    x: u16,
    y: u16,
    sequences: Vec<u8>,
}

impl State {
    /// `None` if libghostty does not write it as it should.
    fn read(terminal: &Vt) -> VtResult<Option<Self>> {
        // The sequences come after the text formatted, which has to be some:
        // one cell.
        let cell = || terminal.grid_ref(at(0, 0));
        let selection = Selection::new(cell()?, cell()?, false);
        let format = |state: bool| {
            let options = FormatterOptions::new()
                .with_format(Format::Vt)
                .with_selection(&selection)
                .with_style(state)
                .with_hyperlink(state)
                .with_protection(state)
                .with_charsets(state)
                .with_scrolling_region(state);
            Ok(Formatter::new(terminal, options)?
                .format_alloc(None)?
                .to_vec())
        };
        let (text, all) = (format(false)?, format(true)?);
        let Some(sequences) = all.strip_prefix(text.as_slice()) else {
            return Ok(None);
        };
        Ok(Some(Self {
            x: terminal.cursor_x()?,
            y: terminal.cursor_y()?,
            sequences: sequences.to_vec(),
        }))
    }

    /// Put the cursor back, with the origin mode off.
    ///
    /// Only what is not as it is at first is in the sequences, so that is
    /// put back before them. The character sets need not be: nothing but a
    /// reset brings the first ones back, so the program can only have chosen
    /// others since it saved its cursor.
    fn write(&self, terminal: &mut Vt) {
        terminal.vt_write(b"\x1b[0m\x1b]8;;\x1b\\\x1b[0\"q\x0f\x1b[r");
        terminal.vt_write(&self.sequences);
        let (x, y) = (self.x + 1, self.y + 1);
        terminal.vt_write(format!("\x1b[{y};{x}H").as_bytes());
    }
}

/// The modes that get in the way: the origin mode makes rows count from the
/// scrolling region, a resize ends synchronized output, and the program is
/// told of one in the third. Rows are printed again as they are only with
/// characters put over what is there, and wrapping.
struct Modes([bool; 5]);

impl Modes {
    const ALL: [Mode; 5] = [
        Mode::ORIGIN,
        Mode::SYNC_OUTPUT,
        Mode::IN_BAND_RESIZE,
        Mode::INSERT,
        Mode::WRAPAROUND,
    ];
    const NEEDED: Self = Self([false, false, false, false, true]);

    fn read(terminal: &Vt) -> VtResult<Self> {
        let mut on = [false; 5];
        for (on, mode) in on.iter_mut().zip(Self::ALL) {
            *on = terminal.mode(mode)?;
        }
        Ok(Self(on))
    }

    fn set(&self, terminal: &mut Vt) -> VtResult<()> {
        for (&on, mode) in self.0.iter().zip(Self::ALL) {
            terminal.set_mode(mode, on)?;
        }
        Ok(())
    }
}
