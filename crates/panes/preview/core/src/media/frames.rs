//! A video's pictures, or a sound's cover, drawn by ffmpeg to the size they are
//! shown at and read from a pipe.

use std::io::Read as _;
use std::process::{Child, ChildStdout, Stdio};
use std::time::Duration;

use termfiles_preview_protocol::Bitmap;

use super::probe::{Picture, Source};
use super::{ffmpeg, stop};

/// The most pixels a picture is drawn with: a larger one is stretched. Each is
/// carried here whole, sixty times a second.
const MOST_PIXELS: f64 = 1920.0 * 1080.0;

/// How much of a picture the pipe holds, as much as a user may ask for. The usual
/// 64 KiB is a hundredth of one, and as many turns to read it.
const PIPE: usize = 1024 * 1024;

/// How large to draw a picture of `size` to be shown in `area`: as large as
/// fits, never larger than it is.
pub fn fit(size: (u32, u32), area: (u32, u32)) -> (u32, u32) {
    let (width, height) = (f64::from(size.0), f64::from(size.1));
    let scale = (f64::from(area.0) / width)
        .min(f64::from(area.1) / height)
        .min((MOST_PIXELS / (width * height)).sqrt())
        .min(1.0);
    let length = |length: f64| ((length * scale).round() as u32).max(1);
    (length(width), length(height))
}

/// The pictures of a video, from a moment of it on.
pub struct Frames {
    ffmpeg: Child,
    out: ChildStdout,
    /// How large they are drawn.
    pub size: (u32, u32),
    from: Duration,
    rate: f64,
    /// How many have been read.
    count: u32,
}

impl Frames {
    /// Start drawing those of `source` from `from` on. `None` if there are none,
    /// or ffmpeg cannot be run.
    pub fn open(source: &Source, from: Duration, size: (u32, u32)) -> Option<Self> {
        let picture = source.picture?;
        let rate = picture.rate?;
        // From the very moment asked for, though the first may come later.
        let filter = format!("fps={rate}:start_time=0,scale={}:{}", size.0, size.1);
        let mut ffmpeg = draw(source, picture, from, &filter, None)?;
        let out = ffmpeg.stdout.take().expect("stdout is piped");
        // Only faster.
        let _ = rustix::pipe::fcntl_setpipe_size(&out, PIPE);
        Some(Self {
            ffmpeg,
            out,
            size,
            from,
            rate,
            count: 0,
        })
    }

    /// The next, with when it is to be shown. `None` once there are no more.
    /// Blocks until it is drawn.
    pub fn next(&mut self) -> Option<(Duration, Bitmap)> {
        let picture = read(&mut self.out, self.size)?;
        let at = self.end();
        self.count += 1;
        Some((at, picture))
    }

    /// When the last read is over, and the next is to be shown.
    pub fn end(&self) -> Duration {
        self.from + Duration::from_secs_f64(f64::from(self.count) / self.rate)
    }

    /// How long each is shown.
    pub fn every(&self) -> Duration {
        Duration::from_secs_f64(1.0 / self.rate)
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        stop(&mut self.ffmpeg);
    }
}

/// The one picture of `source` at `at`, or its cover. `None` if it cannot be
/// drawn. Blocks until it is.
pub fn still(source: &Source, at: Duration, size: (u32, u32)) -> Option<Bitmap> {
    let picture = source.picture?;
    let at = if picture.is_cover() {
        Duration::ZERO
    } else {
        at
    };
    let filter = format!("scale={}:{}", size.0, size.1);
    let mut ffmpeg = draw(source, picture, at, &filter, Some(1))?;
    let drawn = read(ffmpeg.stdout.as_mut().expect("stdout is piped"), size);
    stop(&mut ffmpeg);
    drawn
}

/// Start ffmpeg writing pictures of `source` from `from` on, `most` of them if it
/// is to stop there, each row by row with four bytes a pixel, as a [`Bitmap`]
/// has them.
fn draw(
    source: &Source,
    picture: Picture,
    from: Duration,
    filter: &str,
    most: Option<u32>,
) -> Option<Child> {
    let mut command = ffmpeg(&source.path, from, picture.stream);
    command.args(["-vf", filter]);
    if let Some(most) = most {
        command.args(["-frames:v", &most.to_string()]);
    }
    command
        .args(["-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"])
        .stdout(Stdio::piped())
        .spawn()
        .ok()
}

fn read(out: &mut ChildStdout, (width, height): (u32, u32)) -> Option<Bitmap> {
    let length = width as usize * height as usize * 4;
    let mut bgra = vec![0; length];
    out.read_exact(&mut bgra).ok()?;
    Some(Bitmap {
        width,
        height,
        bgra: bgra.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fits_where_it_is_shown() {
        assert_eq!(fit((1920, 1080), (960, 2000)), (960, 540));
        assert_eq!(fit((1080, 1920), (960, 960)), (540, 960));
        assert_eq!(fit((320, 200), (4000, 4000)), (320, 200), "never larger");
        assert_eq!(
            fit((3840, 2160), (3840, 2160)),
            (1920, 1080),
            "up to a limit"
        );
        assert_eq!(fit((4000, 1), (100, 100)), (100, 1), "at least a pixel");
    }
}
