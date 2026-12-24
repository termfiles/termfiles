//! What is logged to standard error, chosen by `RUST_LOG` (errors alone unless
//! it is set).

use log::{Log, Metadata, Record};

/// Log from here on.
pub fn start() {
    let logger = env_logger::Logger::from_default_env();
    log::set_max_level(logger.filter());
    log::set_boxed_logger(Box::new(Logger(logger))).expect("nothing else logs yet");
}

struct Logger(env_logger::Logger);

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        self.0.enabled(metadata)
    }

    fn log(&self, record: &Record) {
        if !is_sound_closed(record) {
            self.0.log(record);
        }
    }

    fn flush(&self) {
        self.0.flush();
    }
}

/// Whether this only says that a sound was closed. `pulseaudio` has no other way
/// to end a connection than this error, the same as when the server goes away;
/// the preview says so itself then.
fn is_sound_closed(record: &Record) -> bool {
    record.target() == "pulseaudio::client::reactor"
        && record.args().to_string() == "Reactor error: Client disconnected"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_end_of_a_sound_is_left_out() {
        let left_out = |target: &str, said: &str| {
            is_sound_closed(
                &Record::builder()
                    .target(target)
                    .args(format_args!("{said}"))
                    .build(),
            )
        };
        let reactor = "pulseaudio::client::reactor";
        let closed = "Reactor error: Client disconnected";
        assert!(left_out(reactor, closed));
        assert!(!left_out(reactor, "Reactor error: I/O error"));
        assert!(!left_out("termfiles", closed));
    }
}
