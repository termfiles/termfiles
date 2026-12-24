//! What plays a sound or a video, a step at a time.

use std::sync::Arc;
use std::time::Duration;

use termfiles_preview_protocol::Bitmap;

use super::frames::{fit, still};
use super::playback::{Control, Stepped};
use super::probe::Source;
use super::run::Run;
use super::sound::Connect;

/// A sound or a video being played, or paused.
pub struct Player {
    source: Source,
    connect: Connect,
    control: Arc<Control>,
    /// Where it is, while it is paused.
    position: Duration,
    /// Whether that is its end, from which it plays from its start again.
    ended: bool,
    /// How large the picture now shown was drawn, if it is the one at
    /// `position`.
    drawn: Option<(u32, u32)>,
    /// What plays it, kept while it is paused.
    run: Option<Run>,
}

impl Player {
    pub fn new(source: Source, connect: Connect, control: Arc<Control>) -> Self {
        Self {
            source,
            connect,
            control,
            position: Duration::ZERO,
            ended: false,
            drawn: None,
            run: None,
        }
    }

    /// Do what is wanted now, and, if that is to play, go on to the next picture,
    /// or for a moment if there is none. Blocks for that long.
    pub fn step(&mut self) -> Stepped {
        let wanted = self.control.take();
        let mut stepped = Stepped {
            picture: None,
            position: self.position,
            stopped: false,
            note: None,
        };
        if wanted.closed {
            return stepped;
        }
        if let Some(to) = wanted.seek {
            self.go(to);
        }
        let picture = self.source.picture;
        let size = picture
            .zip(wanted.area)
            .map(|(picture, area)| fit(picture.size, area));
        if wanted.playing {
            if self.ended {
                self.go(Duration::ZERO);
            }
            match self.play(size) {
                Ok(played) => {
                    (stepped.picture, stepped.note) = played;
                    stepped.stopped = self.ended;
                }
                Err(why) => {
                    self.run = None;
                    stepped.note = Some(why);
                    stepped.stopped = true;
                }
            }
        } else {
            self.pause();
        }
        // A cover, or the video where it stands.
        let moving = wanted.playing && self.run.as_ref().is_some_and(Run::has_video);
        if let Some(size) = size
            && self.drawn != Some(size)
            && !moving
        {
            stepped.picture = still(&self.source, self.position, size);
            if stepped.picture.is_none() && self.position.is_zero() {
                stepped
                    .note
                    .get_or_insert("its picture could not be drawn".to_string());
            }
            self.drawn = Some(size);
        }
        stepped.position = self.position;
        stepped
    }

    /// End its ffmpeg and its sound, waiting for them.
    pub fn stop(&mut self) {
        self.run = None;
    }

    /// Be paused at `to`.
    fn go(&mut self, to: Duration) {
        self.run = None;
        self.position = to;
        self.ended = false;
        // A cover is the same everywhere.
        if self.source.picture.is_some_and(|it| !it.is_cover()) {
            self.drawn = None;
        }
    }

    fn pause(&mut self) {
        if let Some(run) = &mut self.run {
            run.pause();
            self.position = run.now();
        }
    }

    /// Play on until the next picture is to be shown, `size` large, and return it
    /// and what went wrong, if there is either, or why it cannot be played.
    fn play(
        &mut self,
        size: Option<(u32, u32)>,
    ) -> Result<(Option<Bitmap>, Option<String>), String> {
        let (run, mut note) = match &mut self.run {
            Some(run) => (run, None),
            none => {
                let muted = self.control.muted.clone();
                let (run, note) =
                    Run::open(&self.source, self.position, size, muted, self.connect)?;
                (none.insert(run), note)
            }
        };
        run.play();
        if let Some(size) = size {
            run.draw(&self.source, size);
        }
        if let Err(why) = run.keep_to_sound() {
            if !run.has_video() {
                self.position = run.now();
                return Err(why);
            }
            note = Some(why);
        }
        let picture = run.go_on(&self.control);
        self.position = run.now();
        if let Some(picture) = &picture {
            self.drawn = Some((picture.width, picture.height));
        }
        if run.is_over() {
            self.position = self.source.duration.unwrap_or(self.position);
            self.ended = true;
            self.run = None;
        }
        Ok((picture, note))
    }
}
