//! The PNG decoder libghostty uses for Kitty graphics images.
//!
//! `libghostty-vt` ships a `RustPngDecoder`, but not a way to construct one: its
//! buffer field is private and there is no `new`, so the doc example calling
//! `RustPngDecoder::new()` does not compile. Implementing the trait here is
//! small, keeps the dependency explicit, and lets the buffer be reused across
//! images instead of allocated per decode.

use std::io::Cursor;

use libghostty_vt::alloc::{Allocator, Bytes};
use libghostty_vt::kitty::graphics::{DecodePng, DecodedImage};
use png::{Decoder, Transformations};

/// Decodes PNG payloads into the 8-bit RGBA libghostty requires.
#[derive(Default)]
pub struct PngDecoder {
    /// Reused across decodes; a large image is decoded once per frame at most.
    buf: Vec<u8>,
}

impl DecodePng for PngDecoder {
    fn decode_png<'alloc>(
        &mut self,
        alloc: &'alloc Allocator<'_>,
        data: &[u8],
    ) -> Option<DecodedImage<'alloc>> {
        let mut decoder = Decoder::new(Cursor::new(data));
        // libghostty only accepts RGBA8: expand palette and grayscale to RGBA and
        // drop 16-bit channels back to 8.
        decoder.set_transformations(Transformations::ALPHA | Transformations::STRIP_16);

        let mut reader = decoder.read_info().ok()?;
        let size = reader.output_buffer_size()?;
        self.buf.clear();
        self.buf.resize(size, 0);
        let info = reader.next_frame(&mut self.buf).ok()?;

        let mut bytes = Bytes::new_with_alloc(alloc, info.buffer_size()).ok()?;
        bytes.copy_from_slice(&self.buf[..info.buffer_size()]);
        Some(DecodedImage {
            width: info.width,
            height: info.height,
            data: bytes,
        })
    }
}
