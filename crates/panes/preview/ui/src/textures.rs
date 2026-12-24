//! Making textures of what the core drew, and letting go of them.

use std::sync::Arc;

use gpui::{App, RenderImage};
use termfiles_preview_protocol::Bitmap;

/// A bitmap made into a texture once, rather than each frame.
#[derive(Clone)]
pub struct Texture {
    of: Bitmap,
    pub image: Arc<RenderImage>,
}

impl Texture {
    /// One of `bitmap`, already in the blue-first order gpui samples.
    pub fn new(bitmap: &Bitmap) -> Self {
        let buffer = image::RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.bgra.to_vec())
            .expect("a bitmap's pixels fill its width and height");
        Self {
            of: bitmap.clone(),
            image: Arc::new(RenderImage::new([image::Frame::new(buffer)])),
        }
    }

    pub fn is_of(&self, bitmap: &Bitmap) -> bool {
        Arc::ptr_eq(&self.of.bgra, &bitmap.bgra)
    }
}

/// Let go of these textures, which stay in each window's atlas until then:
/// once the window now being updated, if one is, can be reached again.
pub fn let_go_of(textures: impl IntoIterator<Item = Texture>, cx: &mut App) {
    let images: Vec<_> = textures.into_iter().map(|texture| texture.image).collect();
    if !images.is_empty() {
        cx.defer(|cx| {
            for image in images {
                cx.drop_image(image, None);
            }
        });
    }
}
