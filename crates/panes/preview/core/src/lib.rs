//! A preview's core: which path it shows, and reading what that path holds
//! off the UI thread (see AGENTS.md, "How the crates are split").
//!
//! What a command changes is decided by [`Preview::ask`], which reads
//! nothing; the read itself is [`read::load`], a job run off the UI thread
//! (see `termfiles-jobs-core`), whose result is handed to [`Preview::finish`].

pub mod read;
#[cfg(test)]
mod scratch;

use std::path::{Path, PathBuf};

use termfiles_jobs_core::Jobs;
use termfiles_preview_protocol::{Command, Content, Shown, State};

/// What a read found, for the read numbered `number`.
pub struct Read {
    number: u64,
    content: Content,
}

pub struct Preview {
    /// Whether a file holds an archive, which the application tells.
    is_archive: fn(&Path) -> bool,
    state: State,
    /// The number of the read last started: a read that finishes for an
    /// earlier one is of a path no longer shown, and is dropped.
    reading: u64,
    jobs: Jobs<Read>,
}

impl Preview {
    /// An empty preview, telling archives by `is_archive` and reading on
    /// `jobs`.
    pub fn new(is_archive: fn(&Path) -> bool, jobs: Jobs<Read>) -> Self {
        Self {
            is_archive,
            state: State::default(),
            reading: 0,
            jobs,
        }
    }

    /// What is shown.
    pub fn state(&self) -> &State {
        &self.state
    }

    /// Do `command`, returning what is shown after it.
    pub fn handle(&mut self, command: Command) -> State {
        match command {
            Command::Show(path) => {
                if let Some(number) = self.ask(path.clone()) {
                    let is_archive = self.is_archive;
                    self.jobs.start(move || Read {
                        number,
                        content: read::load(&path, is_archive),
                    });
                }
            }
        }
        self.state.clone()
    }

    /// Show `path`, unread: the number of the read to start, or `None`
    /// when it is the path shown already, which is not read again.
    fn ask(&mut self, path: PathBuf) -> Option<u64> {
        if self.state.path() == Some(path.as_path()) {
            return None;
        }
        self.reading += 1;
        self.state.shown = Some(Shown {
            path,
            content: None,
        });
        Some(self.reading)
    }

    /// Show what a read found: what is shown after it, or `None` for a read
    /// of a path no longer shown, which changes nothing.
    pub fn finish(&mut self, read: Read) -> Option<State> {
        if read.number != self.reading {
            return None;
        }
        let shown = self.state.shown.as_mut()?;
        shown.content = Some(read.content);
        Some(self.state.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use termfiles_jobs_core::jobs;

    fn never(_: &Path) -> bool {
        false
    }

    #[test]
    fn the_path_shown_already_is_not_read_again() {
        let mut preview = Preview::new(never, jobs().0);
        assert_eq!(preview.ask("/a".into()), Some(1));
        assert_eq!(preview.ask("/a".into()), None);
        assert_eq!(preview.ask("/b".into()), Some(2));
        assert_eq!(preview.state().path(), Some(Path::new("/b")));
        assert_eq!(preview.state().content(), None, "being read");
    }

    #[test]
    fn a_read_of_a_path_left_is_dropped() {
        let mut preview = Preview::new(never, jobs().0);
        let first = preview.ask("/a".into()).unwrap();
        let second = preview.ask("/b".into()).unwrap();
        let found = |number| Read {
            number,
            content: Content::Image,
        };
        assert_eq!(preview.finish(found(first)), None);
        assert_eq!(preview.state().content(), None);
        let state = preview.finish(found(second)).expect("the read of /b");
        assert_eq!(state.content(), Some(&Content::Image));
    }
}
