//! Playing files that ffmpeg makes here, with nothing heard: what would play the
//! sound is stood in for.

use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use termfiles_preview_protocol::{Bitmap, Media};

use super::run::OFF;
use super::sound::{Output, Samples};
use super::*;
use crate::scratch::TempDir;

/// Make a file with ffmpeg, of what these arguments say.
fn make(path: &Path, args: &[&str]) {
    let made = Command::new(FFMPEG)
        .args(["-v", "error"])
        .args(args)
        .arg(path)
        .status()
        .expect("ffmpeg runs");
    assert!(made.success());
}

/// Half a second of red, then half a second of blue, ten pictures a second.
const RED_THEN_BLUE: &str = "color=red:s=64x32:r=10:d=0.5[a];\
    color=blue:s=64x32:r=10:d=0.5[b];[a][b]concat,format=yuv420p";
/// A tone as long.
const TONE: &str = "sine=440:d=1";

fn a_video(dir: &TempDir) -> Source {
    let path = dir.join("silent.mkv");
    make(
        &path,
        &[
            "-filter_complex",
            RED_THEN_BLUE,
            "-c:v",
            "mpeg4",
            "-q:v",
            "2",
        ],
    );
    probe(&path).unwrap()
}

fn a_video_with_sound(dir: &TempDir) -> Source {
    let path = dir.join("heard.mkv");
    make(
        &path,
        &[
            "-filter_complex",
            RED_THEN_BLUE,
            "-f",
            "lavfi",
            "-i",
            TONE,
            "-c:v",
            "mpeg4",
            "-q:v",
            "2",
        ],
    );
    probe(&path).unwrap()
}

/// Do the next job, if there is one.
fn step(playback: &mut Playback, shown: &mut Media) -> bool {
    match playback.next_step() {
        Some(step) => {
            playback.finish(step(), shown);
            true
        }
        None => false,
    }
}

/// Play on until it stops, returning each picture shown, with when.
fn play_out(playback: &mut Playback, shown: &mut Media) -> Vec<(Duration, Bitmap)> {
    let started = Instant::now();
    let mut pictures = Vec::new();
    loop {
        shown.picture = None;
        if !step(playback, shown) {
            return pictures;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "it never ends");
        if let Some(picture) = shown.picture.clone() {
            pictures.push((shown.position, picture));
        }
    }
}

/// Which color its middle is.
fn color(picture: &Bitmap) -> &'static str {
    let at = ((picture.height / 2 * picture.width + picture.width / 2) * 4) as usize;
    match picture.bgra[at..at + 3] {
        [0..60, 0..60, 200..=255] => "red",
        [200..=255, 0..60, 0..60] => "blue",
        ref other => panic!("{other:?}"),
    }
}

/// No sound can be played.
fn no_output(_: Samples) -> Result<Box<dyn Output>, String> {
    Err("no sound: none here".to_string())
}

/// Hears what it is handed at once, and says that it does `BEHIND` late.
struct Late {
    samples: Samples,
    since: Option<Instant>,
}

/// How many bytes one was handed, and whether any was not silent.
type Heard = Arc<Mutex<(usize, bool)>>;

const BEHIND: Duration = Duration::from_millis(200);

fn late(samples: Samples) -> Result<Box<dyn Output>, String> {
    Ok(Box::new(Late {
        samples,
        since: None,
    }))
}

impl Output for Late {
    fn play(&mut self) {
        self.since = Some(Instant::now());
        // Some of it, not all, or it would be known when it is over.
        self.samples.take(&mut [0; 4096]);
    }

    fn pause(&mut self) {
        self.since = None;
    }

    fn heard(&mut self) -> Result<Duration, String> {
        let played = self.since.expect("asked while it plays").elapsed();
        Ok(played.saturating_sub(BEHIND))
    }
}

/// Plays until it is asked how much was heard, its server having gone.
struct Lost(Samples);

fn lost(samples: Samples) -> Result<Box<dyn Output>, String> {
    Ok(Box::new(Lost(samples)))
}

impl Output for Lost {
    fn play(&mut self) {
        self.0.take(&mut [0; 4096]);
    }

    fn pause(&mut self) {}

    fn heard(&mut self) -> Result<Duration, String> {
        Err("no sound: the server is gone".to_string())
    }
}

/// Takes all there is as soon as it is played.
struct Quick(Samples);

fn quick(samples: Samples) -> Result<Box<dyn Output>, String> {
    Ok(Box::new(Quick(samples)))
}

impl Output for Quick {
    fn play(&mut self) {
        while self.0.take(&mut [0; 4096]) > 0 {}
    }

    fn pause(&mut self) {}

    fn heard(&mut self) -> Result<Duration, String> {
        unreachable!("all of it was taken")
    }
}

#[test]
fn a_video_is_paused_at_its_start_until_it_is_played() {
    let dir = TempDir::new("media-paused");
    let (mut playback, mut shown) = Playback::with_output(a_video(&dir), false, no_output);
    assert_eq!((shown.size, shown.muted), (Some((64, 32)), None));
    assert_eq!(shown.duration, Some(Duration::from_secs(1)));
    assert!(!step(&mut playback, &mut shown), "nothing asked for yet");

    playback.fit((32, 1000));
    assert!(step(&mut playback, &mut shown));
    let picture = shown.picture.clone().expect("its first picture");
    assert_eq!((picture.width, picture.height), (32, 16));
    assert_eq!(color(&picture), "red");
    playback.fit((32, 1000));
    assert!(!step(&mut playback, &mut shown), "drawn already");

    playback.seek(Duration::from_millis(750), &mut shown);
    assert!(step(&mut playback, &mut shown));
    assert_eq!(color(shown.picture.as_ref().unwrap()), "blue");
    assert_eq!(shown.position, Duration::from_millis(750));
    assert!(!step(&mut playback, &mut shown), "still paused");
}

#[test]
fn a_video_plays_to_its_end_and_from_its_start_again() {
    let dir = TempDir::new("media-played");
    let (mut playback, mut shown) = Playback::with_output(a_video(&dir), false, no_output);
    playback.fit((64, 32));
    playback.toggle_play(&mut shown);
    for _ in 0..2 {
        let started = Instant::now();
        let pictures = play_out(&mut playback, &mut shown);
        assert!(
            started.elapsed() >= Duration::from_secs(1),
            "as long as it is"
        );
        assert!(pictures.len() > 5, "{} of ten", pictures.len());
        assert_eq!(color(&pictures[0].1), "red");
        assert_eq!(color(&pictures.last().unwrap().1), "blue");
        assert!(pictures.is_sorted_by_key(|(at, _)| *at));
        assert!(!shown.playing);
        assert_eq!(shown.position, Duration::from_secs(1));
        playback.toggle_play(&mut shown);
    }
}

/// What is asked for while a job waits for the next picture is done at once.
#[test]
fn it_pauses_where_it_is_and_plays_on_from_there() {
    let dir = TempDir::new("media-pause");
    let (mut playback, mut shown) = Playback::with_output(a_video(&dir), false, no_output);
    playback.fit((64, 32));
    playback.toggle_play(&mut shown);
    while shown.position < Duration::from_millis(300) {
        step(&mut playback, &mut shown);
    }
    playback.toggle_play(&mut shown);
    assert!(step(&mut playback, &mut shown));
    let paused = shown.position;
    assert!(
        !step(&mut playback, &mut shown),
        "nothing while it is paused"
    );
    std::thread::sleep(Duration::from_millis(300));
    playback.toggle_play(&mut shown);
    step(&mut playback, &mut shown);
    assert!(shown.position - paused < Duration::from_millis(200));
    assert!(shown.position >= paused);
}

#[test]
fn pictures_wait_for_the_sound_heard_with_them() {
    let dir = TempDir::new("media-late");
    let (mut playback, mut shown) = Playback::with_output(a_video_with_sound(&dir), false, late);
    assert_eq!(shown.muted, Some(false));
    playback.fit((64, 32));
    playback.toggle_play(&mut shown);
    let started = Instant::now();
    while shown.position < Duration::from_millis(400) {
        step(&mut playback, &mut shown);
    }
    let behind = started.elapsed() - shown.position;
    assert!(behind >= BEHIND - OFF, "only {behind:?}");
}

#[test]
fn a_sound_alone_says_how_far_it_is() {
    let dir = TempDir::new("media-sound");
    let path = dir.join("tone.mp3");
    make(
        &path,
        &["-f", "lavfi", "-i", TONE, "-metadata", "title=Tone"],
    );
    let (mut playback, mut shown) = Playback::with_output(probe(&path).unwrap(), false, quick);
    assert_eq!((shown.size, shown.pictured), (None, false));
    assert_eq!(shown.title.as_deref(), Some("Tone"));
    playback.toggle_play(&mut shown);
    let started = Instant::now();
    let mut said = 0;
    while step(&mut playback, &mut shown) {
        said += 1;
    }
    assert!(started.elapsed() >= Duration::from_secs(1));
    assert!(said >= 5, "{said}");
    assert!(!shown.playing);
}

/// Its cover is drawn wherever it is, and once.
#[test]
fn a_sound_shows_its_cover() {
    let dir = TempDir::new("media-cover");
    let path = dir.join("song.mp3");
    let cover = "color=blue:s=64x64:d=1";
    make(
        &path,
        &[
            "-f",
            "lavfi",
            "-i",
            TONE,
            "-f",
            "lavfi",
            "-i",
            cover,
            "-map",
            "0",
            "-map",
            "1",
            "-frames:v",
            "1",
            "-c:v",
            "mjpeg",
            "-disposition:v",
            "attached_pic",
        ],
    );
    let (mut playback, mut shown) = Playback::with_output(probe(&path).unwrap(), false, quick);
    assert_eq!((shown.size, shown.pictured), (None, true));
    playback.seek(Duration::from_millis(500), &mut shown);
    playback.fit((32, 32));
    step(&mut playback, &mut shown);
    let picture = shown.picture.take().expect("its cover");
    assert_eq!((picture.width, color(&picture)), (32, "blue"));
    playback.toggle_play(&mut shown);
    assert!(
        play_out(&mut playback, &mut shown).is_empty(),
        "drawn already"
    );
}

/// A video is still shown where no sound can be played; a sound has nothing else.
#[test]
fn without_a_sound_server_only_a_video_plays() {
    let dir = TempDir::new("media-no-server");
    let (mut playback, mut shown) =
        Playback::with_output(a_video_with_sound(&dir), false, no_output);
    playback.fit((64, 32));
    playback.toggle_play(&mut shown);
    assert!(play_out(&mut playback, &mut shown).len() > 5);
    assert_eq!(shown.note.as_deref(), Some("no sound: none here"));

    let path = dir.join("tone.wav");
    make(&path, &["-f", "lavfi", "-i", TONE]);
    let (mut playback, mut shown) = Playback::with_output(probe(&path).unwrap(), false, no_output);
    playback.toggle_play(&mut shown);
    assert!(step(&mut playback, &mut shown));
    assert!(!shown.playing);
    assert_eq!(shown.position, Duration::ZERO);
    assert_eq!(shown.note.as_deref(), Some("no sound: none here"));
    assert!(!step(&mut playback, &mut shown));
}

/// A server that goes away while it plays leaves a video to go on in silence, and
/// stops a sound where it is, to be played on from there.
#[test]
fn a_sound_server_that_goes_away_does_not_leave_it_playing() {
    let dir = TempDir::new("media-lost");
    let said = Some("no sound: the server is gone");
    let (mut playback, mut shown) = Playback::with_output(a_video_with_sound(&dir), false, lost);
    playback.fit((64, 32));
    playback.toggle_play(&mut shown);
    assert!(play_out(&mut playback, &mut shown).len() > 5);
    assert_eq!(Some(shown.position), shown.duration, "to its end");
    assert_eq!(shown.note.as_deref(), said);

    let path = dir.join("tone.wav");
    make(&path, &["-f", "lavfi", "-i", TONE]);
    let (mut playback, mut shown) = Playback::with_output(probe(&path).unwrap(), false, lost);
    playback.toggle_play(&mut shown);
    play_out(&mut playback, &mut shown);
    assert!(!shown.playing);
    assert_eq!(shown.note.as_deref(), said);
    let stopped = shown.position;
    assert!(
        stopped > Duration::ZERO && stopped < Duration::from_secs(1),
        "{stopped:?}"
    );
    playback.toggle_play(&mut shown);
    assert_eq!(shown.note, None);
    play_out(&mut playback, &mut shown);
    assert!(shown.position > stopped, "on from there");
}

/// Closing waits for ffmpeg and the sound server, so a job does it, even where
/// another job is at it still.
#[test]
fn what_plays_is_closed_by_a_job() {
    static OPEN: AtomicBool = AtomicBool::new(false);
    struct Watched(Samples);
    impl Drop for Watched {
        fn drop(&mut self) {
            OPEN.store(false, Ordering::Relaxed);
        }
    }
    impl Output for Watched {
        fn play(&mut self) {
            self.0.take(&mut [0; 4096]);
        }
        fn pause(&mut self) {}
        fn heard(&mut self) -> Result<Duration, String> {
            Ok(Duration::ZERO)
        }
    }
    let connect = |samples| {
        OPEN.store(true, Ordering::Relaxed);
        Ok(Box::new(Watched(samples)) as Box<dyn Output>)
    };
    let dir = TempDir::new("media-closed");
    let path = dir.join("tone.wav");
    make(&path, &["-f", "lavfi", "-i", TONE]);
    let source = probe(&path).unwrap();

    let (mut playback, mut shown) = Playback::with_output(source.clone(), false, connect);
    playback.toggle_play(&mut shown);
    step(&mut playback, &mut shown);
    playback.toggle_play(&mut shown);
    step(&mut playback, &mut shown);
    let close = playback.close();
    assert!(OPEN.load(Ordering::Relaxed), "not until the job is run");
    close();
    assert!(!OPEN.load(Ordering::Relaxed));

    let (mut playback, mut shown) = Playback::with_output(source, false, connect);
    playback.toggle_play(&mut shown);
    let late = playback.next_step().unwrap();
    playback.close()();
    late();
    assert!(
        !OPEN.load(Ordering::Relaxed),
        "a job after it opens nothing"
    );
}

/// So does a preview that goes on to another file, and one that is dropped.
#[test]
fn a_preview_closes_what_it_no_longer_shows_on_a_job() {
    use termfiles_jobs_core::{Job, jobs};
    use termfiles_preview_protocol::Command;

    use crate::Preview;

    let dir = TempDir::new("media-preview");
    let path = a_video(&dir).path;
    let (queue, out) = jobs();
    let mut preview = Preview::new(|_| false, queue);
    let read = |preview: &mut Preview| {
        for done in out.try_iter().map(Job::run).collect::<Vec<_>>() {
            preview.finish(done);
        }
    };
    preview.handle(Command::Show(path.clone()));
    read(&mut preview);
    preview.handle(Command::Show(dir.join("other")));
    assert_eq!(out.len(), 2, "one closes the video, one reads the other");
    read(&mut preview);
    preview.handle(Command::Show(path));
    read(&mut preview);
    drop(preview);
    assert_eq!(out.len(), 1);
}

#[test]
fn what_is_muted_is_silent_and_goes_by_all_the_same() {
    let dir = TempDir::new("media-muted");
    let path = dir.join("tone.wav");
    make(&path, &["-f", "lavfi", "-i", TONE]);
    let source = probe(&path).unwrap();
    struct Told(Samples, Heard);
    static TOLD: Mutex<Option<Heard>> = Mutex::new(None);
    impl Output for Told {
        fn play(&mut self) {
            let mut buffer = [1; 1001];
            loop {
                let count = self.0.take(&mut buffer);
                assert_eq!(count % 4, 0, "never a part of a sample");
                if count == 0 {
                    return;
                }
                let mut told = self.1.lock().unwrap();
                told.0 += count;
                told.1 |= buffer[..count].iter().any(|byte| *byte != 0);
            }
        }
        fn pause(&mut self) {}
        fn heard(&mut self) -> Result<Duration, String> {
            unreachable!("all of it was taken")
        }
    }
    for muted in [true, false] {
        let told = Arc::new(Mutex::new((0, false)));
        *TOLD.lock().unwrap() = Some(told.clone());
        let connect = |samples| {
            let told = TOLD.lock().unwrap().clone().unwrap();
            Ok(Box::new(Told(samples, told)) as Box<dyn Output>)
        };
        let (mut playback, mut shown) = Playback::with_output(source.clone(), muted, connect);
        playback.toggle_play(&mut shown);
        step(&mut playback, &mut shown);
        assert_eq!(*told.lock().unwrap(), (48000 * 4, !muted));
    }
}

/// Its name is not read as an option, a link or a pattern, and what is no video is
/// said not to be.
#[test]
fn a_file_is_read_whatever_its_name_and_told_if_it_is_none() {
    let dir = TempDir::new("media-names");
    let made = a_video(&dir).path;
    for name in ["-i.mkv", "http:x.mkv", "a%03d b'.mkv"] {
        fs::copy(&made, dir.join(name)).unwrap();
        assert!(probe(&dir.join(name)).is_ok(), "{name}");
    }
    fs::write(dir.join("not.mkv"), "just text").unwrap();
    assert!(probe(&dir.join("not.mkv")).is_err());
    let far = "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\nhttp://127.0.0.1:9/a.ts\n";
    fs::write(dir.join("far.mkv"), far).unwrap();
    assert!(probe(&dir.join("far.mkv")).is_err(), "not fetched");
}
