//! A file's type, and the desktop's default application for a type, as the
//! XDG specs have them: the type from the shared-mime-info database (the
//! `xdg-mime` crate), by the file's name and, for a regular file, by what it
//! begins with; the default from the `mimeapps.list` files.
//!
//! This is what `xdg-mime query filetype` and `xdg-mime query default`
//! answered, without running the script, which asks the desktop's own tools
//! and took most of a second where it has no shortcut for the desktop.

use std::collections::HashSet;
use std::fs::{File, Metadata};
use std::io::Read as _;
use std::os::unix::fs::FileTypeExt as _;
use std::path::{Path, PathBuf};

use termfiles_protocol::apps::DesktopApp;
use xdg_mime::SharedMimeInfo;

/// How much of a regular file is read to tell its type by what it holds:
/// more than the database's rules look at. The crate reads only what its
/// rules need when it opens the file itself, but it opens any path it is
/// given, and opening a named pipe waits until something writes to it.
const SNIFFED: u64 = 64 * 1024;

/// The shared-mime-info database, from the XDG data directories. `None`
/// with no home to find the user's own part of it in, where the crate
/// would panic.
pub fn database() -> Option<SharedMimeInfo> {
    termfiles_files_core::data_home()?;
    Some(SharedMimeInfo::new())
}

/// `path`'s type, as `xdg-mime query filetype` gave it: `text/x-rust`,
/// `inode/directory`. A link is followed. Only a regular file is read.
pub fn file_type(path: &Path, db: &SharedMimeInfo) -> Option<String> {
    let metadata = std::fs::metadata(path).ok()?;
    if let Some(kind) = special_type(&metadata) {
        return Some(kind.to_owned());
    }
    let mut guess = db.guess_mime_type();
    if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
        guess.file_name(name);
    }
    if metadata.is_file() {
        guess.data(&head(path));
    }
    guess.metadata(metadata);
    Some(guess.guess().mime_type().essence_str().to_owned())
}

/// The type of what is neither a file nor a directory, by shared-mime-info's
/// names for them: the crate would call a named pipe an empty file.
fn special_type(metadata: &Metadata) -> Option<&'static str> {
    let kind = metadata.file_type();
    Some(if kind.is_fifo() {
        "inode/fifo"
    } else if kind.is_socket() {
        "inode/socket"
    } else if kind.is_block_device() {
        "inode/blockdevice"
    } else if kind.is_char_device() {
        "inode/chardevice"
    } else {
        return None;
    })
}

/// The start of a regular file, as much of it as [`SNIFFED`]; nothing if it
/// cannot be read, when the type goes by the name alone.
fn head(path: &Path) -> Vec<u8> {
    let mut data = Vec::new();
    if let Ok(file) = File::open(path) {
        let _ = file.take(SNIFFED).read_to_end(&mut data);
    }
    data
}

/// Where the `mimeapps.list` files are, the one that counts most first, as
/// the spec orders them: in each of `config_dirs`, then in `applications` in
/// each of `data_dirs`; in each, every desktop's own (`kde-mimeapps.list`)
/// before the plain one. A data directory's `defaults.list`, which the spec
/// has replaced and `xdg-mime` still read, comes last in it.
pub fn mimeapps_lists(
    config_dirs: &[PathBuf],
    data_dirs: &[PathBuf],
    desktops: &[String],
) -> Vec<PathBuf> {
    let names = |old: bool| {
        desktops
            .iter()
            .map(|desktop| format!("{desktop}-mimeapps.list"))
            .chain(["mimeapps.list".to_string()])
            .chain(old.then(|| "defaults.list".to_string()))
            .collect::<Vec<_>>()
    };
    let config = config_dirs.iter().map(|dir| (dir.clone(), names(false)));
    let data = data_dirs
        .iter()
        .map(|dir| (dir.join("applications"), names(true)));
    config
        .chain(data)
        .flat_map(|(dir, names)| names.into_iter().map(move |name| dir.join(name)))
        .collect()
}

/// The text of each of `paths` that can be read, in order.
pub fn read_lists(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .collect()
}

/// The desktop's default application for `kind`, by its id: as `lists` (the
/// `mimeapps.list` files' texts, the one that counts most first) say, of
/// `apps` (those installed, in the order the desktop reads them).
///
/// The first default given for the type that is installed. With none, the
/// first association added for it, then the first of `apps` whose entry
/// names the type, as `xdg-mime` took it from `mimeinfo.cache`; neither one
/// that a list as much counted, or more, removed.
pub fn default_app(kind: &str, lists: &[String], apps: &[DesktopApp]) -> Option<String> {
    let said: Vec<Said> = lists.iter().map(|text| Said::of(text, kind)).collect();
    let installed = |id: &str| apps.iter().any(|app| app.id == id);
    if let Some(id) = said
        .iter()
        .flat_map(|said| &said.defaults)
        .find(|id| installed(id))
    {
        return Some(id.clone());
    }
    let mut removed = HashSet::new();
    for said in &said {
        removed.extend(said.removed.iter().map(String::as_str));
        if let Some(id) = said
            .added
            .iter()
            .find(|id| installed(id) && !removed.contains(id.as_str()))
        {
            return Some(id.clone());
        }
    }
    apps.iter()
        .find(|app| {
            app.types.iter().any(|named| named == kind) && !removed.contains(app.id.as_str())
        })
        .map(|app| app.id.clone())
}

/// What one `mimeapps.list` says of a type, in each of its sections.
#[derive(Default)]
struct Said {
    defaults: Vec<String>,
    added: Vec<String>,
    removed: Vec<String>,
}

impl Said {
    /// What `text` says of `kind`: the ids of each `kind=` line, in the
    /// order written, under the section it is in.
    fn of(text: &str, kind: &str) -> Self {
        let mut said = Said::default();
        let mut section: Option<&mut Vec<String>> = None;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                section = match line {
                    "[Default Applications]" => Some(&mut said.defaults),
                    "[Added Associations]" => Some(&mut said.added),
                    "[Removed Associations]" => Some(&mut said.removed),
                    _ => None,
                };
                continue;
            }
            let Some(ids) = section.as_deref_mut() else {
                continue;
            };
            if let Some((key, value)) = line.split_once('=')
                && key.trim() == kind
            {
                ids.extend(
                    value
                        .split(';')
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                        .map(str::to_owned),
                );
            }
        }
        said
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, types: &[&str]) -> DesktopApp {
        DesktopApp {
            id: id.into(),
            name: id.into(),
            exec: format!("{id} %f"),
            types: types.iter().map(|kind| kind.to_string()).collect(),
            listed: true,
            terminal: false,
            icon_name: None,
            icon: None,
        }
    }

    fn lists(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| text.to_string()).collect()
    }

    #[test]
    fn the_lists_are_read_the_desktops_own_first_config_before_data() {
        let lists = mimeapps_lists(
            &["/home/me/.config".into(), "/etc/xdg".into()],
            &["/usr/share".into()],
            &["niri".into()],
        );
        let names: Vec<_> = lists.iter().map(|path| path.to_str().unwrap()).collect();
        assert_eq!(
            names,
            [
                "/home/me/.config/niri-mimeapps.list",
                "/home/me/.config/mimeapps.list",
                "/etc/xdg/niri-mimeapps.list",
                "/etc/xdg/mimeapps.list",
                "/usr/share/applications/niri-mimeapps.list",
                "/usr/share/applications/mimeapps.list",
                "/usr/share/applications/defaults.list",
            ]
        );
    }

    #[test]
    fn the_first_default_installed_wins_across_the_lists() {
        let apps = [app("editor.desktop", &[]), app("viewer.desktop", &[])];
        let lists = lists(&[
            "[Default Applications]\ntext/plain=gone.desktop;\n",
            "# the system's\n[Default Applications]\ntext/plain = gone.desktop;viewer.desktop;editor.desktop\n",
        ]);
        assert_eq!(
            default_app("text/plain", &lists, &apps).as_deref(),
            Some("viewer.desktop")
        );
    }

    #[test]
    fn a_line_for_another_type_or_section_is_not_a_default() {
        let apps = [app("editor.desktop", &[])];
        let lists = lists(&[
            "[Default Applications]\ntext/html=editor.desktop\n[Other]\ntext/plain=editor.desktop\n",
        ]);
        assert_eq!(default_app("text/plain", &lists, &apps), None);
    }

    #[test]
    fn with_no_default_an_added_association_then_an_entry_naming_the_type() {
        let apps = [
            app("first.desktop", &["image/png"]),
            app("second.desktop", &["image/png"]),
        ];
        let added = lists(&["[Added Associations]\nimage/png=second.desktop;\n"]);
        assert_eq!(
            default_app("image/png", &added, &apps).as_deref(),
            Some("second.desktop")
        );
        assert_eq!(
            default_app("image/png", &[], &apps).as_deref(),
            Some("first.desktop"),
            "the first entry, in the order the desktop reads them"
        );
    }

    #[test]
    fn a_removed_association_is_passed_over_but_not_a_default() {
        let apps = [
            app("first.desktop", &["image/png"]),
            app("second.desktop", &["image/png"]),
        ];
        let removed = lists(&[
            "[Removed Associations]\nimage/png=first.desktop\n",
            "[Added Associations]\nimage/png=first.desktop\n",
        ]);
        assert_eq!(
            default_app("image/png", &removed, &apps).as_deref(),
            Some("second.desktop")
        );
        let chosen = lists(&[
            "[Default Applications]\nimage/png=first.desktop\n[Removed Associations]\nimage/png=first.desktop\n",
        ]);
        assert_eq!(
            default_app("image/png", &chosen, &apps).as_deref(),
            Some("first.desktop"),
            "a default is the user's choice"
        );
    }

    /// A database of two globs and one magic rule, in a scratch directory.
    fn database_in(dir: &Path) -> SharedMimeInfo {
        let mime = dir.join("mime");
        std::fs::create_dir_all(&mime).unwrap();
        std::fs::write(
            mime.join("globs2"),
            "50:text/x-rust:*.rs\n50:image/png:*.png\n",
        )
        .unwrap();
        let magic = b"MIME-Magic\0\n[50:image/png]\n>0=\0\x04\x89PNG\n";
        std::fs::write(mime.join("magic"), magic).unwrap();
        SharedMimeInfo::new_for_directory(dir)
    }

    #[test]
    fn a_file_is_known_by_its_name_or_what_it_begins_with() {
        let dir = crate::scratch::TempDir::new("mime-file-type");
        let db = database_in(&dir.join("share"));
        std::fs::write(dir.join("main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(dir.join("picture"), b"\x89PNG\r\n\x1a\n").unwrap();
        assert_eq!(
            file_type(&dir.join("main.rs"), &db).as_deref(),
            Some("text/x-rust")
        );
        assert_eq!(
            file_type(&dir.join("picture"), &db).as_deref(),
            Some("image/png"),
            "no extension: by its first bytes"
        );
        assert_eq!(file_type(&dir, &db).as_deref(), Some("inode/directory"));
        assert_eq!(file_type(&dir.join("nothing"), &db), None);
    }

    #[test]
    fn a_named_pipe_is_told_without_opening_it() {
        let dir = crate::scratch::TempDir::new("mime-pipe");
        let db = database_in(&dir.join("share"));
        let pipe = dir.join("pipe.rs");
        nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRWXU).unwrap();
        // Opening it would wait here for a writer that never comes.
        assert_eq!(file_type(&pipe, &db).as_deref(), Some("inode/fifo"));
    }
}
