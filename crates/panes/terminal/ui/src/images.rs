//! A terminal's Kitty graphics images, made textures for [`TerminalElement`]
//! to paint: each image uploaded once and kept until its pixels change, and
//! each placement turned into the window rectangle it covers.
//!
//! [`TerminalElement`]: crate::view::TerminalElement

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{Bounds, GlobalElementId, Pixels, Window, point, size};
use termfiles_terminal_protocol::{Image, PixelFormat, Placement, Screen};

use crate::metrics::CellMetrics;

/// Turn the snapshot's Kitty graphics images into paintable textures.
///
/// Uploading is the expensive half (a full-window preview is megabytes), and
/// the snapshot re-copies the pixels every dirty frame, so the textures are
/// cached in element state and rebuilt only when libghostty's per-image
/// generation stamp says the pixels changed. Placement geometry, by
/// contrast, is cheap and moves on every scroll, so it is recomputed against
/// the cache each frame.
///
/// `global_id` is required for element state; a standalone element (no id)
/// simply re-uploads, which keeps this usable outside a window's tree.
pub(crate) fn upload<'a>(
    bounds: Bounds<Pixels>,
    metrics: CellMetrics,
    screen: &'a Screen,
    global_id: Option<&GlobalElementId>,
    window: &mut Window,
) -> Vec<(&'a Placement, Bounds<Pixels>, Arc<gpui::RenderImage>)> {
    if screen.images.is_empty() {
        // Drop the cache with the images: a pane that cleared its graphics
        // must not keep the textures alive.
        if let Some(global_id) = global_id {
            window
                .with_element_state::<ImageCache, _>(global_id, |_, _| ((), ImageCache::default()));
        }
        return Vec::new();
    }

    let textures = move |cache: &mut ImageCache| {
        cache.sync(&screen.images);
        screen
            .placements
            .iter()
            .filter_map(|placement| {
                let texture = cache.textures.get(&placement.image)?.clone();
                Some((placement, image_quad(bounds, metrics, placement), texture))
            })
            .collect()
    };

    match global_id {
        Some(global_id) => window.with_element_state::<ImageCache, _>(global_id, |cache, _| {
            let mut cache = cache.unwrap_or_default();
            let images = textures(&mut cache);
            (images, cache)
        }),
        None => textures(&mut ImageCache::default()),
    }
}

/// Uploaded textures, kept across frames so a static image uploads once.
#[derive(Default)]
struct ImageCache {
    /// Keyed by image id; the value is the generation the texture was built
    /// from, so a retransmitted image (same id, new pixels) is re-uploaded.
    generations: HashMap<u32, u64>,
    textures: HashMap<u32, Arc<gpui::RenderImage>>,
}

impl ImageCache {
    /// Bring the textures in line with `images`, uploading only what changed.
    fn sync(&mut self, images: &[Image]) {
        self.textures
            .retain(|id, _| images.iter().any(|image| image.id == *id));
        self.generations
            .retain(|id, _| self.textures.contains_key(id));

        for image in images {
            if self.generations.get(&image.id) == Some(&image.generation) {
                continue;
            }
            self.textures
                .insert(image.id, Arc::new(render_image(image)));
            self.generations.insert(image.id, image.generation);
        }
    }
}

/// The window rectangle a placement covers.
///
/// A straight multiply of the placement's grid origin and size — no viewport
/// clipping here. `col`/`row` can be negative (the image's top scrolled off) and
/// the rectangle is expected to extend past the pane; the painter masks it, which
/// keeps the visible cells aligned with the text instead of rescaling the image
/// into the remainder.
fn image_quad(
    bounds: Bounds<Pixels>,
    metrics: CellMetrics,
    placement: &Placement,
) -> Bounds<Pixels> {
    Bounds::new(
        point(
            bounds.origin.x + metrics.advance * placement.col as f32,
            bounds.origin.y + metrics.line_height * placement.row as f32,
        ),
        size(
            metrics.advance * placement.cols.max(1) as f32,
            metrics.line_height * placement.rows.max(1) as f32,
        ),
    )
}

/// Build a GPUI texture from a decoded image.
///
/// GPUI samples BGRA (`img.rs` swaps the same two channels when it loads a file),
/// and the pixel data is not always RGBA: libghostty passes a raw `f=24`/`f=32`
/// payload through in the format it arrived in, and `icat` sends an opaque image
/// as raw RGB. So this expands to BGRA rather than assuming four bytes per pixel —
/// feeding a 3-byte format to `ImageBuffer::<Rgba<u8>>` used to panic here.
fn render_image(image: &Image) -> gpui::RenderImage {
    let pixel_count = image.width as usize * image.height as usize;
    let mut pixels = Vec::with_capacity(pixel_count * 4);

    match image.format {
        PixelFormat::Rgba => {
            // BGRA: swap red and blue, keep alpha.
            for &[red, green, blue, alpha] in image.data.as_chunks::<4>().0 {
                pixels.extend_from_slice(&[blue, green, red, alpha]);
            }
        }
        PixelFormat::Rgb => {
            for &[red, green, blue] in image.data.as_chunks::<3>().0 {
                pixels.extend_from_slice(&[blue, green, red, 0xff]);
            }
        }
        PixelFormat::GrayAlpha => {
            for &[gray, alpha] in image.data.as_chunks::<2>().0 {
                pixels.extend_from_slice(&[gray, gray, gray, alpha]);
            }
        }
        PixelFormat::Gray => {
            for &gray in &image.data {
                pixels.extend_from_slice(&[gray, gray, gray, 0xff]);
            }
        }
    }

    // A short or long buffer would mean the format and the data disagree; pad or
    // truncate so the texture is the size the placement asked for either way.
    pixels.resize(pixel_count * 4, 0);
    pixels.truncate(pixel_count * 4);

    let buffer =
        image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(image.width, image.height, pixels)
            .expect("the buffer is resized to width * height * 4 above");
    // `RenderImage` is a list of frames; every image protocol here is a single
    // still, so the one frame is passed as a one-element array.
    gpui::RenderImage::new([image::Frame::new(buffer)])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three-byte format `icat` sends for an opaque image must come out as
    /// four bytes per pixel, in BGRA order, with opaque alpha.
    ///
    /// This is the regression that reached a real terminal: a raw `f=24` payload
    /// is three bytes per pixel, and the previous renderer fed it straight to
    /// `ImageBuffer::<Rgba<u8>>`, which is a panic, not a wrong colour.
    #[test]
    fn a_raw_rgb_image_is_expanded_to_bgra() {
        // Left pixel red, right pixel white.
        let image = Image {
            id: 1,
            data: vec![255, 0, 0, 255, 255, 255],
            width: 2,
            height: 1,
            format: PixelFormat::Rgb,
            generation: 0,
        };

        let rendered = render_image(&image);
        let bytes = rendered.as_bytes(0).expect("one frame");
        let size = rendered.size(0);
        assert_eq!((size.width.0, size.height.0), (2, 1));
        assert_eq!(bytes.len(), 2 * 4, "RGBA output is four bytes per pixel");
        // Red becomes (0, 0, 255, 255) in BGRA; white stays white.
        assert_eq!(&bytes[..4], &[0, 0, 255, 255]);
        assert_eq!(&bytes[4..], &[255, 255, 255, 255]);
    }

    /// Grayscale arrives single-channel and must be replicated to BGRA.
    #[test]
    fn a_gray_image_is_expanded_to_bgra() {
        let image = Image {
            id: 1,
            data: vec![128, 200],
            width: 2,
            height: 1,
            format: PixelFormat::Gray,
            generation: 0,
        };

        let rendered = render_image(&image);
        let bytes = rendered.as_bytes(0).expect("one frame");
        assert_eq!(bytes.len(), 8);
        assert_eq!(&bytes[..4], &[128, 128, 128, 255]);
        assert_eq!(&bytes[4..], &[200, 200, 200, 255]);
    }

    /// RGBA is reordered but its alpha is preserved.
    #[test]
    fn an_rgba_image_is_reordered_to_bgra() {
        let image = Image {
            id: 1,
            data: vec![10, 20, 30, 40],
            width: 1,
            height: 1,
            format: PixelFormat::Rgba,
            generation: 0,
        };

        let rendered = render_image(&image);
        let bytes = rendered.as_bytes(0).expect("one frame");
        assert_eq!(bytes, &[30, 20, 10, 40]);
    }

    /// Whatever the format, the buffer handed to the texture is exactly the size
    /// the placement asked for, so a mismatched payload cannot panic.
    #[test]
    fn a_short_payload_is_padded_to_the_asked_for_size() {
        let image = Image {
            id: 1,
            // Half a pixel: the format and the data disagree.
            data: vec![1, 2, 3],
            width: 2,
            height: 1,
            format: PixelFormat::Rgb,
            generation: 0,
        };

        let rendered = render_image(&image);
        let bytes = rendered.as_bytes(0).expect("one frame");
        assert_eq!(bytes.len(), 8);
    }
}
