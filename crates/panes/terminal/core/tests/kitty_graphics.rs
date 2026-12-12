//! Kitty graphics: does an image the child prints reach the `Screen`?
//!
//! The engine parses the protocol and decodes PNG payloads; the crate's job is to
//! copy the result into the snapshot the painter reads. These tests run a real
//! child so a mistake in that hand-off (or in the decoder registration, which
//! happens once at construction) shows up as an empty image list rather than as a
//! pane that silently draws nothing.

mod programs;

use std::time::{Duration, Instant};

use termfiles_terminal_core::Terminal;
use termfiles_terminal_protocol::{PixelFormat, Size};

fn size() -> Size {
    Size {
        cols: 40,
        rows: 10,
        cell_width: 8,
        cell_height: 16,
    }
}

/// A 2x2 raw RGB payload, the form `icat` sends for an image with no alpha.
///
/// This is the case that panicked: libghostty passes a raw `f=24` payload through
/// as three bytes per pixel rather than expanding it to RGBA, so a painter that
/// assumes four bytes per pixel aborts.
fn raw_rgb_upload() -> String {
    // Top row red, green; bottom row blue, white.
    let pixels: [u8; 12] = [
        255, 0, 0, 0, 255, 0, // red, green
        0, 0, 255, 255, 255, 255, // blue, white
    ];
    let b64 = base64(&pixels);
    format!("\x1b_Ga=T,f=24,s=2,v=2,q=2;{b64}\x1b\\")
}

/// Minimal base64, so the test does not need a dependency for twelve bytes.
fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = u32::from_be_bytes([0, b[0], b[1], b[2]]);
        for shift in [18u32, 12, 6, 0] {
            out.push(TABLE[((n >> shift) & 0x3f) as usize] as char);
        }
        match chunk.len() {
            1 => out.truncate(out.len() - 2),
            2 => out.truncate(out.len() - 1),
            _ => {}
        }
    }
    out
}

/// A 1x1 red PNG: the smallest payload that exercises the decoder path.
const RED_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";

fn kitty_upload(png_base64: &str) -> String {
    // a=T transmit+display, f=100 PNG. Split across chunks the way a real writer
    // does, so the multi-part path is covered too.
    let chunks: Vec<&str> = png_base64
        .as_bytes()
        .chunks(64)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect();
    let mut out = String::new();
    for (i, chunk) in chunks.iter().enumerate() {
        let more = usize::from(i + 1 < chunks.len());
        if i == 0 {
            out.push_str(&format!("\x1b_Ga=T,f=100,q=2,m={more};{chunk}\x1b\\"));
        } else {
            out.push_str(&format!("\x1b_Gm={more};{chunk}\x1b\\"));
        }
    }
    out
}

/// Wait until the pane reports an image, or give up.
fn wait_for_image(pane: &mut Terminal, timeout: Duration) -> Result<(usize, usize), String> {
    let deadline = Instant::now() + timeout;
    loop {
        pane.pump();
        let screen = pane.screen();
        let screen = screen.lock().expect("screen lock");
        let counts = (screen.images.len(), screen.placements.len());
        drop(screen);
        if counts.0 > 0 {
            return Ok(counts);
        }
        if Instant::now() >= deadline {
            return Err(format!("no image after {timeout:?}"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A child that prints a Kitty graphics image ends up in the snapshot.
#[test]
fn a_printed_image_reaches_the_screen() {
    // The escape sequence goes through the pty, so the child's own quoting has to
    // survive: write it with printf and an octal escape for ESC.
    let script = format!("printf '\\033_Ga=T,f=100,q=2;{RED_PNG}\\033\\\\'; sleep 30");
    let mut pane =
        Terminal::new(programs::SH, &["-c".into(), script], None, size()).expect("spawn shell");

    let (images, placements) = wait_for_image(&mut pane, Duration::from_secs(10)).expect("image");
    assert_eq!(images, 1, "the decoded image should be in the snapshot");
    assert_eq!(placements, 1, "and it should be placed on the grid");

    let screen = pane.screen();
    let screen = screen.lock().unwrap();
    let image = &screen.images[0];
    assert_eq!(image.width, 1, "the PNG is 1x1");
    assert_eq!(image.height, 1);
    assert_eq!(
        image.data.len(),
        4,
        "RGBA8: libghostty normalizes every format to 4 bytes per pixel"
    );
    assert_eq!(
        &image.data[..3],
        &[0xff, 0x00, 0x00],
        "the test PNG is red, so the decoder must not have mangled the channels"
    );
    assert!(
        image.generation > 0,
        "a stored image has a non-zero generation"
    );
}

/// The image is anchored to the grid cell the cursor was on, not to the origin.
#[test]
fn a_placement_lands_at_the_cursor() {
    let script =
        format!("printf '\\033[3;5H'; printf '\\033_Ga=T,f=100,q=2;{RED_PNG}\\033\\\\'; sleep 30");
    let mut pane =
        Terminal::new(programs::SH, &["-c".into(), script], None, size()).expect("spawn shell");

    wait_for_image(&mut pane, Duration::from_secs(10)).expect("image");

    let screen = pane.screen();
    let screen = screen.lock().unwrap();
    let placement = &screen.placements[0];
    // `CSI 3;5H` is 1-based, so the cursor is at row 2, column 4.
    assert_eq!(placement.row, 2, "placement row follows the cursor");
    assert_eq!(placement.col, 4, "placement column follows the cursor");
    assert!(placement.cols >= 1 && placement.rows >= 1);
}

/// Without an image the snapshot stays empty, so the painter does not carry
/// stale textures from a previous frame.
#[test]
fn no_image_means_no_placements() {
    let mut pane = Terminal::new(
        programs::SH,
        &["-c".into(), "printf 'just text'; sleep 30".into()],
        None,
        size(),
    )
    .expect("spawn shell");

    // Give the child time to print and the pump time to run a few times.
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        pane.pump();
        std::thread::sleep(Duration::from_millis(20));
    }

    let screen = pane.screen();
    let screen = screen.lock().unwrap();
    assert!(screen.images.is_empty());
    assert!(screen.placements.is_empty());
}

/// The chunked form (one image, several `ESC_G` continuations) is assembled.
///
/// Real writers split payloads to keep each escape sequence short; a bug in the
/// multi-part handling shows up as a truncated image or none at all.
#[test]
fn a_chunked_image_is_reassembled() {
    // Both escape characters are written as printf octal escapes, and the
    // backslash of the `ESC \` terminator as `\134` specifically: two adjacent
    // literal backslashes in the format string collapse into one, which would
    // silently join the two chunks and leave the first unterminated.
    let escaped = kitty_upload(RED_PNG)
        .replace('\\', "\\134")
        .replace('\x1b', "\\033");
    let script = format!("printf '{escaped}'; sleep 30");
    let mut pane =
        Terminal::new(programs::SH, &["-c".into(), script], None, size()).expect("spawn shell");

    let (images, _) = wait_for_image(&mut pane, Duration::from_secs(10)).expect("image");
    assert_eq!(images, 1, "the chunks belong to one image");
}

/// A raw RGB image is reported as RGB, not RGBA, and carries three bytes per pixel.
///
/// `kitty +kitten icat` sends an image with no transparency as `f=24` (raw RGB),
/// and libghostty passes that through in the format it arrived in instead of
/// expanding it. A painter that assumes four bytes per pixel panics on `icat`
/// output while everything else looks fine, which is exactly what happened.
#[test]
fn a_raw_rgb_image_is_reported_as_rgb() {
    let script = format!(
        "printf '{}'; sleep 30",
        escape_for_printf(&raw_rgb_upload())
    );
    let mut pane =
        Terminal::new(programs::SH, &["-c".into(), script], None, size()).expect("spawn shell");

    let (images, _) = wait_for_image(&mut pane, Duration::from_secs(10)).expect("image");

    let screen = pane.screen();
    let screen = screen.lock().unwrap();
    let image = &screen.images[0];
    assert_eq!(images, 1);
    assert_eq!(image.format, PixelFormat::Rgb, "f=24 stays RGB");
    assert_eq!(
        image.data.len(),
        2 * 2 * 3,
        "RGB is three bytes per pixel, not four"
    );
    // The first pixel is red: RGB order, so the leading byte is the red channel.
    assert_eq!(&image.data[..3], &[255, 0, 0], "channels stay in RGB order");
}

/// A decoded PNG is RGBA, so the two paths are distinguishable.
#[test]
fn a_png_image_is_reported_as_rgba() {
    let script = format!(
        "printf '{}'; sleep 30",
        escape_for_printf(&kitty_upload(RED_PNG))
    );
    let mut pane =
        Terminal::new(programs::SH, &["-c".into(), script], None, size()).expect("spawn shell");

    wait_for_image(&mut pane, Duration::from_secs(10)).expect("image");

    let screen = pane.screen();
    let screen = screen.lock().unwrap();
    assert_eq!(screen.images[0].format, PixelFormat::Rgba);
    assert_eq!(screen.images[0].data.len(), 4, "1x1 RGBA");
}

/// Escape a Kitty sequence for `printf`: ESC and the terminator's backslash both
/// have to be octal, or two adjacent literal backslashes collapse into one.
fn escape_for_printf(seq: &str) -> String {
    seq.replace('\\', "\\134").replace('\x1b', "\\033")
}
