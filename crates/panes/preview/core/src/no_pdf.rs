//! What stands in for [`pdf`](self) in a build without the `pdf` feature: no
//! PDF is ever opened, and [`read::load`](crate::read::load) says what one is.

use std::convert::Infallible;
use std::sync::Arc;

use termfiles_preview_protocol::{Bitmap, Strip};

/// A PDF read: there is never one.
#[derive(Clone)]
pub struct OpenPdf {
    pub pages: usize,
    pub strips: Arc<[Strip]>,
    never: Infallible,
}

impl OpenPdf {
    pub fn draw(&self, _index: usize, _width: u32) -> Option<Bitmap> {
        match self.never {}
    }
}
