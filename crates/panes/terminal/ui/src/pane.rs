//! A terminal as the UI holds it: the screen its core fills, what it shows
//! besides, where the caret was drawn, and the way to ask the core.

use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{Bounds, Context, EventEmitter, Pixels, Task};
use termfiles_terminal_protocol::{
    Command, Foldable, Followed, Hyperlink, KeyAction, Keystroke, Matches, Mods, OutputHeight,
    Printed, Reply, SharedScreen, Size, State, Update,
};

use crate::blink::Blink;

/// Hands a command to the terminal's core, returning what it changed.
pub type SendCommand = Rc<dyn Fn(Command) -> Update>;

/// Raised when the child's output has been taken in: the screen may have
/// changed, and so may where the shell is.
pub struct OutputTaken;

/// Raised once the child's output has ended, after the last of it is
/// shown.
pub struct Exited;

pub struct TerminalPane {
    /// What takes in the child's output once reading has started, kept
    /// here so that it ends with the pane. First, as fields drop in order:
    /// it ends before `send` drops the core, which ends the child, so the
    /// reader thread wakes nothing at the end.
    reading: Option<Task<()>>,
    screen: SharedScreen,
    state: State,
    send: SendCommand,
    /// The text being composed in the input method; empty when none is.
    composing: String,
    /// Where the caret was last frame, in window coordinates: the cell of
    /// the cursor, or the start of the text being composed.
    ///
    /// Written by the painter (the only place that knows where the grid was laid
    /// out and which cell the cursor is on) and read by
    /// [`TerminalPane::ime_bounds`] when the platform asks where the caret is.
    ///
    /// Window coordinates because that is the frame `bounds_for_range` answers
    /// in: the platform hands the rectangle to the input method as-is (Wayland's
    /// `set_cursor_rectangle`), or offsets it by the window frame only (macOS).
    ime_caret: Option<Bounds<Pixels>>,
    /// The cursor, while it blinks.
    pub(crate) blink: Option<Blink>,
}

impl EventEmitter<OutputTaken> for TerminalPane {}
impl EventEmitter<Exited> for TerminalPane {}

impl TerminalPane {
    /// A terminal drawing `screen`, showing `state`, asking its core
    /// through `send`.
    pub fn new(screen: SharedScreen, state: State, send: SendCommand) -> Self {
        Self {
            reading: None,
            screen,
            state,
            send,
            composing: String::new(),
            ime_caret: None,
            blink: None,
        }
    }

    /// Keep `task`, which takes in the child's output, for as long as the
    /// pane lives.
    pub fn keep_reading(&mut self, task: Task<()>) {
        self.reading = Some(task);
    }

    /// The screen the painter renders.
    pub fn screen(&self) -> SharedScreen {
        self.screen.clone()
    }

    pub fn is_running(&self) -> bool {
        self.state.running
    }

    pub fn title(&self) -> Option<&str> {
        self.state.title.as_deref()
    }

    pub fn size(&self) -> Size {
        self.state.size
    }

    /// Whether the child wants the mouse.
    pub fn is_mouse_tracking(&self) -> bool {
        self.state.mouse_tracking
    }

    /// Whether anything is selected.
    pub fn has_selection(&self) -> bool {
        self.state.has_selection
    }

    /// What a search has found, while one is open.
    pub fn matches(&self) -> Option<Matches> {
        self.state.matches.clone()
    }

    /// Search only the output at this row of the screen, or with `None` the last
    /// command's. Whether there is one.
    pub fn search_output(&mut self, row: Option<u16>, cx: &mut Context<Self>) -> bool {
        let update = (self.send)(Command::SearchOutput { row });
        let is_there = matches!(update.reply, Some(Reply::Yes(true)));
        self.apply(update, cx);
        is_there
    }

    /// Have the core do `command`, and show what it changed.
    pub fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        if matches!(
            command,
            Command::Key(..) | Command::TypeText(_) | Command::Paste(_)
        ) {
            // Typing shows a blinking cursor, even where it is not moved.
            self.blink = None;
        }
        let update = (self.send)(command);
        self.apply(update, cx);
    }

    /// The core's answer to `command`, which asks something and changes
    /// nothing.
    fn ask(&self, command: Command) -> Option<Reply> {
        (self.send)(command).reply
    }

    /// Take in what the child has written so far, now, without waiting for
    /// more: for a test, which does not start reading. Whether anything
    /// came.
    pub fn read_now(&mut self, cx: &mut Context<Self>) -> bool {
        let update = (self.send)(Command::ReadNow);
        let any = update.output;
        self.apply(update, cx);
        any
    }

    /// Show what the core changed: by a command, or by output taken in.
    pub fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        let ended = self.state.running && !update.state.running;
        self.state = update.state;
        if update.output {
            cx.emit(OutputTaken);
        }
        if ended {
            cx.emit(Exited);
        }
        cx.notify();
    }

    /// Send a key to the child.
    pub fn key(&mut self, keystroke: &gpui::Keystroke, action: KeyAction, cx: &mut Context<Self>) {
        self.send(Command::Key(keystroke_from(keystroke), action), cx);
    }

    /// Send the release of a key sent before.
    pub fn key_released(&mut self, keystroke: &gpui::Keystroke, cx: &mut Context<Self>) {
        self.send(Command::KeyReleased(keystroke_from(keystroke)), cx);
    }

    /// The text being composed in the input method, to draw at the cursor;
    /// empty when none is. The child has not been sent it.
    pub fn composing(&self) -> &str {
        &self.composing
    }

    /// Note what is being composed now, all of it; empty ends it.
    pub fn set_composing(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.composing != text {
            self.composing = text.to_owned();
            cx.notify();
        }
    }

    /// The selected text, ready for the clipboard; `None` when nothing is
    /// selected.
    pub fn selected_text(&self) -> Option<String> {
        match self.ask(Command::SelectedText) {
            Some(Reply::Text(text)) => text,
            _ => None,
        }
    }

    /// The output of the last command, ready for the clipboard; `None`
    /// when it printed nothing or the shell does not mark its prompts.
    pub fn last_output(&self) -> Option<String> {
        match self.ask(Command::LastOutput) {
            Some(Reply::Text(text)) => text,
            _ => None,
        }
    }

    /// How many rows scrolling to a prompt would move the view; see
    /// [`Command::RowsToPrompt`].
    pub fn rows_to_prompt(&self, count: isize) -> isize {
        match self.ask(Command::RowsToPrompt(count)) {
            Some(Reply::Rows(rows)) => rows,
            _ => 0,
        }
    }

    /// The output of the command at this row of the screen, ready for the
    /// clipboard; `None` on a row of no command's output.
    pub fn output_at(&self, row: u16) -> Option<String> {
        match self.ask(Command::OutputAt { row }) {
            Some(Reply::Text(text)) => text,
            _ => None,
        }
    }

    /// The command run in this block, by `Frame::block`.
    pub fn command_of(&self, block: usize) -> Option<String> {
        match self.ask(Command::CommandOf { block }) {
            Some(Reply::Text(text)) => text,
            _ => None,
        }
    }

    /// Follow the output at this row of the screen, or with `None` the last
    /// command's; `None` if there is none.
    pub fn follow(&self, row: Option<u16>) -> Option<Followed> {
        match self.ask(Command::Follow { row }) {
            Some(Reply::Followed(followed)) => followed,
            _ => None,
        }
    }

    /// Stop following an output.
    pub fn unfollow(&self, id: u64) {
        self.ask(Command::Unfollow { id });
    }

    /// Whether the output at this row of the screen is followed, and still
    /// printed.
    pub fn is_followed(&self, row: u16) -> bool {
        matches!(
            self.ask(Command::IsFollowed { row }),
            Some(Reply::Yes(true))
        )
    }

    /// What a followed output has printed since this was last asked.
    pub fn take_printed(&self, id: u64) -> Option<Printed> {
        match self.ask(Command::TakePrinted { id }) {
            Some(Reply::Printed(printed)) => printed,
            _ => None,
        }
    }

    /// What toggling a fold at this row of the screen would do, if anything.
    pub fn foldable_at(&self, row: u16) -> Option<Foldable> {
        match self.ask(Command::FoldableAt { row }) {
            Some(Reply::Foldable(foldable)) => foldable,
            _ => None,
        }
    }

    /// How much of the output at this row of the screen is shown, if it is
    /// taller than is allowed.
    pub fn output_height_at(&self, row: u16) -> Option<OutputHeight> {
        match self.ask(Command::OutputHeightAt { row }) {
            Some(Reply::OutputHeight(height)) => height,
            _ => None,
        }
    }

    /// The link in this cell of the screen, if there is one.
    pub fn hyperlink_at(&self, col: u16, row: u16) -> Option<Hyperlink> {
        match self.ask(Command::HyperlinkAt { col, row }) {
            Some(Reply::Hyperlink(link)) => link,
            _ => None,
        }
    }

    /// The working directory of the program this pane started (the
    /// shell), if it can be read. A program the shell is running in the
    /// foreground does not change it.
    pub fn cwd(&self) -> Option<PathBuf> {
        match self.ask(Command::Cwd) {
            Some(Reply::Path(path)) => path,
            _ => None,
        }
    }

    /// The program in the terminal's foreground now.
    pub fn foreground_program(&self) -> Option<PathBuf> {
        match self.ask(Command::ForegroundProgram) {
            Some(Reply::Path(path)) => path,
            _ => None,
        }
    }

    /// Whether the program this pane started is reading keys itself: for a
    /// shell, whether its line editor is waiting at the prompt.
    pub fn at_prompt(&self) -> bool {
        matches!(self.ask(Command::AtPrompt), Some(Reply::Yes(true)))
    }

    /// Tell the pane where the caret is, so the IME's candidate window can
    /// follow it.
    ///
    /// The painter calls this every frame with the cell of the cursor, or of the
    /// text being composed that it just drew, in window coordinates: only it knows where the grid was laid out and which
    /// cell the cursor is on. See [`TerminalPane::ime_bounds`] for how the
    /// platform uses it.
    pub fn set_ime_caret(&mut self, caret: Option<Bounds<Pixels>>) {
        self.ime_caret = caret;
    }

    /// The caret the last frame was painted with, if any.
    pub fn ime_caret(&self) -> Option<Bounds<Pixels>> {
        self.ime_caret
    }

    /// Where the IME's candidate window belongs.
    ///
    /// The platform hands this rectangle to the input method as the caret
    /// position. It is the cell the last frame had the cursor in, so it is
    /// handed back unchanged — a pane that returned its whole rectangle instead
    /// put the candidate list in the corner no matter where the user was typing.
    ///
    /// `_element_bounds` is ignored: that cell is already exact, and it is
    /// asked *during* an IME event, between paints, so there is nothing fresher
    /// to derive it from.
    pub fn ime_bounds(&self, _element_bounds: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        self.ime_caret
    }

    /// The range the IME reports as the caret, for platforms that only ask for
    /// a position when there is marked text.
    ///
    /// Wayland's `get_ime_area` skips `bounds_for_range` entirely when there is
    /// no marked range, so a terminal that reports `None` for its own document
    /// never gets a cursor rectangle at all. The range's *value* is never used —
    /// the platform only passes it back to `bounds_for_range`, which answers
    /// from the painted caret — so an empty range is enough; `None` only while no
    /// caret has been drawn and nothing is composed. The platform ends a
    /// composition by replacing this range, and does not where there is none.
    pub fn ime_caret_range(&self) -> Option<Range<usize>> {
        (self.ime_caret.is_some() || !self.composing.is_empty()).then_some(0..0)
    }
}

/// The keys gpui says are held, as the core takes them.
pub fn mods_from(modifiers: &gpui::Modifiers) -> Mods {
    Mods {
        shift: modifiers.shift,
        control: modifiers.control,
        alt: modifiers.alt,
        platform: modifiers.platform,
    }
}

/// A keystroke gpui reports, as the core takes it.
pub fn keystroke_from(keystroke: &gpui::Keystroke) -> Keystroke {
    Keystroke {
        key: keystroke.key.clone(),
        key_char: keystroke.key_char.clone(),
        modifiers: mods_from(&keystroke.modifiers),
    }
}
