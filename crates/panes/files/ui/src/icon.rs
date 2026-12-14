//! The icon drawn before each name in the listing.
//!
//! Icons are Lucide's, named by their asset path (`icons/<name>.svg`). The
//! pane does not carry them: the embedding application's asset source has to
//! serve Lucide's icons under `icons/`, as gpui-kit's assets do. Without one
//! the icon is drawn blank and the row is otherwise the same.
//!
//! A file's icon says roughly what it holds, from its extension alone: the
//! listing reads no file's contents, which a directory of thousands could not
//! afford on every read.

use termfiles_files_protocol::{Entry, Kind};

/// The asset path of the icon for more files than one, together.
pub const FILES_ICON: &str = "icons/files.svg";

/// The asset path of the icon for an address being dragged.
pub(crate) const LINK_ICON: &str = "icons/link.svg";

/// The asset path of the icon for `entry`.
pub fn icon_path(entry: &Entry) -> &'static str {
    match entry.kind {
        Kind::Directory => "icons/folder.svg",
        Kind::Executable => "icons/file-terminal.svg",
        Kind::Symlink => "icons/file-symlink.svg",
        Kind::File => file_icon(&entry.name),
    }
}

/// The icon for a plain file named `name`, by its extension.
fn file_icon(name: &str) -> &'static str {
    // A leading dot starts a hidden file's name, not an extension.
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return "icons/file.svg";
    };
    if stem.is_empty() {
        return "icons/file.svg";
    }
    match extension.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tif" | "tiff"
        | "avif" | "heic" | "jxl" => "icons/file-image.svg",
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "wmv" => "icons/file-play.svg",
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" | "aac" => "icons/file-music.svg",
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "deb" | "rpm"
        | "iso" => "icons/file-archive.svg",
        "rs" | "c" | "h" | "cc" | "cpp" | "hpp" | "py" | "js" | "mjs" | "ts" | "tsx" | "jsx"
        | "go" | "java" | "kt" | "rb" | "lua" | "sh" | "bash" | "zsh" | "fish" | "nu" | "nix"
        | "html" | "css" | "scss" | "hs" | "zig" | "swift" | "cs" | "php" | "sql" => {
            "icons/file-code.svg"
        }
        "json" | "toml" | "yaml" | "yml" | "xml" | "ini" | "conf" | "cfg" | "kdl" | "ron"
        | "lock" => "icons/file-braces.svg",
        "csv" | "tsv" | "xlsx" | "xls" | "ods" => "icons/file-spreadsheet.svg",
        "txt" | "md" | "markdown" | "rst" | "org" | "log" | "pdf" | "doc" | "docx" | "odt"
        | "epub" => "icons/file-text.svg",
        _ => "icons/file.svg",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, kind: Kind) -> Entry {
        Entry {
            path: name.into(),
            name: name.into(),
            kind,
            len: 0,
            ok: true,
            modified: None,
        }
    }

    #[test]
    fn an_icon_is_chosen_by_kind_then_extension() {
        let icon = |name, kind| icon_path(&entry(name, kind));
        assert_eq!(icon("src", Kind::Directory), "icons/folder.svg");
        assert_eq!(icon("run.png", Kind::Executable), "icons/file-terminal.svg");
        assert_eq!(icon("link", Kind::Symlink), "icons/file-symlink.svg");
        assert_eq!(icon("main.rs", Kind::File), "icons/file-code.svg");
        assert_eq!(icon("Photo.JPG", Kind::File), "icons/file-image.svg");
        assert_eq!(icon("a.tar.gz", Kind::File), "icons/file-archive.svg");
        assert_eq!(icon("README", Kind::File), "icons/file.svg");
        assert_eq!(icon(".bashrc", Kind::File), "icons/file.svg");
        assert_eq!(icon("notes.unknown", Kind::File), "icons/file.svg");
    }
}
