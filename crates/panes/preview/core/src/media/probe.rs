//! What a sound or a video holds, as ffprobe tells it.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;

use super::program;

/// ffprobe, at the path the flake built in, or else on `PATH`.
const FFPROBE: &str = match option_env!("TERMFILES_FFPROBE") {
    Some(path) => path,
    None => "ffprobe",
};

/// The most pictures shown each second: one with more is shown with fewer.
const MOST_RATE: f64 = 60.0;

/// A sound or a video that can be played.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub path: PathBuf,
    pub picture: Option<Picture>,
    /// The index of the stream of its sound, if there is one.
    pub sound: Option<u32>,
    pub duration: Option<Duration>,
    pub title: Option<String>,
    pub artist: Option<String>,
}

/// What there is to see.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture {
    /// The index of its stream.
    pub stream: u32,
    /// How large it is shown, in pixels: turned as it says it is to be, and
    /// stretched where its pixels are not square.
    pub size: (u32, u32),
    /// How many there are each second, or `None` for a cover, which is one.
    pub rate: Option<f64>,
}

impl Picture {
    /// Whether it is a sound's cover, not a video.
    pub fn is_cover(&self) -> bool {
        self.rate.is_none()
    }
}

/// What the file at `path` holds, or why it cannot be played. Blocks.
pub fn probe(path: &Path) -> Result<Source, String> {
    let output = program(FFPROBE, path, Duration::ZERO)
        .args(["-of", "json", "-show_format", "-show_streams"])
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("cannot run ffprobe: {err}"))?;
    if !output.status.success() {
        return Err(why(&String::from_utf8_lossy(&output.stderr)));
    }
    let told = serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("ffprobe said what is not JSON: {err}"))?;
    source(path, &told).ok_or_else(|| "there is nothing to play in it".to_string())
}

/// Why ffprobe could not read a file, of what it `said`: the last line, which is
/// written after the file it is of.
fn why(said: &str) -> String {
    let last = said.trim().lines().last().unwrap_or_default();
    match last.rsplit_once(": ").map_or(last, |(_, why)| why) {
        "" => "ffprobe could not read it".to_string(),
        why => why.to_string(),
    }
}

/// What ffprobe `told` of the file at `path`, or `None` for one with neither a
/// video nor a sound in it.
fn source(path: &Path, told: &Value) -> Option<Source> {
    let streams = told["streams"].as_array()?;
    let of_kind =
        |kind: &'static str| { streams.iter() }.filter(move |stream| stream["codec_type"] == kind);
    let is_cover = |stream: &Value| stream["disposition"]["attached_pic"] == 1;
    let sound = of_kind("audio").next();
    let picture = of_kind("video")
        .find(|stream| !is_cover(stream))
        .or_else(|| of_kind("video").next())
        .and_then(|stream| picture(stream, is_cover(stream)));
    if sound.is_none() && picture.is_none_or(|picture| picture.is_cover()) {
        return None;
    }
    // An Ogg's are its sound's.
    let tag = |name: &str| {
        [Some(&told["format"]), sound]
            .into_iter()
            .flatten()
            .find_map(|of| {
                let tags = of["tags"].as_object()?;
                let (_, said) = tags
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(name))?;
                Some(said.as_str()?.trim().to_string()).filter(|said| !said.is_empty())
            })
    };
    Some(Source {
        path: path.to_path_buf(),
        picture,
        sound: sound.and_then(index),
        duration: { told["format"]["duration"].as_str() }
            .and_then(|said| said.parse().ok())
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok()),
        title: tag("title"),
        artist: tag("artist"),
    })
}

fn index(stream: &Value) -> Option<u32> {
    stream["index"].as_u64()?.try_into().ok()
}

fn picture(stream: &Value, is_cover: bool) -> Option<Picture> {
    let length = |name: &str| stream[name].as_u64().filter(|length| *length > 0);
    let (width, height) = (length("width")? as f64, length("height")?);
    let square = ratio(&stream["sample_aspect_ratio"], ':').unwrap_or(1.0);
    let width = (width * square).round().clamp(1.0, f64::from(u32::MAX)) as u32;
    let size = (width, height.try_into().ok()?);
    let turned = { stream["side_data_list"].as_array().into_iter().flatten() }
        .find_map(|data| data["rotation"].as_f64())
        .is_some_and(|degrees| (degrees / 90.0).round() as i64 % 2 != 0);
    let rate = || {
        ["avg_frame_rate", "r_frame_rate"]
            .iter()
            .find_map(|name| ratio(&stream[*name], '/'))
            .unwrap_or(25.0)
            .clamp(1.0, MOST_RATE)
    };
    Some(Picture {
        stream: index(stream)?,
        size: if turned { (size.1, size.0) } else { size },
        rate: (!is_cover).then(rate),
    })
}

/// A ratio written `30000/1001`, if it is one: `0/0` is said for none.
fn ratio(said: &Value, by: char) -> Option<f64> {
    let (of, to) = said.as_str()?.split_once(by)?;
    let ratio = of.parse::<f64>().ok()? / to.parse::<f64>().ok()?;
    (ratio.is_finite() && ratio > 0.0).then_some(ratio)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn told(streams: Value) -> Value {
        json!({ "streams": streams, "format": { "duration": "12.5", "tags": { "TITLE": "A Song " } } })
    }

    #[test]
    fn a_video_turned_on_its_side_is_as_large_as_it_is_shown() {
        let told = told(json!([
            { "index": 0, "codec_type": "audio" },
            {
                "index": 1, "codec_type": "video", "width": 720, "height": 480,
                "sample_aspect_ratio": "4:3", "avg_frame_rate": "30000/1001",
                "side_data_list": [{ "rotation": -90 }],
            },
        ]));
        let source = source(Path::new("/v.mp4"), &told).unwrap();
        let picture = source.picture.unwrap();
        assert_eq!((picture.stream, picture.size), (1, (480, 960)));
        assert!((picture.rate.unwrap() - 29.97).abs() < 0.01);
        assert_eq!(source.sound, Some(0));
        assert_eq!(source.duration, Some(Duration::from_millis(12500)));
        assert_eq!(source.title.as_deref(), Some("A Song"));
    }

    #[test]
    fn a_cover_is_no_video() {
        let cover = json!({
            "index": 1, "codec_type": "video", "width": 500, "height": 500,
            "avg_frame_rate": "0/0", "disposition": { "attached_pic": 1 },
        });
        let song = told(json!([{ "index": 0, "codec_type": "audio" }, cover]));
        let picture = source(Path::new("/a.mp3"), &song).unwrap().picture.unwrap();
        assert_eq!((picture.size, picture.rate), ((500, 500), None));
        let alone = told(json!([cover]));
        assert_eq!(source(Path::new("/a.mp3"), &alone), None, "nothing to play");
    }

    #[test]
    fn why_a_file_is_not_read_is_said_without_its_name() {
        let said = "[mov,mp4 @ 0x55] moov atom not found\nfile:/a: b.mp4: Invalid data\n";
        assert_eq!(why(said), "Invalid data");
        assert_eq!(why(""), "ffprobe could not read it");
    }

    #[test]
    fn a_rate_that_makes_no_sense_is_not_taken() {
        assert_eq!(ratio(&json!("0/0"), '/'), None);
        assert_eq!(ratio(&json!("90000/0"), '/'), None);
        assert_eq!(ratio(&json!("25/1"), '/'), Some(25.0));
    }
}
