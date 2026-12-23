//! Which strips of a PDF's pages to draw, and which to keep.
//!
//! Those in view are drawn, and a few on either side for them to be there as
//! they are scrolled to. The others are let go of: one takes some megabytes.
//! They are drawn one at a time, so that what is drawn next is what is in view
//! by then, however fast it is scrolled.

use std::collections::BTreeMap;
use std::ops::Range;

use termfiles_preview_protocol::{PAGE_WIDTH, Pdf};

use crate::pdf::OpenPdf;

/// How many strips on either side of those in view are drawn too.
const NEAR: usize = 2;

/// The strips of the PDF shown.
pub struct Strips {
    pub pdf: OpenPdf,
    in_view: Range<usize>,
    /// How many pixels wide they are to be drawn: as wide as they are shown,
    /// as text is blurred by drawing it larger or smaller than that.
    width: u32,
    /// How many pixels wide each strip there is was drawn.
    widths: BTreeMap<usize, u32>,
    /// The one being drawn, and how wide.
    drawing: Option<(usize, u32)>,
}

impl Strips {
    pub fn new(pdf: OpenPdf) -> Self {
        Self {
            pdf,
            in_view: 0..0,
            width: 0,
            widths: BTreeMap::new(),
            drawing: None,
        }
    }

    /// These are in view, `width` pixels wide. Lets go of those no longer near.
    pub fn show(&mut self, strips: Range<usize>, width: u32, shown: &mut Pdf) {
        let count = self.pdf.strips.len();
        self.in_view = strips.start.min(count)..strips.end.min(count);
        self.width = width.clamp(1, PAGE_WIDTH);
        let near = self.near();
        self.widths.retain(|index, _| near.contains(index));
        shown.drawn.retain(|index, _| near.contains(index));
    }

    fn near(&self) -> Range<usize> {
        if self.in_view.is_empty() {
            return 0..0;
        }
        let end = (self.in_view.end + NEAR).min(self.pdf.strips.len());
        self.in_view.start.saturating_sub(NEAR)..end
    }

    /// The next strip to draw and how wide, if one is to be and none is being:
    /// those in view first, then those after it.
    pub fn start_next(&mut self) -> Option<(usize, u32)> {
        if self.drawing.is_some() {
            return None;
        }
        let near = self.near();
        let after = self.in_view.end..near.end;
        let before = near.start..self.in_view.start.max(near.start);
        self.drawing = { self.in_view.clone().chain(after).chain(before.rev()) }
            .find(|index| self.widths.get(index) != Some(&self.width))
            .map(|index| (index, self.width));
        self.drawing
    }

    /// The one being drawn is. Whether it is still to be shown.
    pub fn finish(&mut self) -> Option<usize> {
        let (index, width) = self.drawing.take()?;
        self.near().contains(&index).then(|| {
            self.widths.insert(index, width);
            index
        })
    }
}
