//! A PDF's pages one below the other, as wide as the pane, in a list that is
//! scrolled. Which of them are in view is known once they are laid out, and
//! told to the core then, which draws those.
//!
//! What the list has is not pages but strips of them: a page many screens high
//! is several, each drawn by itself (see [`Pdf`]).

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Entity, ListAlignment, ListState, ObjectFit, Pixels, RenderImage, Window,
    canvas, div, img, list, px, rgb,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use termfiles_preview_protocol::{Bitmap, DrawnStrip, Pdf, Strip};

use crate::pane::PreviewPane;

/// The space on either side of a page, and below it.
const MARGIN: Pixels = px(8.0);

/// The pages of the PDF shown, as the UI holds them.
pub struct PagesShown {
    strips: Arc<[Strip]>,
    scroll: ListState,
    /// The strips drawn, each made into a texture once rather than each frame,
    /// with the bitmap it was made of.
    textures: BTreeMap<usize, (Bitmap, Arc<RenderImage>)>,
    /// What the core was last told is in view, and how many pixels wide.
    in_view: Option<(Range<usize>, u32)>,
}

impl PagesShown {
    pub fn new(pdf: &Pdf) -> Self {
        // Each is measured, not only those in view, for the scrollbar to be
        // right: it takes no more than its size.
        let scroll = ListState::new(pdf.strips.len(), ListAlignment::Top, px(0.0)).measure_all();
        Self {
            strips: pdf.strips.clone(),
            scroll,
            textures: BTreeMap::new(),
            in_view: None,
        }
    }

    /// Whether these are the pages of `pdf`, rather than of one shown before.
    pub fn are_of(&self, pdf: &Pdf) -> bool {
        Arc::ptr_eq(&self.strips, &pdf.strips)
    }

    /// Where it is scrolled to.
    pub fn scroll(&self) -> &ListState {
        &self.scroll
    }

    /// The texture of the strip at `index`, if it is drawn.
    pub fn texture(&self, index: usize) -> Option<&Arc<RenderImage>> {
        self.textures.get(&index).map(|(_, image)| image)
    }

    /// Make textures of the strips of `pdf` newly drawn, and let go of those it
    /// no longer has.
    pub fn sync(&mut self, pdf: &Pdf, cx: &mut App) {
        let mut before = std::mem::take(&mut self.textures);
        for (index, strip) in &pdf.drawn {
            let DrawnStrip::Drawn(bitmap) = strip else {
                continue;
            };
            let same = |made: &Bitmap| Arc::ptr_eq(&made.bgra, &bitmap.bgra);
            let texture = match before.remove(index) {
                Some((made, image)) if same(&made) => image,
                replaced => {
                    let_go_of(replaced, cx);
                    Arc::new(render_image(bitmap))
                }
            };
            self.textures.insert(*index, (bitmap.clone(), texture));
        }
        let_go_of(before.into_values(), cx);
    }

    /// Let go of every texture.
    pub fn close(self, cx: &mut App) {
        let_go_of(self.textures.into_values(), cx);
    }

    /// Note that these are in view. Whether the core was told otherwise.
    pub fn now_in_view(&mut self, strips: Range<usize>, width: u32) -> bool {
        if self.width() != Some(width) {
            // Each strip is as high as its rows of pixels at this width.
            self.scroll.remeasure();
        }
        let now = Some((strips, width));
        let changed = self.in_view != now;
        self.in_view = now;
        changed
    }

    /// How many pixels wide the pages are shown, once laid out.
    fn width(&self) -> Option<u32> {
        self.in_view.as_ref().map(|(_, width)| *width)
    }
}

/// Let go of these textures, which stay in each window's atlas until then:
/// once the window now being updated, if one is, can be reached again.
fn let_go_of(textures: impl IntoIterator<Item = (Bitmap, Arc<RenderImage>)>, cx: &mut App) {
    let images: Vec<_> = textures.into_iter().map(|(_, image)| image).collect();
    if !images.is_empty() {
        cx.defer(|cx| {
            for image in images {
                cx.drop_image(image, None);
            }
        });
    }
}

/// A texture of `bitmap`, already in the blue-first order gpui samples.
fn render_image(bitmap: &Bitmap) -> RenderImage {
    let buffer = image::RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.bgra.to_vec())
        .expect("a bitmap's pixels fill its width and height");
    RenderImage::new([image::Frame::new(buffer)])
}

/// The pages drawn, filling the space given.
pub fn view(pane: Entity<PreviewPane>, pages: &PagesShown, pdf: &Pdf, muted: u32) -> AnyElement {
    let scroll = pages.scroll.clone();
    let strips = pages.strips.clone();
    let width = pages.width();
    let shown: BTreeMap<usize, Option<Arc<RenderImage>>> = { pdf.drawn.keys() }
        .map(|index| (*index, pages.texture(*index).cloned()))
        .collect();
    let strip = move |index: usize, window: &Window| {
        let strip = strips[index];
        let paper = div()
            .debug_selector(move || format!("preview-strip {index}"))
            .w_full()
            .bg(rgb(0xffffff));
        // As high as it is in whole pixels: an image drawn as large as it is
        // shown is then shown as it is, and the next strip starts at a pixel.
        let paper = match width {
            Some(width) => paper.h(px(strip.rows(width).len() as f32 / window.scale_factor())),
            None => paper.aspect_ratio(1.0 / (strip.bottom - strip.top)),
        };
        let paper = match shown.get(&index) {
            Some(Some(image)) => {
                paper.child(img(image.clone()).object_fit(ObjectFit::Fill).size_full())
            }
            Some(None) => paper
                .p(px(8.0))
                .text_color(rgb(muted))
                .child(format!("Page {} could not be drawn", strip.page + 1)),
            None => paper,
        };
        div()
            .w_full()
            .px(MARGIN)
            .when(strip.last, |strip| strip.pb(MARGIN))
            .child(paper)
    };
    div()
        .relative()
        .size_full()
        .child(
            list(scroll.clone(), move |index, window, _| {
                strip(index, window).into_any_element()
            })
            .size_full(),
        )
        .child(
            // Laid out after the list, and so once it knows what is in view.
            canvas(
                {
                    let scroll = scroll.clone();
                    move |bounds, window, cx| {
                        let strips = in_view(&scroll);
                        // From the pixel its left edge is on to that of its right,
                        // rounded as gpui does to draw it.
                        let pixel =
                            |at: Pixels| (f32::from(at) * window.scale_factor() - 0.5).ceil();
                        let left = pixel(bounds.left() + MARGIN);
                        let width = pixel(bounds.right() - MARGIN) - left;
                        if strips.is_empty() || width < 1.0 {
                            return;
                        }
                        cx.defer(move |cx| {
                            pane.update(cx, |pane, cx| {
                                pane.strips_in_view(strips, width as u32, cx);
                            });
                        });
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .vertical_scrollbar(&scroll)
        .into_any_element()
}

/// Which strips are in view, as `scroll` was last laid out.
fn in_view(scroll: &ListState) -> Range<usize> {
    let bottom = scroll.viewport_bounds().bottom();
    let first = scroll.logical_scroll_top().item_ix;
    let beyond = (first..scroll.item_count())
        .find(|index| { scroll.bounds_for_item(*index) }.is_none_or(|page| page.top() >= bottom));
    first..beyond.unwrap_or(scroll.item_count())
}
