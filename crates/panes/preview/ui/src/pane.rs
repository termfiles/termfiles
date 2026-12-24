//! A preview as the UI holds it: what it shows, as the core last said, and
//! the way to ask the core for more.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Context};
use termfiles_preview_protocol::{Command, Content, Media, State};

use crate::media::MediaShown;
use crate::pages::PagesShown;

/// Hands a command to the preview's core, returning what is shown after it.
pub type SendCommand = Rc<dyn Fn(Command) -> State>;

pub struct PreviewPane {
    state: State,
    send: SendCommand,
    /// The pages of the PDF shown, if one is.
    pages: Option<PagesShown>,
    /// The sound or video shown, if one is.
    media: Option<MediaShown>,
}

impl PreviewPane {
    /// An empty preview, asking its core through `send`.
    pub fn new(send: SendCommand, cx: &mut Context<Self>) -> Self {
        cx.on_release(|pane: &mut Self, cx| {
            pane.close_pages(cx);
            pane.close_media(cx);
        })
        .detach();
        Self {
            state: State::default(),
            send,
            pages: None,
            media: None,
        }
    }

    /// The path shown, if any.
    pub fn shown(&self) -> Option<&Path> {
        self.state.path()
    }

    /// What is shown of it, once read.
    pub fn content(&self) -> Option<&Content> {
        self.state.content()
    }

    /// The pages of the PDF shown, if one is.
    pub fn pages(&self) -> Option<&PagesShown> {
        self.pages.as_ref()
    }

    /// Show `path`. The path shown already is left as it is, so a pane
    /// sending the same path again reads nothing again; what is read last
    /// is what is shown, however the reads finish.
    pub fn show(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.ask(Command::Show(path), cx);
    }

    /// Show nothing.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.ask(Command::Clear, cx);
    }

    /// The sound or video shown, if one is.
    pub fn media(&self) -> Option<&Media> {
        match self.content()? {
            Content::Media(media) => Some(media),
            _ => None,
        }
    }

    /// How the sound or video shown is drawn.
    pub fn media_shown(&self) -> Option<&MediaShown> {
        self.media.as_ref()
    }

    /// Play the sound or video shown, or pause it.
    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        self.ask(Command::TogglePlay, cx);
    }

    /// Silence what is played, or let it be heard again.
    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.ask(Command::ToggleMute, cx);
    }

    /// Go `by` seconds on in the sound or video shown, or back.
    pub fn seek_by(&mut self, by: i32, cx: &mut Context<Self>) {
        let Some(media) = self.media() else {
            return;
        };
        let step = Duration::from_secs(by.unsigned_abs().into());
        let to = if by < 0 {
            media.position.saturating_sub(step)
        } else {
            media.position + step
        };
        self.ask(Command::Seek(to), cx);
    }

    pub(crate) fn is_dragged(&self) -> bool {
        self.media.as_ref().is_some_and(MediaShown::is_dragged)
    }

    /// The handle of the bar is dragged to `at`: only seen until it is let go.
    pub(crate) fn drag_to(&mut self, at: Duration, cx: &mut Context<Self>) {
        if let Some(media) = &mut self.media {
            media.drag(Some(at));
            cx.notify();
        }
    }

    pub(crate) fn let_go(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.media.as_mut().and_then(|media| media.drag(None)) {
            self.ask(Command::Seek(at), cx);
        }
    }

    /// The picture may take this many pixels: have the core draw it so, unless it
    /// was told so already.
    pub(crate) fn fit_picture(&mut self, area: (u32, u32), cx: &mut Context<Self>) {
        if self.media.as_mut().is_some_and(|media| media.now_in(area)) {
            let (width, height) = area;
            self.ask(Command::FitPicture { width, height }, cx);
        }
    }

    fn ask(&mut self, command: Command, cx: &mut Context<Self>) {
        let state = (self.send)(command);
        self.apply(state, cx);
    }

    /// Show `state`, which the core has come to without being asked: a
    /// read finished.
    pub fn apply(&mut self, state: State, cx: &mut Context<Self>) {
        self.state = state;
        self.sync_pages(cx);
        self.sync_media(cx);
        cx.notify();
    }

    /// These strips of the PDF shown are in view, `width` pixels wide: have the
    /// core draw them, unless it was told so already.
    pub(crate) fn strips_in_view(
        &mut self,
        strips: Range<usize>,
        width: u32,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = &mut self.pages else {
            return;
        };
        if shown.now_in_view(strips.clone(), width) {
            self.ask(Command::ShowStrips { strips, width }, cx);
        }
    }

    /// Hold the pages of the PDF now shown: from the top for one just come to,
    /// and as they are scrolled for the one shown before.
    fn sync_pages(&mut self, cx: &mut App) {
        let Some(Content::Pdf(pdf)) = self.state.content() else {
            return self.close_pages(cx);
        };
        let mut pages = match self.pages.take() {
            Some(pages) if pages.are_of(pdf) => pages,
            before => {
                if let Some(before) = before {
                    before.close(cx);
                }
                PagesShown::new(pdf)
            }
        };
        pages.sync(pdf, cx);
        self.pages = Some(pages);
    }

    /// Hold the picture of the sound or video now shown.
    fn sync_media(&mut self, cx: &mut App) {
        let Some(Content::Media(media)) = self.state.content() else {
            return self.close_media(cx);
        };
        self.media.get_or_insert_default().sync(media, cx);
    }

    fn close_media(&mut self, cx: &mut App) {
        if let Some(media) = self.media.take() {
            media.close(cx);
        }
    }

    fn close_pages(&mut self, cx: &mut App) {
        if let Some(pages) = self.pages.take() {
            pages.close(cx);
        }
    }
}
