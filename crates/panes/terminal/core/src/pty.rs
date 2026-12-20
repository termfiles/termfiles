//! The PTY child process.
//!
//! This type deliberately has no knowledge of VT state: it moves bytes between
//! the child and a channel that [`crate::vt::Vt`] is fed from. The reading
//! end runs on its own OS thread so a chatty child can never block the UI, and
//! hands bytes over through `flume`, whose async receiver lets the UI pump await
//! instead of polling. The writing end has a thread too: the kernel holds only
//! so much for a child that is not reading, and then makes the writer wait.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Instant;

use anyhow::{Context as _, Result, ensure};
use flume::{Receiver, Sender};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use termfiles_terminal_protocol::Size;

/// Some of what the child wrote, and when it was read.
pub struct Chunk {
    pub bytes: Vec<u8>,
    pub at: Instant,
}

/// A running shell (or any other program) attached to a pseudo-terminal.
pub struct Pty {
    master: Box<dyn MasterPty + Send>,
    /// `None` once it has been handed off to be reaped, on drop.
    child: Option<Box<dyn Child + Send + Sync>>,
    input: Input,
    /// Cloned into the reader thread, which drops its copy at EOF. The receiver
    /// therefore disconnects exactly when the child's output ends.
    output: Receiver<Chunk>,
}

impl Pty {
    /// Spawn `program` with `args` in `cwd`, sized per `size`, with `env` added
    /// to its environment.
    pub fn spawn(
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
        env: &[(&str, &OsStr)],
        size: Size,
    ) -> Result<Self> {
        let pair = native_pty_system()
            .openpty(pty_size(size))
            .context("open pseudo-terminal")?;

        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "termfiles");
        for (name, value) in env {
            cmd.env(name, value);
        }
        if let Some(cwd) = cwd {
            cmd.cwd(cwd);
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("spawn {program}"))?;
        // Holding the slave open would keep the PTY alive after the child exits.
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().context("clone pty reader")?;
        let mut writer = pair.master.take_writer().context("take pty writer")?;

        let (output_tx, output) = flume::bounded::<Chunk>(READER_QUEUE_DEPTH);
        thread::Builder::new()
            .name("termfiles-pty-reader".into())
            .spawn(move || read_loop(&mut reader, output_tx))
            .context("spawn pty reader thread")?;

        let (input, queued) = Input::new();
        thread::Builder::new()
            .name("termfiles-pty-writer".into())
            .spawn(move || write_loop(&mut writer, queued))
            .context("spawn pty writer thread")?;

        Ok(Self {
            master: pair.master,
            child: Some(child),
            input,
            output,
        })
    }

    /// The stream of bytes the child has written.
    ///
    /// Kept behind `&self` so the UI can hold a receiver for the pump loop while
    /// `Pty` itself stays owned by the terminal that needs to write and resize.
    pub fn output(&self) -> Receiver<Chunk> {
        self.output.clone()
    }

    /// Send bytes to the child (keystrokes, paste, terminal responses),
    /// after those sent before. Returns at once, whether or not the child is
    /// reading; fails if too much already waits for it to (`INPUT_LIMIT`).
    pub fn write(&self, bytes: &[u8]) -> Result<()> {
        self.input.send(bytes)
    }

    /// Update the kernel window size and signal the child's process group.
    pub fn resize(&self, size: Size) -> Result<()> {
        self.master.resize(pty_size(size)).context("resize pty")
    }

    /// Whether the child is still alive.
    pub fn is_running(&mut self) -> bool {
        self.child
            .as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)))
    }

    /// The child's process id, while it has one.
    pub fn process_id(&self) -> Option<u32> {
        self.child.as_ref()?.process_id()
    }

    /// The child's working directory now, as the kernel has it.
    ///
    /// Read from `/proc`, so it follows every `cd` without the child having to
    /// report it, but only on Linux, and only while the child is alive.
    pub fn cwd(&self) -> Option<PathBuf> {
        let pid = self.process_id()?;
        std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
    }

    /// The program in the terminal's foreground now: the executable of the
    /// leader of its foreground process group. For a shell at its prompt,
    /// the shell; for a command it runs, or another shell started from it,
    /// that, since a shell with job control hands the terminal to each
    /// command's group.
    ///
    /// Read from `/proc`, so only on Linux, and `None` when the terminal has
    /// no foreground group or its leader cannot be read.
    #[cfg(unix)]
    pub fn foreground_program(&self) -> Option<PathBuf> {
        let leader = self.master.process_group_leader()?;
        std::fs::read_link(format!("/proc/{leader}/exe")).ok()
    }

    /// Whether the child itself is reading keys from the terminal: for a
    /// shell, whether its line editor is waiting at the prompt.
    ///
    /// Two things tell. A shell with job control puts each command it runs in
    /// a process group of its own and hands that group the terminal, taking it
    /// back when the command ends, so the terminal's foreground group has to
    /// be the child's. And a line editor reads keys one at a time, so the
    /// terminal is out of canonical (line-by-line) mode; a shell still starting
    /// up, or between commands, has it in canonical mode, where the kernel
    /// would echo a key sent then as text.
    #[cfg(unix)]
    pub fn child_at_prompt(&self) -> bool {
        self.is_child_in_foreground() && self.are_keys_read()
    }

    /// Whether a program the child started is reading keys one at a time,
    /// and so draws what it likes: a menu, an editor. Not the child itself,
    /// which as a shell does that for its own prompt, starting a moment
    /// before it draws it.
    #[cfg(unix)]
    pub fn program_reads_keys(&self) -> bool {
        !self.is_child_in_foreground() && self.are_keys_read()
    }

    #[cfg(unix)]
    fn is_child_in_foreground(&self) -> bool {
        self.master
            .process_group_leader()
            .is_some_and(|leader| u32::try_from(leader).ok() == self.process_id())
    }

    /// Whether the terminal is out of canonical mode.
    #[cfg(unix)]
    fn are_keys_read(&self) -> bool {
        self.master.get_termios().is_some_and(|termios| {
            !termios
                .local_flags
                .contains(nix::sys::termios::LocalFlags::ICANON)
        })
    }
}

impl Drop for Pty {
    /// End the child and reap it, without making the caller wait.
    ///
    /// portable-pty's `kill` sends SIGHUP, polls for up to ~200 ms, then sends
    /// SIGKILL — but never waits after that, so a child that ignored SIGHUP
    /// was left a zombie, and the polling held up whoever dropped the pane
    /// (the UI thread). Both happen on a thread of their own instead: it
    /// signals, then `wait`s, which is what reaps the child. A child that has
    /// already exited is reaped at once.
    ///
    /// The master handle is dropped after this returns; closing it is what
    /// makes the reader's blocking `read` return, and it also hangs up the
    /// terminal for whatever else is still running on it.
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let spawned = thread::Builder::new()
            .name("termfiles-pty-reaper".into())
            .spawn(move || {
                let _ = child.kill();
                let _ = child.wait();
            });
        if let Err(err) = spawned {
            // The thread's closure, and the child in it, are dropped with the
            // error; dropping a `std::process::Child` does not end it, so
            // all that is left to say is that it was not reaped.
            log::warn!("could not start a thread to reap the pty's child: {err}");
        }
    }
}

/// How many bytes may wait for a child that is not reading before more are
/// refused, so that a program asking for replies it never reads does not
/// grow memory without end. Looked at before adding, so one paste goes
/// whole, whatever its size, and none goes in part.
const INPUT_LIMIT: usize = 16 * 1024 * 1024;

/// What is to be written to the child, in order, by [`write_loop`].
struct Input {
    queue: Sender<Vec<u8>>,
    /// How many bytes are queued or being written.
    waiting: Arc<AtomicUsize>,
}

/// The other end of an [`Input`].
struct Queued {
    queue: Receiver<Vec<u8>>,
    waiting: Arc<AtomicUsize>,
}

impl Input {
    fn new() -> (Self, Queued) {
        let (sender, receiver) = flume::unbounded();
        let waiting = Arc::new(AtomicUsize::new(0));
        let queued = Queued {
            queue: receiver,
            waiting: waiting.clone(),
        };
        let input = Self {
            queue: sender,
            waiting,
        };
        (input, queued)
    }

    fn send(&self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let waiting = self.waiting.load(Ordering::Relaxed);
        ensure!(
            waiting < INPUT_LIMIT,
            "the program is not reading: {waiting} bytes already wait for it"
        );
        self.waiting.fetch_add(bytes.len(), Ordering::Relaxed);
        self.queue
            .send(bytes.to_vec())
            .context("the program's input is closed")
    }
}

/// How many read chunks may be queued before the reader thread applies
/// backpressure. Bounded on purpose: an unbounded queue would let a program that
/// spams output grow memory faster than the UI can draw it.
const READER_QUEUE_DEPTH: usize = 32;

fn pty_size(size: Size) -> PtySize {
    PtySize {
        rows: size.rows,
        cols: size.cols,
        pixel_width: size.cell_width.saturating_mul(size.cols),
        pixel_height: size.cell_height.saturating_mul(size.rows),
    }
}

fn read_loop(reader: &mut (impl Read + ?Sized), output: Sender<Chunk>) {
    // 64 KiB keeps the syscall count low for commands that dump a lot of text at
    // once while staying small enough that latency stays imperceptible.
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match reader.read(&mut buf) {
            // EOF, or EIO which is the normal "child exited" signal on a PTY.
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let chunk = Chunk {
                    bytes: buf[..n].to_vec(),
                    at: Instant::now(),
                };
                if output.send(chunk).is_err() {
                    // The UI dropped the receiver; nobody left to feed.
                    break;
                }
            }
        }
    }
}

/// Write what is queued until the [`Input`] is dropped, or the child's end
/// closes, as it does when the child exits.
fn write_loop(writer: &mut (impl Write + ?Sized), input: Queued) {
    for bytes in input.queue.iter() {
        if let Err(err) = writer.write_all(&bytes) {
            log::debug!("the pty takes no more input: {err}");
            break;
        }
        input.waiting.fetch_sub(bytes.len(), Ordering::Relaxed);
    }
}

// The programs the tests run, shared with the integration tests.
#[cfg(test)]
#[path = "../tests/programs/mod.rs"]
mod programs;

#[cfg(test)]
mod tests {
    use super::programs;

    use super::{INPUT_LIMIT, Input, read_loop, write_loop};

    #[test]
    fn read_loop_forwards_then_stops_at_eof() {
        let (tx, rx) = flume::bounded(4);
        let data = b"hello world".to_vec();
        read_loop(&mut data.as_slice(), tx);
        assert_eq!(rx.recv().unwrap().bytes, b"hello world");
    }

    #[test]
    fn read_loop_stops_when_receiver_is_gone() {
        let (tx, rx) = flume::bounded(4);
        drop(rx);
        // Must return rather than spin: the sender has nobody to deliver to.
        read_loop(&mut b"x".to_vec().as_slice(), tx);
    }

    /// Input goes in order; past the limit more is refused, whole, until
    /// what waits is written.
    #[test]
    fn input_waits_in_order_up_to_a_limit() {
        let (input, queued) = Input::new();
        input.send(b"first ").unwrap();
        input.send(&vec![b'x'; INPUT_LIMIT]).unwrap();
        assert!(input.send(b"refused").is_err());
        let waiting = input.waiting.clone();
        drop(input);
        let mut written = Vec::new();
        write_loop(&mut written, queued);
        assert!(written.starts_with(b"first x") && written.ends_with(b"x"));
        assert_eq!(written.len(), b"first ".len() + INPUT_LIMIT);
        assert_eq!(waiting.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    /// Dropping a pty ends its child and reaps it — no zombie left behind —
    /// without making the dropper wait, even for a child that ignores
    /// SIGHUP and has to be killed.
    #[cfg(target_os = "linux")]
    #[test]
    fn dropping_a_pty_reaps_its_child_without_waiting() {
        use super::{Pty, Size};
        use std::time::{Duration, Instant};

        for script in [
            "echo ready; exec sleep 30",
            // Ignored signals stay ignored across `exec`, so `sleep` too
            // shrugs off the hang-up and needs the SIGKILL.
            "trap '' HUP; echo ready; exec sleep 30",
        ] {
            let pty = Pty::spawn(
                programs::SH,
                &["-c".into(), script.into()],
                None,
                &[],
                Size::default(),
            )
            .expect("spawn");
            let output = pty.output();
            let mut seen = Vec::new();
            while !String::from_utf8_lossy(&seen).contains("ready") {
                let chunk = output
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap_or_else(|_| panic!("{script:?} never started"));
                seen.extend(chunk.bytes);
            }
            let pid = pty.process_id().expect("a pid");

            let started = Instant::now();
            drop(pty);
            assert!(
                started.elapsed() < Duration::from_millis(100),
                "dropping waited {:?} for {script:?}",
                started.elapsed()
            );

            // Gone from /proc only once reaped: a zombie keeps its entry.
            let proc = format!("/proc/{pid}");
            let deadline = Instant::now() + Duration::from_secs(5);
            while std::path::Path::new(&proc).exists() {
                let state = std::fs::read_to_string(format!("{proc}/stat")).unwrap_or_default();
                assert!(
                    Instant::now() < deadline,
                    "{script:?}'s child was not reaped: {state}"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
    /// A shell with job control hands the terminal to the command it runs,
    /// and the foreground program is that command, not the shell.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_foreground_program_is_the_command_a_shell_runs() {
        use super::{Pty, Size};
        use std::time::{Duration, Instant};

        // Both by path, as the flake builds them, to compare what runs with.
        let found = |program: &str| {
            std::env::var_os("PATH")
                .filter(|_| !program.contains('/'))
                .and_then(|path| {
                    std::env::split_paths(&path)
                        .map(|dir| dir.join(program))
                        .find(|candidate| candidate.is_file())
                })
                .unwrap_or_else(|| program.into())
        };
        let sleep = std::fs::canonicalize(found(programs::SLEEP)).expect("sleep resolves");
        let shell = std::fs::canonicalize(found(programs::SH)).expect("sh resolves");

        // `set -m` gives the script job control, as an interactive shell has.
        let pty = Pty::spawn(
            programs::SH,
            // By its own name: coreutils tells what to be from it.
            &["-c".into(), format!("set -m; {} 30", programs::SLEEP)],
            None,
            &[],
            Size::default(),
        )
        .expect("spawn");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let now = pty.foreground_program();
            if now.as_ref() == Some(&sleep) {
                break;
            }
            assert!(
                now.is_none() || now.as_ref() == Some(&shell),
                "the foreground was {now:?}, neither the shell nor sleep"
            );
            assert!(Instant::now() < deadline, "sleep never took the terminal");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
