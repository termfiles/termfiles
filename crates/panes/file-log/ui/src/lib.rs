//! A pane showing the file log, newest first. A row that did more than its
//! line says (a copy of many items, say) opens with a click to list it item
//! by item, and closes with another; which are open is the pane's own. One
//! that can be undone has an Undo at its end, and says `undone` once it is;
//! an undo has a Redo, and says `redone`. A click on either is told
//! ([`UndoAsked`]), for whoever keeps what undoes it.

use std::collections::HashSet;

use gpui::prelude::*;
use gpui::{Context, EventEmitter, IntoElement, Render, SharedString, Window, div, px, rgb};
use termfiles_file_log_protocol::{Entry, Kind, State};

/// Raised when the Undo or Redo of the entry of this number is clicked.
pub struct UndoAsked(pub u64);

/// The colors a file log pane is drawn in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileLogStyle {
    pub background: u32,
    pub text: u32,
    pub muted: u32,
    pub error: u32,
    pub hover: u32,
}

pub struct FileLogPane {
    state: State,
    style: FileLogStyle,
    /// The entries opened to list what they did, by `seq`.
    open: HashSet<u64>,
}

impl EventEmitter<UndoAsked> for FileLogPane {}

impl FileLogPane {
    pub fn new(state: State) -> Self {
        Self {
            state,
            style: FileLogStyle::default(),
            open: HashSet::new(),
        }
    }

    /// Show the log as `state` has it.
    pub fn show(&mut self, state: State, cx: &mut Context<Self>) {
        self.state = state;
        cx.notify();
    }

    /// Draw in `style` from now on. Set while its holder draws, so this
    /// asks for no drawing of its own.
    pub fn set_style(&mut self, style: FileLogStyle) {
        self.style = style;
    }

    /// Open the entry `seq` to list what it did, or close it.
    pub fn toggle(&mut self, seq: u64, cx: &mut Context<Self>) {
        if !self.open.remove(&seq) {
            self.open.insert(seq);
        }
        cx.notify();
    }

    /// Whether the entry `seq` lists what it did.
    pub fn is_open(&self, seq: u64) -> bool {
        self.open.contains(&seq)
    }
}

/// An entry as a row of a list: its time, a mark if it failed, and its
/// line (with why, if it failed).
pub fn row(entry: &Entry) -> String {
    let time = termfiles_files_ui::format_time_of_day(entry.at);
    match &entry.failed {
        None => format!("{time}  {}", entry.logged.what),
        Some(why) => format!("{time}  ✗ {} — {why}", entry.logged.what),
    }
}

impl Render for FileLogPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = self.style;
        let body = if self.state.entries.is_empty() {
            div()
                .p(px(8.0))
                .text_color(rgb(style.muted))
                .child("No file operations yet")
                .into_any_element()
        } else {
            let entries = self.state.entries.clone();
            div()
                .flex()
                .flex_col()
                .children(entries.iter().map(|entry| self.entry(entry, cx)))
                .into_any_element()
        };
        div()
            .id("file-log")
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(style.background))
            .text_color(rgb(style.text))
            .text_sm()
            .child(body)
    }
}

impl FileLogPane {
    /// One entry: its line, a mark for one that lists more, and what it did
    /// item by item while it is open.
    fn entry(&self, entry: &Entry, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let FileLogStyle {
            text,
            muted,
            error,
            hover,
            ..
        } = self.style;
        let seq = entry.seq;
        let more = !entry.logged.details.is_empty();
        let open = more && self.is_open(seq);
        let mark = match (more, open) {
            (false, _) => " ",
            (true, false) => "▸",
            (true, true) => "▾",
        };
        let line = div()
            .id(SharedString::from(format!("log-{seq}")))
            .debug_selector(move || format!("log-entry-{seq}"))
            .flex()
            .flex_row()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(2.0))
            .text_color(rgb(if entry.failed.is_some() { error } else { text }))
            .when(more, |line| {
                line.cursor_pointer()
                    .hover(move |style| style.bg(rgb(hover)))
                    .on_click(cx.listener(move |pane, _, _, cx| pane.toggle(seq, cx)))
            })
            .child(div().text_color(rgb(muted)).child(mark))
            .child(div().flex_1().child(row(entry)))
            .children(self.undo_control(entry, cx));
        let details = open.then(|| {
            div().flex().flex_col().pl(px(28.0)).pb(px(2.0)).children(
                entry
                    .logged
                    .details
                    .iter()
                    .map(|detail| div().text_color(rgb(muted)).child(detail.clone())),
            )
        });
        div().flex().flex_col().child(line).children(details)
    }

    /// Its entry's Undo, for one that can be undone and has not been; or
    /// that it has been.
    fn undo_control(&self, entry: &Entry, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let FileLogStyle { muted, hover, .. } = self.style;
        if !entry.undoable || entry.failed.is_some() {
            return None;
        }
        // An undo's own is its redo.
        let redo = matches!(entry.kind, Kind::Undid(_));
        if entry.undone {
            let said = if redo { "redone" } else { "undone" };
            return Some(div().text_color(rgb(muted)).child(said).into_any_element());
        }
        let seq = entry.seq;
        Some(
            div()
                .id(SharedString::from(format!("log-undo-{seq}")))
                .debug_selector(move || format!("log-undo-{seq}"))
                .px(px(6.0))
                .rounded(px(4.0))
                .text_color(rgb(muted))
                .cursor_pointer()
                .hover(move |style| style.bg(rgb(hover)))
                .child(if redo { "Redo" } else { "Undo" })
                .on_click(cx.listener(move |_, _, _, cx| {
                    // Not the row's click, which opens it.
                    cx.stop_propagation();
                    cx.emit(UndoAsked(seq));
                }))
                .into_any_element(),
        )
    }
}
