//! What a preview shows of a path, read off the UI thread: a folder's or an
//! archive's entries, an image, Markdown, text to highlight, or, for
//! anything else, what kind of file it is.

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// libarchive's bsdtar, at the path the flake built in, or else on `PATH`.
const BSDTAR: &str = match option_env!("TERMFILES_BSDTAR") {
    Some(path) => path,
    None => "bsdtar",
};

/// The most of a text file read: past this, the start is shown.
pub const TEXT_LIMIT: usize = 256 * 1024;
/// The most entries of a folder or an archive listed.
pub const ENTRY_LIMIT: usize = 2000;
/// How long listing an archive may take before it is given up.
const LIST_TIMEOUT: Duration = Duration::from_secs(10);

/// What is shown of a path.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// A folder's entries, folders first, each with whether it is one.
    Folder {
        entries: Vec<(String, bool)>,
        cut: bool,
    },
    /// An archive's entries, by their path inside it.
    Archive { entries: Vec<String>, cut: bool },
    /// An image, drawn from the file.
    Image,
    /// Markdown, drawn as a document.
    Markdown { text: String, cut: bool },
    /// Text, highlighted as `language` (a Markdown code block's name) when
    /// one is known for its name.
    Text {
        text: String,
        language: Option<&'static str>,
        cut: bool,
    },
    /// Anything else: what kind of file it is, and its size.
    Other { kind: String, size: u64 },
    /// It could not be read.
    Unreadable(String),
}

/// What `path` shows, `is_archive` telling whether a file holds an archive.
/// Blocks: reads the folder, the file or the archive.
pub fn load(path: &Path, is_archive: fn(&Path) -> bool) -> Content {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) => return Content::Unreadable(err.to_string()),
    };
    if meta.is_dir() {
        return folder(path);
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let extension = Path::new(&name)
        .extension()
        .map(|ext| ext.to_string_lossy().into_owned())
        .unwrap_or_default();
    if is_image(&extension) {
        return Content::Image;
    }
    if is_archive(path) {
        return archive(path);
    }
    let (bytes, cut) = match read_start(path) {
        Ok(read) => read,
        Err(err) => return Content::Unreadable(err),
    };
    let Some(text) = as_text(&bytes, cut) else {
        return Content::Other {
            kind: "binary".to_string(),
            size: meta.len(),
        };
    };
    if matches!(extension.as_str(), "md" | "markdown") {
        return Content::Markdown { text, cut };
    }
    Content::Text {
        text,
        language: language_of(&name, &extension),
        cut,
    }
}

/// The image formats gpui draws.
fn is_image(extension: &str) -> bool {
    matches!(
        extension,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "tif" | "tiff"
    )
}

/// A folder's entries, folders first, then by name.
fn folder(path: &Path) -> Content {
    let read = match fs::read_dir(path) {
        Ok(read) => read,
        Err(err) => return Content::Unreadable(err.to_string()),
    };
    let mut entries: Vec<(String, bool)> = read
        .filter_map(Result::ok)
        .map(|entry| {
            let is_dir = entry.path().is_dir();
            (entry.file_name().to_string_lossy().into_owned(), is_dir)
        })
        .collect();
    entries.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
    });
    let cut = entries.len() > ENTRY_LIMIT;
    entries.truncate(ENTRY_LIMIT);
    Content::Folder { entries, cut }
}

/// An archive's entries, as bsdtar lists them. bsdtar runs with nothing to
/// read from and is stopped past [`LIST_TIMEOUT`], as one asking a password
/// of a terminal would wait forever.
fn archive(path: &Path) -> Content {
    let child = Command::new(BSDTAR)
        .arg("-tf")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(err) => return Content::Unreadable(format!("cannot run bsdtar: {err}")),
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > LIST_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Content::Unreadable("listing the archive took too long".to_string());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(err) => return Content::Unreadable(err.to_string()),
        }
    }
    let output = match child.wait_with_output() {
        Ok(output) => output,
        Err(err) => return Content::Unreadable(err.to_string()),
    };
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Content::Unreadable(if said.is_empty() {
            "bsdtar could not list it".to_string()
        } else {
            said
        });
    }
    let mut entries: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect();
    let cut = entries.len() > ENTRY_LIMIT;
    entries.truncate(ENTRY_LIMIT);
    Content::Archive { entries, cut }
}

/// The first [`TEXT_LIMIT`] bytes of the file, and whether there was more.
fn read_start(path: &Path) -> Result<(Vec<u8>, bool), String> {
    let file = fs::File::open(path).map_err(|err| err.to_string())?;
    let mut bytes = Vec::new();
    file.take(TEXT_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| err.to_string())?;
    let cut = bytes.len() > TEXT_LIMIT;
    bytes.truncate(TEXT_LIMIT);
    Ok((bytes, cut))
}

/// `bytes` as text, or `None` for what is not: a NUL in its start, or what
/// is not UTF-8. A start cut off mid-character is dropped at the cut.
fn as_text(bytes: &[u8], cut: bool) -> Option<String> {
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return None;
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text.to_string()),
        // Only the last few bytes, split by the cut, may be wrong.
        Err(err) if cut && err.error_len().is_none() => {
            Some(String::from_utf8_lossy(&bytes[..err.valid_up_to()]).into_owned())
        }
        Err(_) => None,
    }
}

/// The Markdown code block name to highlight a file named `name` as, by
/// its extension or, for a few, its whole name.
fn language_of(name: &str, extension: &str) -> Option<&'static str> {
    let by_name = match name {
        "makefile" | "gnumakefile" => Some("make"),
        "cmakelists.txt" => Some("cmake"),
        "dockerfile" => Some("bash"),
        _ => None,
    };
    by_name.or(match extension {
        "rs" => Some("rust"),
        "py" | "pyi" => Some("python"),
        "js" | "mjs" | "cjs" | "jsx" => Some("javascript"),
        "ts" | "mts" | "cts" => Some("typescript"),
        "tsx" => Some("tsx"),
        "go" => Some("go"),
        "c" | "h" => Some("c"),
        "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" => Some("cpp"),
        "cs" => Some("csharp"),
        "java" => Some("java"),
        "kt" | "kts" => Some("kotlin"),
        "scala" | "sc" => Some("scala"),
        "swift" => Some("swift"),
        "rb" => Some("ruby"),
        "php" => Some("php"),
        "lua" => Some("lua"),
        "zig" => Some("zig"),
        "ex" | "exs" => Some("elixir"),
        "sh" | "bash" | "zsh" => Some("bash"),
        "toml" => Some("toml"),
        "yaml" | "yml" => Some("yaml"),
        "json" | "jsonc" => Some("json"),
        "html" | "htm" => Some("html"),
        "css" => Some("css"),
        "sql" => Some("sql"),
        "graphql" | "gql" => Some("graphql"),
        "proto" => Some("proto"),
        "diff" | "patch" => Some("diff"),
        "cmake" => Some("cmake"),
        "mk" => Some("make"),
        "svelte" => Some("svelte"),
        _ => None,
    })
}

/// `text` as a Markdown code block to be highlighted as `language`, fenced
/// with more backticks than any run in it, so none of it ends the block.
pub(crate) fn code_block(text: &str, language: Option<&str>) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}{}\n{text}\n{fence}\n", language.unwrap_or("text"))
}

/// A file's size, as a person reads it.
pub(crate) fn size_text(size: u64) -> String {
    termfiles_files::format_size(size)
}

/// The path `paths` brings to show: the first.
pub fn first(paths: Vec<PathBuf>) -> Option<PathBuf> {
    paths.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::TempDir;

    /// Whether `path` holds an archive, told by its name alone: the app
    /// tells it more fully.
    fn by_name(path: &Path) -> bool {
        path.extension().is_some_and(|ext| ext == "zip")
    }

    #[test]
    fn each_kind_of_path_is_told() {
        let dir = TempDir::new("preview-kinds");
        fs::create_dir(dir.join("sub")).unwrap();
        fs::write(dir.join("b.rs"), "fn main() {}\n").unwrap();
        fs::write(dir.join("a.md"), "# Title\n").unwrap();
        fs::write(dir.join("pic.png"), b"\x89PNG").unwrap();
        fs::write(dir.join("blob"), b"\x00\x01\x02").unwrap();
        fs::write(dir.join("notes"), "plain").unwrap();

        assert_eq!(
            load(&dir, by_name),
            Content::Folder {
                entries: vec![
                    ("sub".into(), true),
                    ("a.md".into(), false),
                    ("b.rs".into(), false),
                    ("blob".into(), false),
                    ("notes".into(), false),
                    ("pic.png".into(), false),
                ],
                cut: false
            },
            "folders first"
        );
        assert_eq!(
            load(&dir.join("b.rs"), by_name),
            Content::Text {
                text: "fn main() {}\n".into(),
                language: Some("rust"),
                cut: false
            }
        );
        assert_eq!(
            load(&dir.join("a.md"), by_name),
            Content::Markdown {
                text: "# Title\n".into(),
                cut: false
            }
        );
        assert_eq!(load(&dir.join("pic.png"), by_name), Content::Image);
        assert_eq!(
            load(&dir.join("blob"), by_name),
            Content::Other {
                kind: "binary".into(),
                size: 3
            }
        );
        assert!(matches!(
            load(&dir.join("notes"), by_name),
            Content::Text { language: None, .. }
        ));
        assert!(matches!(
            load(&dir.join("gone"), by_name),
            Content::Unreadable(_)
        ));
    }

    #[test]
    fn an_archive_lists_its_entries() {
        let dir = TempDir::new("preview-archive");
        fs::write(dir.join("note"), "hi").unwrap();
        let made = Command::new(BSDTAR)
            .args(["-a", "-cf", "x.zip", "note"])
            .current_dir(dir.join(""))
            .status()
            .expect("bsdtar runs");
        assert!(made.success());
        assert_eq!(
            load(&dir.join("x.zip"), by_name),
            Content::Archive {
                entries: vec!["note".into()],
                cut: false
            }
        );
    }

    #[test]
    fn a_long_text_shows_its_start() {
        let dir = TempDir::new("preview-long");
        let long = "a".repeat(TEXT_LIMIT + 10);
        fs::write(dir.join("long.txt"), &long).unwrap();
        let Content::Text { text, cut, .. } = load(&dir.join("long.txt"), by_name) else {
            panic!("text");
        };
        assert!(cut);
        assert_eq!(text.len(), TEXT_LIMIT);
    }

    #[test]
    fn a_code_block_is_fenced_past_any_backticks_in_it() {
        assert_eq!(code_block("x", Some("rust")), "```rust\nx\n```\n");
        assert_eq!(code_block("a ```` b", None), "`````text\na ```` b\n`````\n");
    }
}
