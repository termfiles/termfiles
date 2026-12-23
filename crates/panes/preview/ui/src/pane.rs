//! A preview as the UI holds it: what it shows, as the core last said, and
//! the way to ask the core for more.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{App, Context};
use termfiles_preview_protocol::{Command, Content, State};

use crate::pages::PagesShown;

/// Hands a command to the preview's core, returning what is shown after it.
pub type SendCommand = Rc<dyn Fn(Command) -> State>;

pub struct PreviewPane {
    state: State,
    send: SendCommand,
    /// The pages of the PDF shown, if one is.
    pages: Option<PagesShown>,
}

impl PreviewPane {
    /// An empty preview, asking its core through `send`.
    pub fn new(send: SendCommand, cx: &mut Context<Self>) -> Self {
        cx.on_release(|pane: &mut Self, cx| pane.close_pages(cx))
            .detach();
        Self {
            state: State::default(),
            send,
            pages: None,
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
        self.state = (self.send)(Command::Show(path));
        self.sync_pages(cx);
        cx.notify();
    }

    /// Show `state`, which the core has come to without being asked: a
    /// read finished.
    pub fn apply(&mut self, state: State, cx: &mut Context<Self>) {
        self.state = state;
        self.sync_pages(cx);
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
            self.state = (self.send)(Command::ShowStrips { strips, width });
            self.sync_pages(cx);
            cx.notify();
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

    fn close_pages(&mut self, cx: &mut App) {
        if let Some(pages) = self.pages.take() {
            pages.close(cx);
        }
    }
}
