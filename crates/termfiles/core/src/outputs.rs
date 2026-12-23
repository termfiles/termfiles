//! Files that a command's output is saved to while it is printed. Each is
//! held open, so that it goes on being written also when it is renamed or put
//! in the trash.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use termfiles_protocol::work::OutputLines;

/// The files being written, each by its number.
#[derive(Default)]
pub struct Outputs {
    open: HashMap<u64, Arc<Mutex<OutputFile>>>,
    opened: u64,
}

struct OutputFile {
    file: File,
    /// How much of it is as it will stay.
    settled: u64,
}

impl Outputs {
    /// Go on with the file at `path`, of which the first `settled` bytes stay.
    pub fn open(&mut self, path: &Path, settled: u64) -> Result<u64, String> {
        let file = OpenOptions::new()
            .write(true)
            .open(path)
            .map_err(|err| cannot_write(&err))?;
        self.opened += 1;
        let file = Arc::new(Mutex::new(OutputFile { file, settled }));
        self.open.insert(self.opened, file);
        Ok(self.opened)
    }

    pub fn close(&mut self, id: u64) {
        self.open.remove(&id);
    }

    /// What writes to this file, to be called with nothing else waiting for it.
    pub fn writer(&self, id: u64) -> impl FnOnce(&OutputLines) -> Result<(), String> + use<> {
        let file = self.open.get(&id).cloned();
        move |lines| {
            let file = file.ok_or("the file is closed")?;
            let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
            file.write(lines).map_err(|err| cannot_write(&err))
        }
    }
}

fn cannot_write(err: &io::Error) -> String {
    format!("cannot write to it: {err}")
}

impl OutputFile {
    /// Write `lines` after what stays, in place of what was there.
    fn write(&mut self, lines: &OutputLines) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(self.settled))?;
        self.file.write_all(lines.settled.as_bytes())?;
        self.settled += lines.settled.len() as u64;
        self.file.write_all(lines.rest.as_bytes())?;
        self.file.set_len(self.settled + lines.rest.len() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::TempDir;
    use std::fs;

    fn lines(settled: &str, rest: &str) -> OutputLines {
        OutputLines {
            settled: settled.into(),
            rest: rest.into(),
        }
    }

    #[test]
    fn what_may_change_is_written_over() {
        let dir = TempDir::new("outputs");
        let path = dir.join("log");
        fs::write(&path, "one\n50% done\n").unwrap();
        let mut outputs = Outputs::default();
        let id = outputs.open(&path, 4).unwrap();
        let read = || fs::read_to_string(&path).unwrap();

        outputs.writer(id)(&lines("", "100%\n")).unwrap();
        assert_eq!(read(), "one\n100%\n");
        outputs.writer(id)(&lines("100%\ntwo\n", "")).unwrap();
        assert_eq!(read(), "one\n100%\ntwo\n");

        // Renamed, it is still the same file.
        fs::rename(&path, dir.join("moved")).unwrap();
        outputs.writer(id)(&lines("three\n", "")).unwrap();
        assert!(!path.exists());
        let moved = fs::read_to_string(dir.join("moved")).unwrap();
        assert_eq!(moved, "one\n100%\ntwo\nthree\n");

        outputs.close(id);
        assert!(outputs.writer(id)(&lines("", "")).is_err());
        assert!(outputs.open(&path, 0).is_err(), "none is made");
    }
}
