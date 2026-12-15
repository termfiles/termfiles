//! Extracting an archive (see `termfiles_protocol::extract`): by
//! libarchive's `bsdtar` ([`crate::bsdtar`]) into a hidden folder of its
//! own beside it first, whose contents decide what name it wants; once
//! that is settled, a rename puts it there. A failure halfway leaves
//! nothing but the archive.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use termfiles_files_core as files;
use termfiles_protocol::archive_names::archive_stem;
use termfiles_protocol::extract::Unpacked;

use crate::bsdtar::Failed;

/// Extract `archive` into a hidden folder beside it, with `password` if
/// it has one, and see where it wants to go: its one thing at the top as
/// it is, or several in a folder named after the archive. Blocks. A
/// failure leaves nothing.
pub fn unpack(archive: &Path, password: Option<&str>) -> Result<Unpacked, Failed> {
    let dir = archive
        .parent()
        .ok_or_else(|| Failed::Other(format!("{} is in no folder", archive.display())))?;
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    let work = free_name(dir, &format!(".{name}.extracting"));
    std::fs::create_dir(&work)
        .map_err(|err| Failed::Other(format!("{}: {err}", work.display())))?;
    let unpacked = extract_into(archive, &work, password).and_then(|()| {
        let top: Vec<OsString> = std::fs::read_dir(&work)
            .map_err(|err| Failed::Other(format!("{}: {err}", work.display())))?
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        Ok(match <[OsString; 1]>::try_from(top) {
            Ok([one]) => Unpacked {
                archive: archive.to_path_buf(),
                is_dir: work.join(&one).is_dir(),
                wants: dir.join(&one),
                single: Some(one),
                work: work.clone(),
            },
            Err(_) => Unpacked {
                archive: archive.to_path_buf(),
                wants: dir.join(archive_stem(archive)),
                is_dir: true,
                single: None,
                work: work.clone(),
            },
        })
    });
    if unpacked.is_err() {
        let _ = std::fs::remove_dir_all(&work);
    }
    unpacked
}

/// Put what `unpacked` holds at `to`. Blocks. Nothing is written over: a
/// name taken refuses it, and the work folder is kept for another name.
pub fn place(unpacked: &Unpacked, to: &Path) -> Result<PathBuf, String> {
    let from = match &unpacked.single {
        Some(one) => unpacked.work.join(one),
        None => unpacked.work.clone(),
    };
    files::rename_new(&from, to)
        .map_err(|err| format!("{} → {}: {err}", from.display(), to.display()))?;
    if unpacked.single.is_some() {
        let _ = std::fs::remove_dir(&unpacked.work);
    }
    Ok(to.to_path_buf())
}

/// Take away what `unpacked` was extracted into, not put in place. Blocks.
pub fn throw_away(unpacked: &Unpacked) {
    let _ = std::fs::remove_dir_all(&unpacked.work);
}

/// Extract `archive` into the empty folder `into`, with `password` if it
/// has one. bsdtar keeps what it takes out inside `into`: it drops a
/// leading `/` and refuses `..`. Blocks.
fn extract_into(archive: &Path, into: &Path, password: Option<&str>) -> Result<(), Failed> {
    let args: Vec<OsString> = vec![
        "-x".into(),
        "-f".into(),
        archive.into(),
        "-C".into(),
        into.into(),
        // Not the owners the archive records, which only root could set.
        "--no-same-owner".into(),
    ];
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    crate::bsdtar::run(&args, into, password).map_err(|failed| match failed {
        Failed::Other(why) => Failed::Other(format!("cannot extract {name}: {why}")),
        password => password,
    })
}

/// The hidden work folder's `name` in `dir`, or if that is taken (another
/// extraction of the same under way), `name (2)`, and so on.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let taken = |path: &Path| path.symlink_metadata().is_ok();
    let first = dir.join(name);
    if !taken(&first) {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{name} ({n})")))
        .find(|path| !taken(path))
        .unwrap_or(first)
}

#[cfg(test)]
mod tests;
