//! termfiles' own icon, `assets/termfiles.svg`, built into the binary.
//!
//! A desktop finds an app's icon by its `.desktop` file, which the flake's
//! package installs with the icon: on Wayland, by the window's app id. X11
//! window managers read the window's own `_NET_WM_ICON` instead, which gpui
//! sets from an image handed to it, so that is drawn here from the SVG.

use std::sync::Arc;

use image::RgbaImage;

/// The icon, as it is in the repository.
const SVG: &[u8] = include_bytes!("../../../assets/termfiles.svg");

/// The size the X11 icon is drawn at: a window manager scales it from
/// there, for a title bar or a task switcher.
const SIZE: u32 = 128;

/// The icon drawn at [`SIZE`], or `None` (with a warning) if it cannot be,
/// which leaves the window without one.
pub fn window_icon() -> Option<Arc<RgbaImage>> {
    match draw(SIZE) {
        Ok(image) => Some(Arc::new(image)),
        Err(error) => {
            log::warn!("could not draw the window icon: {error}");
            None
        }
    }
}

/// Draws the icon `size` pixels square, as straight (not premultiplied)
/// RGBA, which is what gpui writes into `_NET_WM_ICON`.
fn draw(size: u32) -> Result<RgbaImage, String> {
    let tree = resvg::usvg::Tree::from_data(SVG, &resvg::usvg::Options::default())
        .map_err(|error| error.to_string())?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).ok_or("an empty size")?;
    let scale = size as f32 / tree.size().width().max(tree.size().height());
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let pixels = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    RgbaImage::from_raw(size, size, pixels).ok_or_else(|| "a short image".to_string())
}

#[cfg(test)]
mod tests {
    use super::draw;

    #[test]
    fn the_icon_draws() {
        let image = draw(64).expect("drawn");
        assert_eq!(image.dimensions(), (64, 64));
        // Something is drawn, and the corners, outside the folder, are clear.
        assert!(image.pixels().any(|pixel| pixel.0[3] == 255));
        assert_eq!(image.get_pixel(0, 0).0[3], 0);
    }
}
