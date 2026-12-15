//! Making an archive of files (see `termfiles_protocol::compress`): by
//! libarchive's `bsdtar` ([`crate::bsdtar`]), and then, if asked, cut into
//! parts. What a failure left goes.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use termfiles_protocol::compress::{FORMATS, Making, part_path};

use crate::bsdtar::Failed;

/// What goes in an archive of `paths`: the directory the names are in,
/// and the names. With `smart`, a single folder goes in as its contents;
/// else everything picked goes in as it is. `None` for nothing to put in.
pub fn contents(paths: &[PathBuf], smart: bool) -> Option<(PathBuf, Vec<PathBuf>)> {
    let parent = paths.first()?.parent()?.to_path_buf();
    if smart
        && let [folder] = paths
        && folder.is_dir()
    {
        let mut names: Vec<PathBuf> = std::fs::read_dir(folder)
            .ok()?
            .flatten()
            .map(|entry| PathBuf::from(entry.file_name()))
            .collect();
        names.sort();
        return Some((folder.clone(), names));
    }
    let names = paths
        .iter()
        .map(|path| path.strip_prefix(&parent).unwrap_or(path).to_path_buf())
        .collect();
    Some((parent, names))
}

/// Make the archive `to` as `making` says, and cut it into parts if it
/// says: the file to put the cursor on (the first part, split), and every
/// file made. Blocks.
pub fn compress(making: &Making, to: &Path) -> Result<(PathBuf, Vec<PathBuf>), String> {
    make_archive(making, to)?;
    let Some(size) = making.part_size else {
        return Ok((to.to_path_buf(), vec![to.to_path_buf()]));
    };
    let parts = split(to, size).inspect_err(|_| {
        let _ = std::fs::remove_file(to);
    })?;
    Ok((parts[0].clone(), parts))
}

/// Make the archive `to` as `making` says. Blocks. What it left of a
/// failed one goes.
fn make_archive(making: &Making, to: &Path) -> Result<(), String> {
    // Claimed first: bsdtar would write over what is there.
    std::fs::File::create_new(to).map_err(|err| format!("cannot make {}: {err}", to.display()))?;
    // The format the name ends as; the longest ending, should two fit.
    let format = FORMATS
        .iter()
        .filter(|format| making.file.ends_with(format.ending))
        .max_by_key(|format| format.ending.len());
    let mut options = Vec::new();
    // A plain tar is not compressed, and takes no level.
    if let Some(format) = format.filter(|format| format.compresses)
        && let Some(level) = making.level.bsdtar_level(format.ending)
    {
        options.push(format!("compression-level={level}"));
    }
    let password = making
        .password
        .as_deref()
        .filter(|password| !password.is_empty());
    if password.is_some() {
        options.push("zip:encryption=aes256".to_string());
    }
    let mut args: Vec<std::ffi::OsString> = vec!["-a".into(), "-c".into(), "-f".into(), to.into()];
    if !options.is_empty() {
        args.push("--options".into());
        args.push(options.join(",").into());
    }
    args.push("-C".into());
    args.push(making.base.clone().into());
    // A name that starts with `-` is a name.
    args.push("--".into());
    args.extend(
        making
            .names
            .iter()
            .map(|name| name.clone().into_os_string()),
    );
    // The password is typed at bsdtar's prompt (see `crate::bsdtar`).
    let failed = match crate::bsdtar::run(&args, &making.base, password) {
        Ok(()) => return Ok(()),
        Err(Failed::Missing) => {
            let _ = std::fs::remove_file(to);
            return Err("bsdtar is not installed, so nothing can be compressed".into());
        }
        Err(Failed::Other(why)) => why,
        Err(Failed::NeedsPassword | Failed::WrongPassword) => {
            "bsdtar asked a password it was not to need".into()
        }
    };
    let _ = std::fs::remove_file(to);
    Err(format!("cannot make {}: {failed}", to.display()))
}

/// Cut the file `whole` into parts of `size` bytes beside it, the last one
/// what is left, and remove it; the parts. Blocks. A failure
/// takes away the parts made and leaves the whole.
fn split(whole: &Path, size: u64) -> Result<Vec<PathBuf>, String> {
    let fail = |made: usize, err: std::io::Error| {
        for n in 1..=made {
            let _ = std::fs::remove_file(part_path(whole, n));
        }
        format!("cannot split {}: {err}", whole.display())
    };
    let mut from = std::fs::File::open(whole).map_err(|err| fail(0, err))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut n = 0;
    loop {
        // The next part, unless the file has ended.
        let mut part: Option<std::fs::File> = None;
        let mut written = 0u64;
        while written < size {
            let want = buf.len().min((size - written) as usize);
            let read = from.read(&mut buf[..want]).map_err(|err| fail(n, err))?;
            if read == 0 {
                break;
            }
            if part.is_none() {
                let at = part_path(whole, n + 1);
                part = Some(std::fs::File::create_new(at).map_err(|err| fail(n, err))?);
                n += 1;
            }
            if let Some(part) = &mut part {
                part.write_all(&buf[..read]).map_err(|err| fail(n, err))?;
            }
            written += read as u64;
        }
        if written < size {
            break;
        }
    }
    if n == 0 {
        // Nothing in it: one empty part, so there is something to open.
        std::fs::File::create_new(part_path(whole, 1)).map_err(|err| fail(0, err))?;
        n = 1;
    }
    std::fs::remove_file(whole).map_err(|err| fail(n, err))?;
    Ok((1..=n).map(|n| part_path(whole, n)).collect())
}

#[cfg(test)]
mod tests;
