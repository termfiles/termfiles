//! The sound or video shown, as the core holds it, and what its jobs are told.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use termfiles_preview_protocol::{Bitmap, Media};

use super::player::Player;
use super::probe::{Picture, Source};
use super::pulse;
use super::sound::Connect;

/// What the user has asked for, told to the job that plays.
pub struct Control {
    wanted: Mutex<Wanted>,
    /// Woken at each change of it.
    changed: Condvar,
    pub muted: Arc<AtomicBool>,
}

#[derive(Clone, Default)]
pub struct Wanted {
    pub playing: bool,
    pub seek: Option<Duration>,
    /// How many pixels its picture is shown in.
    pub area: Option<(u32, u32)>,
    /// Whether it is no longer shown.
    pub closed: bool,
    /// Whether any of this has changed since a job last looked.
    new: bool,
}

impl Control {
    fn wanted(&self) -> MutexGuard<'_, Wanted> {
        self.wanted.lock().expect("no job panics holding it")
    }

    fn ask(&self, change: impl FnOnce(&mut Wanted)) {
        let mut wanted = self.wanted();
        change(&mut wanted);
        wanted.new = true;
        self.changed.notify_all();
    }

    /// What is wanted now, as seen by a job, which does all of it.
    pub fn take(&self) -> Wanted {
        let mut wanted = self.wanted();
        let taken = wanted.clone();
        wanted.seek = None;
        wanted.new = false;
        taken
    }

    /// Wait this long, or until something else is wanted: whether it is.
    pub fn wait(&self, time: Duration) -> bool {
        let (wanted, _) = self
            .changed
            .wait_timeout_while(self.wanted(), time, |wanted| !wanted.new)
            .expect("no job panics holding it");
        wanted.new
    }
}

/// The sound or video shown.
pub struct Playback {
    control: Arc<Control>,
    /// Only ever locked by a job, which may hold it until the next picture.
    player: Arc<Mutex<Player>>,
    /// Whether a job is at it.
    stepping: bool,
}

/// What a job did.
pub struct Stepped {
    pub picture: Option<Bitmap>,
    pub position: Duration,
    /// Whether it no longer plays, being over, or for what `note` says.
    pub stopped: bool,
    pub note: Option<String>,
}

impl Playback {
    /// `source`, paused at its start, and what is shown of it.
    pub fn new(source: Source, muted: bool) -> (Self, Box<Media>) {
        Self::with_output(source, muted, pulse::connect)
    }

    pub(super) fn with_output(source: Source, muted: bool, connect: Connect) -> (Self, Box<Media>) {
        let video = source.picture.filter(|picture| !picture.is_cover());
        let shown = Box::new(Media {
            size: video.map(|Picture { size, .. }| size),
            title: source.title.clone(),
            artist: source.artist.clone(),
            duration: source.duration,
            position: Duration::ZERO,
            playing: false,
            muted: source.sound.map(|_| muted),
            picture: None,
            pictured: source.picture.is_some(),
            note: None,
        });
        let control = Arc::new(Control {
            wanted: Mutex::default(),
            changed: Condvar::new(),
            muted: Arc::new(AtomicBool::new(muted)),
        });
        let player = Player::new(source, connect, control.clone());
        let playback = Self {
            control,
            player: Arc::new(Mutex::new(player)),
            stepping: false,
        };
        (playback, shown)
    }

    pub fn toggle_play(&self, shown: &mut Media) {
        shown.playing = !shown.playing;
        shown.note = None;
        self.control.ask(|wanted| wanted.playing = shown.playing);
    }

    pub fn seek(&self, to: Duration, shown: &mut Media) {
        let to = shown.duration.map_or(to, |end| to.min(end));
        shown.position = to;
        shown.note = None;
        self.control.ask(|wanted| wanted.seek = Some(to));
    }

    pub fn mute(&self, muted: bool, shown: &mut Media) {
        shown.muted = shown.muted.map(|_| muted);
        self.control.muted.store(muted, Ordering::Relaxed);
    }

    pub fn fit(&self, area: (u32, u32)) {
        if self.control.wanted().area != Some(area) {
            self.control.ask(|wanted| wanted.area = Some(area));
        }
    }

    /// The next job, if there is anything to do and none is doing it.
    pub fn next_step(&mut self) -> Option<impl FnOnce() -> Stepped + Send + use<>> {
        let anything = {
            let wanted = self.control.wanted();
            wanted.playing || wanted.new
        };
        if self.stepping || !anything {
            return None;
        }
        self.stepping = true;
        let player = self.player.clone();
        Some(move || player.lock().expect("no job panics holding it").step())
    }

    /// Show what a job did.
    pub fn finish(&mut self, stepped: Stepped, shown: &mut Media) {
        self.stepping = false;
        let mut wanted = self.control.wanted();
        // Gone from since, to where `shown` says already.
        if wanted.seek.is_some() {
            return;
        }
        if stepped.stopped && !wanted.new {
            wanted.playing = false;
            shown.playing = false;
        }
        shown.position = stepped.position;
        if stepped.picture.is_some() {
            shown.picture = stepped.picture;
        }
        if stepped.note.is_some() {
            shown.note = stepped.note;
        }
    }

    /// Stop it for good: the job that ends its ffmpeg and its sound, which it
    /// waits for.
    pub fn close(self) -> impl FnOnce() + Send + use<> {
        // So that a job at it is done with it soon, and one to come does nothing.
        self.control.ask(|wanted| wanted.closed = true);
        move || self.player.lock().expect("no job panics holding it").stop()
    }
}
