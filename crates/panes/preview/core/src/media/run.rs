//! Playing a file from one moment of it on: its pictures and its sound, kept
//! together.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use termfiles_preview_protocol::Bitmap;

use super::frames::Frames;
use super::playback::Control;
use super::probe::Source;
use super::sound::{Connect, Sound};

/// How often it is said how far a sound is, there being no pictures to say it
/// with.
const TICK: Duration = Duration::from_millis(100);

/// How often the time is set by the sound heard, and how far off it may be before
/// it is: a sound server says it some 20 ms at a time.
const CHECK: Duration = Duration::from_secs(1);
/// And when first, once it is played: how long a sound takes to be heard is only
/// told once it is.
const FIRST_CHECK: Duration = Duration::from_millis(200);
pub const OFF: Duration = Duration::from_millis(40);

/// A picture whose time has gone by is not shown, but for one this often: a video
/// drawn slower than it is to be played would stand still.
const LATE: Duration = Duration::from_millis(250);

/// The time, which goes by while it is played.
#[derive(Clone, Copy)]
struct Clock {
    at: Duration,
    /// When it was that, if it is going.
    since: Option<Instant>,
}

impl Clock {
    fn now(&self) -> Duration {
        self.at + self.since.map_or(Duration::ZERO, |since| since.elapsed())
    }

    fn set(&mut self, at: Duration) {
        self.at = at;
        self.since = Some(Instant::now());
    }

    fn stop(&mut self) {
        self.at = self.now();
        self.since = None;
    }
}

/// What plays a file from one moment of it on.
pub struct Run {
    from: Duration,
    clock: Clock,
    /// `None` once there are no more pictures, or if there are none.
    video: Option<Frames>,
    /// The next picture, read ahead of its time.
    next: Option<(Duration, Bitmap)>,
    sound: Option<Sound>,
    /// When the last picture, and the sound, are over, as far as they are.
    over: Duration,
    /// When a picture was last shown.
    shown: Instant,
    /// When the time is next to be set by the sound.
    check: Instant,
}

impl Run {
    /// Start ffmpeg on `source`, paused at `from`. Without its sound if that
    /// cannot be heard, saying why, unless sound is all there is.
    pub fn open(
        source: &Source,
        from: Duration,
        size: Option<(u32, u32)>,
        muted: Arc<AtomicBool>,
        connect: Connect,
    ) -> Result<(Self, Option<String>), String> {
        let video = size.and_then(|size| Frames::open(source, from, size));
        let sound = source
            .sound
            .map(|stream| Sound::open(source, stream, from, muted, connect))
            .transpose();
        let (sound, note) = match sound {
            Ok(sound) => (sound, None),
            Err(said) if video.is_some() => (None, Some(said)),
            Err(said) => return Err(said),
        };
        let run = Self {
            from,
            clock: Clock {
                at: from,
                since: None,
            },
            video,
            next: None,
            sound,
            over: from,
            shown: Instant::now(),
            check: Instant::now(),
        };
        Ok((run, note))
    }

    /// Where it is.
    pub fn now(&self) -> Duration {
        self.clock.now()
    }

    /// Whether there are pictures still to come.
    pub fn has_video(&self) -> bool {
        self.video.is_some() || self.next.is_some()
    }

    pub fn play(&mut self) {
        if self.clock.since.is_some() {
            return;
        }
        // The first picture is drawn before anything is heard.
        self.read_ahead();
        if let Some(sound) = &mut self.sound {
            sound.play();
        }
        self.clock.set(self.clock.at);
        self.check = Instant::now() + FIRST_CHECK;
    }

    pub fn pause(&mut self) {
        if self.clock.since.is_none() {
            return;
        }
        if let Some(sound) = &mut self.sound {
            sound.pause();
        }
        self.clock.stop();
    }

    /// Draw the pictures to come `size` large, if they are not.
    pub fn draw(&mut self, source: &Source, size: (u32, u32)) {
        if self.video.as_ref().is_some_and(|video| video.size != size) {
            self.next = None;
            self.video = Frames::open(source, self.now(), size);
        }
    }

    /// Set the time by the sound heard, every so often, unless all of it is handed
    /// over: there is nothing to tell it by then. If it can be heard no more, go on
    /// without it, and return why.
    pub fn keep_to_sound(&mut self) -> Result<(), String> {
        if Instant::now() < self.check {
            return Ok(());
        }
        self.check = Instant::now() + CHECK;
        let Some(sound) = self.sound.as_mut().filter(|sound| sound.length().is_none()) else {
            return Ok(());
        };
        let heard = match sound.heard() {
            Ok(heard) => self.from + heard,
            Err(why) => {
                self.sound = None;
                return Err(why);
            }
        };
        if self.now().abs_diff(heard) > OFF {
            self.clock.set(heard);
        }
        Ok(())
    }

    fn read_ahead(&mut self) {
        if self.next.is_none()
            && let Some(video) = &mut self.video
        {
            self.next = video.next();
            if self.next.is_none() {
                self.over = self.over.max(video.end());
                self.video = None;
            }
        }
    }

    /// Wait until the next picture is to be shown, and return it. `None` if
    /// something else is wanted first, or a [`TICK`] goes by with no pictures
    /// left.
    pub fn go_on(&mut self, control: &Control) -> Option<Bitmap> {
        loop {
            self.read_ahead();
            let now = self.clock.now();
            let Some((at, _)) = self.next else {
                let left = self.end().map_or(TICK, |end| end.saturating_sub(now));
                control.wait(left.min(TICK));
                return None;
            };
            if at > now {
                if control.wait(at - now) {
                    return None;
                }
                continue;
            }
            let (_, picture) = self.next.take()?;
            let every = self.video.as_ref().map_or(TICK, Frames::every);
            if at + every >= now || self.shown.elapsed() > LATE {
                self.shown = Instant::now();
                return Some(picture);
            }
        }
    }

    /// When it is over, once that is known.
    fn end(&self) -> Option<Duration> {
        if self.has_video() {
            return None;
        }
        match &self.sound {
            Some(sound) => Some(self.over.max(self.from + sound.length()?)),
            None => Some(self.over),
        }
    }

    pub fn is_over(&self) -> bool {
        self.end().is_some_and(|end| self.clock.now() >= end)
    }
}
