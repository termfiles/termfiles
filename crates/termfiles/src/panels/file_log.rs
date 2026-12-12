//! What this termfiles has done to files, for as long as it runs: each
//! copy, move, trash, deletion, rename, file made, archive made or
//! extracted, and archive written back, in the order they ended, with whether
//! each went through. Workspace: Show File Log (`workspace::ShowFileLog`)
//! lists them in the palette, newest first; choosing one lists what it
//! did item by item. A file log pane (`log = {}` in a layout, or
//! Workspace: Open File Log) shows them as they come; see
//! [`super::log_pane`].
//!
//! The log itself is `termfiles-file-log`'s, the process's (a gpui
//! global), shared by its windows; what is here is how the app's
//! operations are written in it.

use std::path::{Path, PathBuf};

use gpui::{App, Context, Window};

use crate::palette::Palette;

use super::files::FilesPanel;
use super::name_taken::Settled;
use super::panel::home_relative;
use super::prompts::Pick;
use super::undo::Undo;
use super::workspace::Workspace;

pub(super) use termfiles_file_log::{Kind, Logged};

/// The log, its entries undone by an [`Undo`].
pub(super) type FileLog = termfiles_file_log::Log<Undo>;

/// One operation done, or tried, with what undoes it.
pub(super) type Entry = termfiles_file_log::Record<Undo>;

/// An entry as a row of the palette, or of a file log pane.
pub(super) fn row(entry: &Entry) -> String {
    termfiles_file_log::row(&entry.shown())
}

/// `path` for a person to read in the log: inside an archive as the path
/// through the archive, and from `~` where it is in home.
pub(super) fn shown(path: &Path, cx: &App) -> String {
    home_relative(&FilesPanel::shown(path, cx))
}

/// The lines saying what went to the trash to make room, of `settled`.
pub(super) fn made_room<'a>(
    settled: impl IntoIterator<Item = &'a Settled>,
    cx: &App,
) -> Vec<String> {
    settled
        .into_iter()
        .filter(|settled| settled.replace)
        .map(|settled| format!("{} to the trash, to make room", shown(&settled.to, cx)))
        .collect()
}

/// "1 item", "3 items".
pub(super) fn items(n: usize) -> String {
    if n == 1 {
        "1 item".into()
    } else {
        format!("{n} items")
    }
}

/// What a copy or a move (`verb`, "Copied" or "Moved") of each pair's
/// first to its place is logged as.
pub(super) fn transferred(verb: &str, pairs: &[(PathBuf, Settled)], cx: &App) -> Logged {
    let room = made_room(pairs.iter().map(|(_, settled)| settled), cx);
    let what = match pairs {
        [(from, settled)] => {
            let mut what = format!("{verb} {} to {}", shown(from, cx), shown(&settled.to, cx));
            if settled.replace {
                what.push_str(", the one there to the trash");
            }
            what
        }
        many => {
            let into = many[0].1.to.parent().unwrap_or(Path::new("/"));
            format!("{verb} {} into {}", items(many.len()), shown(into, cx))
        }
    };
    let mut details: Vec<String> = pairs
        .iter()
        .map(|(from, settled)| format!("{} → {}", shown(from, cx), shown(&settled.to, cx)))
        .collect();
    details.extend(room);
    if pairs.len() == 1 {
        details.clear();
    }
    Logged::new(what).with_details(details)
}

/// What an operation on each of `paths` is logged as: `one` with the one's
/// path, or `many` with how many, and each path in the details.
pub(super) fn on_paths(
    paths: &[PathBuf],
    one: impl Fn(&str) -> String,
    many: impl Fn(&str) -> String,
    cx: &App,
) -> Logged {
    match paths {
        [path] => Logged::new(one(&shown(path, cx))),
        paths => Logged::new(many(&items(paths.len())))
            .with_details(paths.iter().map(|path| shown(path, cx)).collect()),
    }
}

impl Workspace {
    /// List the file operations done so far, newest first.
    pub(super) fn show_file_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries = FileLog::newest_first(cx);
        if entries.is_empty() {
            let _ = self.show_notice(Ok("No file operations yet".into()), cx);
            return;
        }
        let rows = entries.iter().map(row).collect();
        self.open_palette(
            Palette::pick("File operations, newest first", rows, window, cx),
            Some(Pick::FileLog(entries)),
            cx,
        );
    }

    /// An entry chosen in the log: what it did item by item, if it did more
    /// than its line says.
    pub(super) fn file_log_picked(
        &mut self,
        entries: Vec<Entry>,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = entries.into_iter().nth(ix) else {
            return;
        };
        if entry.logged.details.is_empty() {
            return;
        }
        let mut rows = vec![row(&entry)];
        rows.extend(
            entry
                .logged
                .details
                .iter()
                .map(|detail| format!("    {detail}")),
        );
        self.open_palette(
            Palette::pick("What it did", rows, window, cx),
            Some(Pick::FileLogDetails),
            cx,
        );
    }
}
