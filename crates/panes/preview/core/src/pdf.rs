//! Opening a PDF, and drawing its pages, a strip at a time, with hayro.
//!
//! hayro is new and reads what others wrote: a panic in it is caught, and what
//! it was at is said not to be drawn, rather than taking the window down.

use std::iter;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;

use hayro::hayro_interpret::util::TransformExt as _;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings};
use termfiles_preview_protocol::{Bitmap, Strip};

/// About how high a strip is, in widths of its page: a sheet of paper is one.
const STRIP_HEIGHT: f32 = 1.5;

/// How many times higher than wide, or wider than high, a page may be. One past
/// that is not drawn: it says something absurd, and would be endless strips.
const MOST_RATIO: f32 = 2000.0;

/// A PDF read, for its pages to be drawn from.
#[derive(Clone)]
pub struct OpenPdf {
    pdf: Arc<Pdf>,
    pub pages: usize,
    pub strips: Arc<[Strip]>,
}

impl OpenPdf {
    /// Read the PDF in `bytes`, or say why it cannot be.
    pub fn new(bytes: Vec<u8>) -> Result<Self, String> {
        let open = || {
            let pdf = Pdf::new(bytes).map_err(|err| err.to_string())?;
            let pages = pdf.pages().len();
            if pages == 0 {
                return Err("the PDF has no pages".to_string());
            }
            let strips = { pdf.pages().iter().enumerate() }
                .flat_map(|(index, page)| {
                    // One that is not drawn has a place all the same.
                    strips(index, ratio(page.render_dimensions()).unwrap_or(1.0))
                })
                .collect();
            Ok(Self {
                pdf: Arc::new(pdf),
                pages,
                strips,
            })
        };
        panic::catch_unwind(AssertUnwindSafe(open))
            .unwrap_or_else(|_| Err("the PDF could not be read".to_string()))
    }

    /// Draw strip `index` on white, its page `width` pixels wide. `None` if it
    /// cannot be. Blocks for as long as that takes, a tenth of a second or so.
    pub fn draw(&self, index: usize, width: u32) -> Option<Bitmap> {
        let strip = self.strips.get(index)?;
        panic::catch_unwind(AssertUnwindSafe(|| draw(&self.pdf, strip, width)))
            .ok()
            .flatten()
    }
}

/// How many times higher than wide a page is, unless that makes no sense.
fn ratio((width, height): (f32, f32)) -> Option<f32> {
    let ratio = height / width;
    let sensible = width > 0.0 && (1.0 / MOST_RATIO..=MOST_RATIO).contains(&ratio);
    sensible.then_some(ratio)
}

/// The strips of page `page`, `ratio` times higher than wide.
fn strips(page: usize, ratio: f32) -> impl Iterator<Item = Strip> {
    let count = (ratio / STRIP_HEIGHT).round().max(1.0) as usize;
    let mut top = 0.0;
    iter::successors(Some(1), |nth| Some(nth + 1))
        .take(count)
        .map(move |nth| {
            let bottom = ratio * nth as f32 / count as f32;
            Strip {
                page,
                top: std::mem::replace(&mut top, bottom),
                bottom,
                last: nth == count,
            }
        })
}

fn draw(pdf: &Pdf, strip: &Strip, width: u32) -> Option<Bitmap> {
    let page = pdf.pages().get(strip.page)?;
    let size = page.render_dimensions();
    ratio(size)?;
    let rows = strip.rows(width);
    let height = rows.end - rows.start;
    let transform = Affine::translate((0.0, -f64::from(rows.start)))
        * Affine::scale(f64::from(width) / f64::from(size.0))
        * page.initial_transform(true).to_kurbo();
    let mut context = RenderContext::new(width.try_into().ok()?, height.try_into().ok()?);
    hayro::render_into(
        page,
        &RenderCache::new(),
        &Default::default(),
        &RenderSettings::default(),
        &mut context,
        transform,
    );
    context.flush();
    let mut pixmap = Pixmap::new(context.width(), context.height());
    context.render_with(
        &mut pixmap,
        &mut Resources::default(),
        RasterizerSettings {
            target_init: TargetInit::Clear(WHITE),
            ..Default::default()
        },
    );
    // Drawn on white, every pixel is opaque, so premultiplied is straight.
    let mut bgra = pixmap.data_as_u8_slice().to_vec();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Bitmap {
        width,
        height,
        bgra: bgra.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::a_pdf;

    #[test]
    fn a_page_is_drawn_on_white() {
        let pdf = OpenPdf::new(a_pdf(2)).unwrap();
        let page = pdf.draw(1, 1600).expect("drawn");
        assert_eq!((page.width, page.height), (1600, 800));
        let pixel = |x: u32, y: u32| {
            let at = ((y * page.width + x) * 4) as usize;
            page.bgra[at..at + 4].to_vec()
        };
        assert_eq!(
            pixel(400, 400),
            [255, 0, 0, 255],
            "blue, as blue green red alpha"
        );
        assert_eq!(pixel(1200, 400), [255, 255, 255, 255], "white beside it");
        assert_eq!(pdf.draw(2, 1600), None, "no such page");
    }

    /// A sheet of paper is one strip. A higher page is several, each starting
    /// where the one before ends, to the page's end.
    #[test]
    fn a_high_page_is_cut_into_strips() {
        let sheet: Vec<_> = strips(3, 1.414).collect();
        let whole = Strip {
            page: 3,
            top: 0.0,
            bottom: 1.414,
            last: true,
        };
        assert_eq!(sheet, [whole]);
        assert_eq!(strips(0, 0.01).count(), 1);

        let high: Vec<_> = strips(0, 24.3).collect();
        assert_eq!(high.len(), 16);
        for width in [1, 333, 1000] {
            let mut end = 0;
            for strip in &high {
                let rows = strip.rows(width);
                assert_eq!(rows.start, end);
                end = rows.end;
            }
            assert_eq!(end, (24.3 * width as f32).round() as u32);
        }
        assert!(high[15].last && high[..15].iter().all(|strip| !strip.last));
    }

    /// Each strip shows its own part of the page: here the lower half of the
    /// page is filled, all of it in the lower strips.
    #[test]
    fn a_strip_is_drawn_from_its_part_of_the_page() {
        let bytes = String::from_utf8(a_pdf(1)).unwrap();
        // As long as what they replace, for the offsets after them to hold.
        let bytes = bytes
            .replace("[0 0 200 100]", "[0 0 010 200]")
            .replace("0 0 100 100 re", "0 0 010 100 re");
        let pdf = OpenPdf::new(bytes.into_bytes()).unwrap();
        assert_eq!(pdf.strips.len(), 13);
        let middle = |index: usize| {
            let strip = pdf.draw(index, 100).expect("drawn");
            let at = (strip.height / 2 * strip.width + strip.width / 2) as usize * 4;
            strip.bgra[at..at + 4].to_vec()
        };
        for index in 0..6 {
            assert_eq!(middle(index), [255, 255, 255, 255], "strip {index}");
        }
        for index in 7..13 {
            assert_eq!(middle(index), [255, 0, 0, 255], "strip {index}");
        }
    }

    #[test]
    fn a_page_of_an_absurd_size_is_not_drawn() {
        for absurd in [(0.0, 100.0), (f32::NAN, 1.0), (1.0, 1e9)] {
            assert_eq!(ratio(absurd), None, "{absurd:?}");
        }
        let bytes = String::from_utf8(a_pdf(1)).unwrap();
        // As long as what it replaces, for the offsets after it to hold.
        let bytes = bytes.replace("[0 0 200 100]", "[0 0 1 90000]");
        let pdf = OpenPdf::new(bytes.into_bytes()).unwrap();
        assert_eq!(pdf.strips.len(), 1, "it has a place all the same");
        assert_eq!(pdf.draw(0, 1600), None);
    }
}
