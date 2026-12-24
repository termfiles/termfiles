//! The sound of a file: ffmpeg writes it into a pipe, and what plays it takes
//! it from there as it needs it.

use std::io::Read as _;
use std::process::{Child, ChildStdout, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use super::probe::Source;
use super::{ffmpeg, stop};

/// Every sound is played in stereo, 48000 times a second two signed 16-bit
/// numbers, lowest byte first: ffmpeg turns any other into that.
pub const RATE: u32 = 48000;
pub const CHANNELS: u8 = 2;
const FRAME: usize = 2 * CHANNELS as usize;
pub const BYTES_A_SECOND: u32 = RATE * FRAME as u32;

/// What plays sound.
pub trait Output: Send {
    /// Play, or play on, returning once it is heard.
    fn play(&mut self);
    /// Stop until the next [`Self::play`].
    fn pause(&mut self);
    /// How much of it has been heard, or why no more of it will be.
    fn heard(&mut self) -> Result<Duration, String>;
}

/// Makes an output that plays what it is handed, once told to. Blocks.
pub type Connect = fn(Samples) -> Result<Box<dyn Output>, String>;

/// What an output takes the sound from.
pub struct Samples {
    out: ChildStdout,
    muted: Arc<AtomicBool>,
    taken: Arc<Taken>,
}

/// What an output has taken.
#[derive(Default)]
struct Taken {
    bytes: AtomicU64,
    /// Whether that is all there is.
    all: AtomicBool,
}

impl Samples {
    /// Fill `buffer` with what is next, silence while it is muted, and return how
    /// many bytes of it are: none once the sound is over. Blocks until ffmpeg has
    /// some.
    pub fn take(&mut self, buffer: &mut [u8]) -> usize {
        let whole = buffer.len() / FRAME * FRAME;
        let mut filled = 0;
        // At least one, and never a part of one.
        while filled == 0 || filled % FRAME != 0 {
            match self.out.read(&mut buffer[filled..whole]) {
                Ok(0) | Err(_) => {
                    self.taken.all.store(true, Ordering::Release);
                    filled -= filled % FRAME;
                    break;
                }
                Ok(count) => filled += count,
            }
        }
        if self.muted.load(Ordering::Relaxed) {
            buffer[..filled].fill(0);
        }
        self.taken.bytes.fetch_add(filled as u64, Ordering::Release);
        filled
    }
}

/// The sound of a file from a moment of it on, paused until it is played.
pub struct Sound {
    output: Box<dyn Output>,
    ffmpeg: Child,
    taken: Arc<Taken>,
}

impl Sound {
    /// That of `source` from `from` on, or why it cannot be heard. Blocks.
    pub fn open(
        source: &Source,
        stream: u32,
        from: Duration,
        muted: Arc<AtomicBool>,
        connect: Connect,
    ) -> Result<Self, String> {
        let mut ffmpeg = ffmpeg(&source.path, from, stream)
            // From the very moment asked for, though it may start later.
            .args(["-af", "aresample=async=1:first_pts=0"])
            .args(["-ar", &RATE.to_string(), "-ac", &CHANNELS.to_string()])
            .args(["-f", "s16le", "pipe:1"])
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|err| format!("cannot run ffmpeg: {err}"))?;
        let taken = Arc::<Taken>::default();
        let samples = Samples {
            out: ffmpeg.stdout.take().expect("stdout is piped"),
            muted,
            taken: taken.clone(),
        };
        match connect(samples) {
            Ok(output) => Ok(Self {
                output,
                ffmpeg,
                taken,
            }),
            Err(err) => {
                stop(&mut ffmpeg);
                Err(err)
            }
        }
    }

    pub fn play(&mut self) {
        self.output.play();
    }

    pub fn pause(&mut self) {
        self.output.pause();
    }

    /// How much of it has been heard, or why no more of it will be.
    pub fn heard(&mut self) -> Result<Duration, String> {
        self.output.heard()
    }

    /// How long it is, once all of it has been taken.
    pub fn length(&self) -> Option<Duration> {
        self.taken.all.load(Ordering::Acquire).then(|| {
            let bytes = self.taken.bytes.load(Ordering::Acquire);
            Duration::from_secs_f64(bytes as f64 / f64::from(BYTES_A_SECOND))
        })
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        stop(&mut self.ffmpeg);
    }
}
