//! Making an archive of files: Compress… (`files::Compress`) on the
//! selection, or the row under the cursor, opens a modal ([`dialog`]) with
//! the archive's name, its format, how hard to compress, a password (zip
//! only), splitting it into parts, and "smart" contents. libarchive's
//! `bsdtar` then makes it beside the files, off the UI thread, saying so
//! while it does. A name taken is dealt with as `[name-taken]` says, as it
//! is for a copy (see [`super::name_taken`]).

mod dialog;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gpui::{AppContext as _, Context, Entity, EntityId, Window};

pub(super) use dialog::CompressDialog;
use dialog::DialogEvent;

use super::name_taken::{Outcome, Settled, Wanted, make_room};
use super::workspace::Workspace;

/// bsdtar, at the path the flake built in, or else on `PATH`.
pub(super) const BSDTAR: &str = match option_env!("TERMFILES_BSDTAR") {
    Some(path) => path,
    None => "bsdtar",
};

/// The bsdtar termfiles runs, for a test to read an archive back with.
#[cfg(test)]
pub(super) fn bsdtar() -> &'static str {
    BSDTAR
}

/// A format an archive can be made in.
pub(super) struct Format {
    /// What the archive's name ends in, which is also how bsdtar is told
    /// the format (`-a`).
    pub(super) ending: &'static str,
    /// What its button says.
    label: &'static str,
    /// What it is good for, under the buttons while it is picked.
    about: &'static str,
    /// Whether it can be encrypted: libarchive encrypts zip only.
    takes_password: bool,
    /// Whether it compresses at all, so a level means something.
    compresses: bool,
}

/// The formats offered, in order: the first is the default.
pub(super) const FORMATS: &[Format] = &[
    Format {
        ending: ".zip",
        label: "zip",
        about: "Opens anywhere, Windows and macOS included.",
        takes_password: true,
        compresses: true,
    },
    Format {
        ending: ".tar.gz",
        label: "tar.gz",
        about: "Keeps permissions; opens almost anywhere.",
        takes_password: false,
        compresses: true,
    },
    Format {
        ending: ".tar.xz",
        label: "tar.xz",
        about: "Smaller than tar.gz, slower to make.",
        takes_password: false,
        compresses: true,
    },
    Format {
        ending: ".tar.zst",
        label: "tar.zst",
        about: "Small and fast; keeps permissions.",
        takes_password: false,
        compresses: true,
    },
    Format {
        ending: ".7z",
        label: "7z",
        about: "Smallest; needs 7-Zip or the like elsewhere.",
        takes_password: false,
        compresses: true,
    },
    Format {
        ending: ".tar",
        label: "tar",
        about: "Not compressed: only put together.",
        takes_password: false,
        compresses: false,
    },
];

/// How hard to compress.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Level {
    Fast,
    #[default]
    Normal,
    Best,
}

impl Level {
    pub(super) const ALL: [Level; 3] = [Level::Fast, Level::Normal, Level::Best];

    fn label(self) -> &'static str {
        match self {
            Level::Fast => "Fast",
            Level::Normal => "Normal",
            Level::Best => "Best",
        }
    }

    /// bsdtar's `compression-level` for it in a format ending in `ending`;
    /// `None` for each format's own default.
    fn bsdtar_level(self, ending: &str) -> Option<u32> {
        match self {
            Level::Fast => Some(1),
            Level::Normal => None,
            // zstd goes well past the others' 9.
            Level::Best if ending == ".tar.zst" => Some(19),
            Level::Best => Some(9),
        }
    }
}

/// An archive to make, as the modal has it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Request {
    /// The pane to put the cursor of on the archive.
    pub(super) panel: EntityId,
    /// Where the names are, and the archive goes, unless `into` says.
    pub(super) base: PathBuf,
    /// The names to put in, as they are in `base`.
    pub(super) names: Vec<PathBuf>,
    /// The directory the archive goes in.
    pub(super) into: PathBuf,
    /// The archive's file name, with its ending.
    pub(super) file: String,
    pub(super) level: Level,
    /// For a zip, the password to encrypt it with.
    pub(super) password: Option<String>,
    /// The size of each part, in bytes, if it is split.
    pub(super) part_size: Option<u64>,
}

/// What goes in an archive of `paths`: the directory the names are in,
/// and the names. With `smart`, a single folder goes in as its contents;
/// else everything picked goes in as it is. `None` for nothing to put in.
pub(super) fn contents(paths: &[PathBuf], smart: bool) -> Option<(PathBuf, Vec<PathBuf>)> {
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

/// The name offered for an archive of `paths`, whatever goes in it: one
/// file's name without its extension, one folder's name, or for several,
/// the name of the folder they are in.
pub(super) fn offered_name(paths: &[PathBuf]) -> String {
    let name_of = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    };
    match paths {
        [one] if one.is_dir() => name_of(one),
        [one] => one
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned()),
        many => many.first().and_then(|first| name_of(first.parent()?)),
    }
    .unwrap_or_else(|| "archive".to_string())
}

impl Workspace {
    /// Open the Compress modal for `paths`, from pane `panel`.
    pub(super) fn ask_compress(
        &mut self,
        panel: EntityId,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() || self.compress_dialog.is_some() {
            return;
        }
        let dialog = cx.new(|cx| CompressDialog::new(panel, paths, window, cx));
        cx.subscribe_in(&dialog, window, Self::on_compress_dialog)
            .detach();
        self.compress_dialog = Some(dialog);
        cx.notify();
    }

    fn on_compress_dialog(
        &mut self,
        dialog: &Entity<CompressDialog>,
        event: &DialogEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        dialog.update(cx, |dialog, cx| dialog.restore_focus(window, cx));
        self.compress_dialog = None;
        cx.notify();
        if let DialogEvent::Compress(request) = event {
            self.compress(request.clone(), window, cx);
        }
    }

    /// The open Compress modal, over everything else, and a backdrop whose
    /// click closes it, as the palette's does.
    pub(super) fn render_compress_dialog(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl gpui::IntoElement + use<>> {
        use gpui::prelude::*;
        let dialog = self.compress_dialog.clone()?;
        let cancel = dialog.clone();
        Some(
            gpui::div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .pt(gpui::px(64.0))
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |_, _: &gpui::MouseDownEvent, _, cx| {
                        cancel.update(cx, |dialog, cx| dialog.cancel(cx));
                    }),
                )
                .child(dialog),
        )
    }

    /// Make the archive `request` says, under another name if its own is
    /// taken (as `[name-taken]` says), and put the cursor of its pane on it
    /// (on its first part, split).
    pub(super) fn compress(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut wanted = Wanted::new(request.into.join(&request.file), false);
        wanted.sources = request
            .names
            .iter()
            .map(|name| request.base.join(name))
            .collect();
        // A folder going in as its contents.
        if request.base != request.into {
            wanted.sources.push(request.base.clone());
        }
        if request.part_size.is_some() {
            wanted.also = Some(|to| part_path(to, 1));
        }
        let then = move |workspace: &mut Self,
                         outcome: Outcome,
                         _: &mut Window,
                         cx: &mut Context<Self>| {
            let Some(Some(settled)) = outcome.and_then(|settled| settled.into_iter().next()) else {
                return;
            };
            let mut request = request;
            request.file = settled
                .to
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            workspace.make_compressed(request, settled, cx);
        };
        self.settle_names(vec![wanted], "made", window, cx, Box::new(then));
    }

    /// Make the archive `request` says at `settled`'s place.
    fn make_compressed(&mut self, request: Request, settled: Settled, cx: &mut Context<Self>) {
        let to = settled.to.clone();
        let saying = format!("Compressing into {}…", request.file);
        let panel = request.panel;
        let changed = vec![request.into.clone()];
        let sources: Vec<PathBuf> = request
            .names
            .iter()
            .map(|name| request.base.join(name))
            .collect();
        let into = super::file_log::shown(&to, cx);
        let mut logged = super::file_log::on_paths(
            &sources,
            |one| format!("Compressed {one} into {into}"),
            |many| format!("Compressed {many} into {into}"),
            cx,
        );
        logged
            .details
            .extend(super::file_log::made_room([&settled], cx));
        self.run_file_op_saying(Some(saying), logged, changed, Some(panel), cx, move || {
            make_room([&settled])?;
            make_archive(&request, &to)?;
            match request.part_size {
                Some(size) => split(&to, size).map(Some),
                None => Ok(Some(to)),
            }
        });
    }
}

/// Make the archive `to` as `request` says. Blocks. What it left of a
/// failed one goes.
fn make_archive(request: &Request, to: &Path) -> Result<(), String> {
    // The format the name ends as; the longest ending, should two fit.
    let format = FORMATS
        .iter()
        .filter(|format| request.file.ends_with(format.ending))
        .max_by_key(|format| format.ending.len());
    let mut options = Vec::new();
    // A plain tar is not compressed, and takes no level.
    if let Some(format) = format.filter(|format| format.compresses)
        && let Some(level) = request.level.bsdtar_level(format.ending)
    {
        options.push(format!("compression-level={level}"));
    }
    let password = request
        .password
        .as_deref()
        .filter(|password| !password.is_empty());
    if password.is_some() {
        options.push("zip:encryption=aes256".to_string());
    }
    let mut command = Command::new(BSDTAR);
    command.arg("-a").arg("-c").arg("-f").arg(to);
    if !options.is_empty() {
        command.arg("--options").arg(options.join(","));
    }
    if let Some(password) = password {
        command.arg("--passphrase").arg(password);
    }
    let ran = command
        .arg("-C")
        .arg(&request.base)
        // A name that starts with `-` is a name.
        .arg("--")
        .args(&request.names)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output();
    let failed = match ran {
        Ok(done) if done.status.success() => return Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err("bsdtar is not installed, so nothing can be compressed".into());
        }
        Err(err) => format!("bsdtar: {err}"),
        Ok(done) => {
            let said = String::from_utf8_lossy(&done.stderr);
            said.lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .map_or_else(|| "bsdtar failed".into(), |line| line.trim().to_string())
        }
    };
    let _ = std::fs::remove_file(to);
    Err(format!("cannot make {}: {failed}", to.display()))
}

/// Part `n` (from 1) of the archive `to`: `a.zip.001`, as 7-Zip names
/// parts, which it opens joined, as `cat a.zip.* > a.zip` joins them.
fn part_path(to: &Path, n: usize) -> PathBuf {
    let mut name = to.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{n:03}"));
    to.with_file_name(name)
}

/// Cut the file `whole` into parts of `size` bytes beside it, the last one
/// what is left, and remove it; the first part's path. Blocks. A failure
/// takes away the parts made and leaves the whole.
fn split(whole: &Path, size: u64) -> Result<PathBuf, String> {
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
                n += 1;
                part =
                    Some(std::fs::File::create(part_path(whole, n)).map_err(|err| fail(n, err))?);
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
        n = 1;
        std::fs::File::create(part_path(whole, 1)).map_err(|err| fail(1, err))?;
    }
    std::fs::remove_file(whole).map_err(|err| fail(n, err))?;
    Ok(part_path(whole, 1))
}

#[cfg(test)]
mod tests;
