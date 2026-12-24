//! Sound played by PulseAudio, or by PipeWire, which speaks as it does.

use std::thread;
use std::time::{Duration, Instant};

use futures::executor::block_on;
use pulseaudio::protocol::stream::{BufferAttr, StreamFlags};
use pulseaudio::protocol::{ChannelMap, PlaybackStreamParams, SampleFormat, SampleSpec};
use pulseaudio::{AsPlaybackSource as _, Client, ClientError, PlaybackStream};

use super::sound::{BYTES_A_SECOND, CHANNELS, Output, RATE, Samples};

/// How much sound is handed over ahead of its being heard, in milliseconds: what
/// is muted is still heard for as long.
const AHEAD: u32 = 100;

/// How long to wait for a sound to be heard once it is played.
const START: Duration = Duration::from_millis(500);

struct Pulse {
    stream: PlaybackStream,
    /// Held for as long as the stream is.
    _client: Client,
}

/// Why nothing is heard.
fn said(err: ClientError) -> String {
    format!("no sound: {err}")
}

/// Connect to the sound server, to play `samples`.
pub fn connect(mut samples: Samples) -> Result<Box<dyn Output>, String> {
    let client = Client::from_env(c"termfiles").map_err(said)?;
    let params = PlaybackStreamParams {
        sample_spec: SampleSpec {
            format: SampleFormat::S16Le,
            channels: CHANNELS,
            sample_rate: RATE,
        },
        channel_map: ChannelMap::stereo(),
        buffer_attr: BufferAttr {
            target_length: BYTES_A_SECOND / 1000 * AHEAD,
            // The server's own.
            max_length: u32::MAX,
            pre_buffering: u32::MAX,
            minimum_request_length: u32::MAX,
            ..Default::default()
        },
        flags: StreamFlags {
            start_corked: true,
            adjust_latency: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let source = (move |buffer: &mut [u8]| samples.take(buffer)).as_playback_source();
    let stream = block_on(client.create_playback_stream(params, source)).map_err(said)?;
    Ok(Box::new(Pulse {
        stream,
        _client: client,
    }))
}

impl Output for Pulse {
    fn play(&mut self) {
        let asked = Instant::now();
        if block_on(self.stream.uncork()).is_err() {
            return;
        }
        while asked.elapsed() < START {
            match block_on(self.stream.timing_info()) {
                Ok(told) if !told.playing => thread::sleep(Duration::from_millis(5)),
                _ => return,
            }
        }
    }

    fn pause(&mut self) {
        let _ = block_on(self.stream.cork());
    }

    fn heard(&mut self) -> Result<Duration, String> {
        // It fails only once the server is gone.
        let told = block_on(self.stream.timing_info()).map_err(said)?;
        let taken = told.read_offset.max(0) as f64 / f64::from(BYTES_A_SECOND);
        let ahead = Duration::from_micros(told.sink_usec);
        Ok(Duration::from_secs_f64(taken).saturating_sub(ahead))
    }
}
