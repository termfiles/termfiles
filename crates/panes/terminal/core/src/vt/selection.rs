//! Selecting with the mouse, and the text of a selection.

use std::ops::Range;
use std::time::{Duration, Instant};

use libghostty_vt::Terminal;
use libghostty_vt::error::Result as VtResult;
use libghostty_vt::fmt::Format;
use libghostty_vt::screen::{GridRef, TrackedGridRef};
use libghostty_vt::selection::gesture::{DragEvent, Geometry, Gesture, PressEvent, ReleaseEvent};
use libghostty_vt::selection::{FormatOptions, Selection};
use libghostty_vt::terminal::{Point, PointCoordinate, PointSpace};
use termfiles_terminal_protocol::PointerPos;

use super::{Vt, tracked_row};
use crate::layout::View;

/// How long two clicks may be apart and still count as a double or triple
/// click, which select a word and a line.
const REPEAT_CLICK_INTERVAL: Duration = Duration::from_millis(500);

/// Ghostty's selection gesture state machine and the reusable events fed to it.
///
/// The gesture turns pointer presses, drags and releases into a selection —
/// a single click and drag selects a range, a double click a word, a triple
/// click a line — and keeps its anchor as a *tracked* grid reference, so
/// output arriving mid-drag does not invalidate it. The selection it returns
/// is installed on the terminal, which tracks it from then on.
pub(super) struct SelectionGesture {
    gesture: Gesture<'static>,
    press: PressEvent<'static>,
    drag: DragEvent<'static>,
    release: ReleaseEvent<'static>,
    /// What press times are measured from; only the gaps between them matter.
    epoch: Instant,
    /// Set when the selection changes. Libghostty's dirty tracking is about
    /// grid contents, so the next snapshot is rebuilt regardless.
    changed: bool,
    /// Whether a selection has been installed and not cleared since. Kept so
    /// that asking — which every keystroke does — costs nothing.
    active: bool,
    /// The cells it ends at, which libghostty does not tell.
    ends: Option<[TrackedGridRef; 2]>,
    /// Whether the button is down, and may go on to select.
    held: bool,
}

impl SelectionGesture {
    pub(super) fn new() -> VtResult<Self> {
        let mut press = PressEvent::new()?;
        press.set_repeat_interval(REPEAT_CLICK_INTERVAL)?;
        Ok(Self {
            gesture: Gesture::new()?,
            press,
            drag: DragEvent::new()?,
            release: ReleaseEvent::new()?,
            epoch: Instant::now(),
            changed: false,
            active: false,
            ends: None,
            held: false,
        })
    }

    /// Whether the selection has changed since this was last asked.
    pub(super) fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Whether anything is selected, or may be while the button is down.
    pub(super) fn is_selecting(&self) -> bool {
        self.active || self.held
    }

    /// Whether the button is down.
    pub(super) fn is_held(&self) -> bool {
        self.held
    }

    /// The cells the selection ends at.
    pub(super) fn ends(&mut self) -> impl Iterator<Item = &mut TrackedGridRef> {
        self.ends.iter_mut().flatten()
    }

    /// Get ready for `rows` of the screen to be dropped: the gesture forgets
    /// where the last click was if that is in them. With `forget` it does
    /// wherever that was, and the terminal forgets the selection, as they go on
    /// tracking them; [`Self::install_again`] is to follow. Returns whether an
    /// end of what is selected is in them.
    pub(super) fn before_drop(
        &mut self,
        terminal: &Terminal<'static, 'static>,
        rows: &Range<usize>,
        forget: bool,
    ) -> bool {
        let goes = |row: Option<usize>| row.is_some_and(|row| rows.contains(&row));
        let selection_goes = { self.ends.iter().flatten() }.any(|end| goes(tracked_row(end)));
        let anchor = self.gesture.anchor(terminal).ok().flatten();
        let anchor = anchor
            .and_then(|grid| {
                terminal
                    .point_from_grid_ref(&grid, PointSpace::Screen)
                    .ok()?
            })
            .map(|point| point.y as usize);
        if forget || goes(anchor) {
            self.gesture.reset(terminal);
        }
        if forget && let Err(err) = terminal.set_selection(None) {
            log::warn!("failed to clear the selection: {err}");
        }
        selection_goes
    }

    /// Have the terminal select what is between [`Self::ends`] again, once
    /// those have been moved.
    pub(super) fn install_again(&mut self, terminal: &Terminal<'static, 'static>) -> VtResult<()> {
        let Some([start, end]) = &self.ends else {
            return Ok(());
        };
        if let (Some(start), Some(end)) = (start.snapshot(terminal)?, end.snapshot(terminal)?) {
            terminal.set_selection(Some(&Selection::new(start, end, false)))?;
        }
        Ok(())
    }
}

/// Make this the terminal's selection, and keep in `ends` where it ends.
/// Returns whether anything is selected.
fn install_selection(
    terminal: &Terminal<'static, 'static>,
    ends: &mut Option<[TrackedGridRef; 2]>,
    selected: Option<&Selection<'_>>,
) -> VtResult<bool> {
    terminal.set_selection(selected)?;
    let track = |grid: GridRef<'_>| {
        let at = terminal
            .point_from_grid_ref(&grid, PointSpace::Screen)
            .ok()??;
        terminal.track_grid_ref(Point::Screen(at)).ok()
    };
    *ends = selected.and_then(|selected| Some([track(selected.start())?, track(selected.end())?]));
    Ok(selected.is_some())
}

impl Vt {
    /// The grid reference for a cell of the view, clamped onto the grid. A
    /// folded line stands for its first row, and a line showing none for
    /// the last row before it.
    fn grid_ref_at<'t>(
        terminal: &'t Terminal<'static, 'static>,
        view: &View,
        pos: PointerPos,
    ) -> Option<GridRef<'t>> {
        let cols = terminal.cols().unwrap_or(1).max(1);
        // The empty line before a block is taken as the row above it.
        let upto = (usize::from(pos.row) + 1).min(view.rows.len());
        let y = view.rows[..upto]
            .iter()
            .rev()
            .chain(&view.rows[upto..])
            .find_map(|shown| shown.pressed())?;
        terminal
            .grid_ref(Point::Screen(PointCoordinate {
                x: pos.col.min(cols - 1),
                y: u32::try_from(y).ok()?,
            }))
            .ok()
    }

    /// A mouse button went down over the grid: start a selection gesture.
    ///
    /// A single click clears any selection; a quick second or third click in
    /// the same place selects the word or line under it.
    pub fn select_press(&mut self, pos: PointerPos) {
        self.selection.held = true;
        let view = self.pointed();
        let Self {
            selection,
            terminal,
            ..
        } = self;
        let Some(grid_ref) = Self::grid_ref_at(terminal, &view, pos) else {
            return;
        };
        let result = selection
            .press
            .set_position(f64::from(pos.x), f64::from(pos.y))
            .and_then(|press| press.set_time(selection.epoch.elapsed()))
            .and_then(|press| press.apply(&mut selection.gesture, terminal, grid_ref))
            .and_then(|selected| {
                install_selection(terminal, &mut selection.ends, selected.as_ref())
            });
        match result {
            Ok(active) => selection.active = active,
            Err(err) => log::warn!("selection press failed: {err}"),
        }
        selection.changed = true;
    }

    /// The pointer moved with the button held: extend the selection to it.
    ///
    /// `cell_width` and `height` describe the grid in pixels, which the gesture
    /// needs to decide which side of a cell the pointer is on.
    pub fn select_drag(&mut self, pos: PointerPos, cell_width: u16, height: f32) {
        let view = self.pointed();
        let Self {
            selection,
            terminal,
            ..
        } = self;
        let Some(grid_ref) = Self::grid_ref_at(terminal, &view, pos) else {
            return;
        };
        let geometry = Geometry {
            columns: u32::from(terminal.cols().unwrap_or(1).max(1)),
            cell_width: u32::from(cell_width.max(1)),
            padding_left: 0,
            screen_height: (height.max(1.0)) as u32,
        };
        let result = selection
            .drag
            .set_position(f64::from(pos.x), f64::from(pos.y))
            .and_then(|drag| drag.apply(&mut selection.gesture, terminal, grid_ref, geometry))
            .and_then(|selected| match selected {
                Some(selected) => install_selection(terminal, &mut selection.ends, Some(&selected)),
                None => Ok(false),
            });
        match result {
            Ok(true) => selection.active = true,
            Ok(false) => {}
            Err(err) => log::warn!("selection drag failed: {err}"),
        }
        selection.changed = true;
    }

    /// The button came up: finish the gesture, keeping what it selected.
    pub fn select_release(&mut self, pos: PointerPos) {
        self.selection.held = false;
        let view = self.pointed();
        let Self {
            selection,
            terminal,
            ..
        } = self;
        let grid_ref = Self::grid_ref_at(terminal, &view, pos);
        if let Err(err) = selection
            .release
            .apply(&mut selection.gesture, terminal, grid_ref)
        {
            log::warn!("selection release failed: {err}");
        }
    }

    /// Select everything there is to select: the scrollback and the screen.
    pub fn select_all(&mut self) {
        let Self {
            selection,
            terminal,
            ..
        } = self;
        let result = terminal.select_all().and_then(|selected| {
            install_selection(terminal, &mut selection.ends, selected.as_ref())
        });
        match result {
            Ok(active) => selection.active = active,
            Err(err) => log::warn!("failed to select all: {err}"),
        }
        selection.changed = true;
    }

    /// Drop the selection, as typing into the terminal does.
    pub fn clear_selection(&mut self) {
        if !self.selection.active {
            return;
        }
        if let Err(err) = self.terminal.set_selection(None) {
            log::warn!("failed to clear the selection: {err}");
        }
        self.selection.active = false;
        self.selection.ends = None;
        self.selection.changed = true;
    }

    /// Whether anything is selected.
    pub fn has_selection(&self) -> bool {
        self.selection.active
    }

    /// The selected text, the way Ghostty copies it: soft-wrapped lines joined
    /// back together and trailing blanks trimmed. `None` when nothing is
    /// selected.
    pub fn selected_text(&self) -> Option<String> {
        self.text_of(None)
    }

    /// The text of `selection`, or of the selection made when `None`,
    /// copied as [`Self::selected_text`] copies.
    pub(super) fn text_of(&self, selection: Option<&Selection<'_>>) -> Option<String> {
        let mut options = FormatOptions::new()
            .with_emit_format(Format::Plain)
            .with_unwrap(true)
            .with_trim(true);
        if let Some(selection) = selection {
            options = options.with_selection(selection);
        }
        match self.terminal.format_selection_alloc(None, options) {
            Ok(bytes) => bytes
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .filter(|text| !text.is_empty()),
            Err(err) => {
                log::warn!("failed to read the text: {err}");
                None
            }
        }
    }
}
