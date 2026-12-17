//! A preview as the UI holds it: what it shows, as the core last said, and
//! the way to ask the core for more.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Context, RenderImage};
use termfiles_preview_protocol::{Bitmap, Command, Content, State};

/// Hands a command to the preview's core, returning what is shown after it.
pub type SendCommand = Rc<dyn Fn(Command) -> State>;

pub struct PreviewPane {
    state: State,
    send: SendCommand,
    /// A drawn PDF page shown, made into a texture once rather than each
    /// frame, with the bitmap it was made of.
    page: Option<(Bitmap, Arc<RenderImage>)>,
}

impl PreviewPane {
    /// An empty preview, asking its core through `send`.
    pub fn new(send: SendCommand, cx: &mut Context<Self>) -> Self {
        // A texture stays in each window's atlas until it is let go.
        cx.on_release(|pane: &mut Self, cx| pane.let_go_of_page(cx))
            .detach();
        Self {
            state: State::default(),
            send,
            page: None,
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

    /// The texture of the PDF page shown, if one is.
    pub fn page(&self) -> Option<&Arc<RenderImage>> {
        self.page.as_ref().map(|(_, image)| image)
    }

    /// Show `path`. The path shown already is left as it is, so a pane
    /// sending the same path again reads nothing again; what is read last
    /// is what is shown, however the reads finish.
    pub fn show(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.state = (self.send)(Command::Show(path));
        self.sync_page(cx);
        cx.notify();
    }

    /// Show `state`, which the core has come to without being asked: a
    /// read finished.
    pub fn apply(&mut self, state: State, cx: &mut Context<Self>) {
        self.state = state;
        self.sync_page(cx);
        cx.notify();
    }

    /// Make the texture of the PDF page now shown, letting go of the one
    /// before; the same page shown again keeps its texture.
    fn sync_page(&mut self, cx: &mut App) {
        let bitmap = match self.state.content() {
            Some(Content::Pdf { page, .. }) => Some(page),
            _ => None,
        };
        let same = match (&self.page, bitmap) {
            (Some((made, _)), Some(bitmap)) => Arc::ptr_eq(&made.bgra, &bitmap.bgra),
            _ => false,
        };
        if same {
            return;
        }
        let bitmap = bitmap.cloned();
        self.let_go_of_page(cx);
        self.page = bitmap.map(|bitmap| {
            let image = Arc::new(render_image(&bitmap));
            (bitmap, image)
        });
    }

    fn let_go_of_page(&mut self, cx: &mut App) {
        if let Some((_, image)) = self.page.take() {
            cx.drop_image(image, None);
        }
    }
}

/// A texture of `bitmap`, already in the blue-first order gpui samples.
fn render_image(bitmap: &Bitmap) -> RenderImage {
    let buffer = image::RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.bgra.to_vec())
        .expect("a bitmap's pixels fill its width and height");
    RenderImage::new([image::Frame::new(buffer)])
}
