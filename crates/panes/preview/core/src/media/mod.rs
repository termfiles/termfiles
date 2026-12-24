//! Playing a sound or a video, with ffmpeg.
//!
//! ffmpeg is run rather than linked: it reads what any program wrote, and one it
//! fails on takes only itself down. One draws a video's pictures and another
//! writes its sound, each into a pipe, where it waits for as long as what it
//! wrote is not taken. Nothing it reads leads it to the network.
//!
//! It is played by one job after another: each does what has been asked for
//! since the last, waits until the next picture is to be shown, and hands that
//! back (`Player::step`). So nothing here is a thread of the core's own, and
//! what is asked for while a job waits wakes it (`Control`). A picture is shown
//! when the sound is heard that goes with it (`Run`).

mod frames;
mod playback;
mod player;
mod probe;
mod pulse;
mod run;
mod sound;
#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

pub use playback::{Playback, Stepped};
pub use probe::{Source, probe};

/// ffmpeg, at the path the flake built in, or else on `PATH`.
const FFMPEG: &str = match option_env!("TERMFILES_FFMPEG") {
    Some(path) => path,
    None => "ffmpeg",
};

/// Whether a file with this extension, in lower case, is one to play.
pub fn is_media(extension: &str) -> bool {
    matches!(
        extension,
        "mp4"
            | "m4v"
            | "mkv"
            | "webm"
            | "mov"
            | "avi"
            | "wmv"
            | "flv"
            | "mpg"
            | "mpeg"
            | "ogv"
            | "3gp"
            | "m2ts"
            | "mp3"
            | "flac"
            | "ogg"
            | "oga"
            | "opus"
            | "wav"
            | "m4a"
            | "aac"
            | "wma"
            | "aiff"
            | "aif"
            | "mka"
    )
}

/// `program`, ffmpeg or ffprobe, reading the file at `path` from `from` on, and
/// nothing from the network.
fn program(program: &str, path: &Path, from: Duration) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null()).stderr(Stdio::null()).args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
    ]);
    // Told to go to its start, ffmpeg goes past a cover.
    if !from.is_zero() {
        command.args(["-ss", &format!("{:.6}", from.as_secs_f64())]);
    }
    // As a file, whatever its name looks like.
    let mut input = OsString::from("file:");
    input.push(path);
    command.arg("-i").arg(input);
    command
}

/// ffmpeg, reading one stream of the file at `path` from `from` on.
fn ffmpeg(path: &Path, from: Duration, stream: u32) -> Command {
    let mut command = program(FFMPEG, path, from);
    command.args(["-map", &format!("0:{stream}")]);
    command
}

/// End an ffmpeg that is no longer read from. Waits until it is gone.
fn stop(ffmpeg: &mut Child) {
    let _ = ffmpeg.kill();
    let _ = ffmpeg.wait();
}
