//! What stands in for [`media`](self) in a build without the `media` feature:
//! nothing is ever played, and a sound or a video is a file that is not text.

use std::convert::Infallible;
use std::path::Path;
use std::time::Duration;

use termfiles_preview_protocol::Media;

/// A sound or a video that can be played: there is never one.
pub struct Source(Infallible);

/// One shown, and what a job did for it: there is never either.
pub struct Playback(Infallible);
pub struct Stepped(Infallible);

pub fn is_media(_extension: &str) -> bool {
    false
}

pub fn probe(_path: &Path) -> Result<Source, String> {
    Err("this build plays nothing".to_string())
}

impl Playback {
    pub fn new(source: Source, _muted: bool) -> (Self, Box<Media>) {
        match source.0 {}
    }

    pub fn toggle_play(&self, _shown: &mut Media) {
        match self.0 {}
    }

    pub fn seek(&self, _to: Duration, _shown: &mut Media) {
        match self.0 {}
    }

    pub fn mute(&self, _muted: bool, _shown: &mut Media) {
        match self.0 {}
    }

    pub fn fit(&self, _area: (u32, u32)) {
        match self.0 {}
    }

    pub fn next_step(&mut self) -> Option<fn() -> Stepped> {
        match self.0 {}
    }

    pub fn close(self) -> fn() {
        match self.0 {}
    }

    pub fn finish(&mut self, stepped: Stepped, _shown: &mut Media) {
        match stepped.0 {}
    }
}
