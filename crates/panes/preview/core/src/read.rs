//! Reading what a preview shows of a path, off the UI thread: a folder's or an
//! archive's entries, an image, a PDF's first page, Markdown, text to
//! highlight, or, for anything else, what kind of file it is.

use std::fs;
use std::io::{self, BufRead as _, BufReader, Read};
use std::os::unix::fs::FileTypeExt as _;
use std::panic;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use termfiles_preview_protocol::{
    Bitmap, Content, ENTRY_LIMIT, PAGE_PIXELS, PDF_LIMIT, TEXT_LIMIT,
};

/// libarchive's bsdtar, at the path the flake built in, or else on `PATH`.
const BSDTAR: &str = match option_env!("TERMFILES_BSDTAR") {
    Some(path) => path,
    None => "bsdtar",
};

/// How long listing an archive may take before it is given up.
const LIST_TIMEOUT: Duration = Duration::from_secs(10);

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
    if !meta.is_file() {
        return Content::Other {
            kind: special(meta.file_type()).to_string(),
            size: meta.len(),
        };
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
    if bytes.starts_with(b"%PDF-") {
        return pdf(path, meta.len());
    }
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

/// What a path that is neither a file nor a folder is. It is never opened:
/// a named pipe would wait until something writes to it.
fn special(kind: fs::FileType) -> &'static str {
    if kind.is_fifo() {
        "named pipe"
    } else if kind.is_socket() {
        "socket"
    } else {
        "device"
    }
}

/// The image formats gpui draws.
fn is_image(extension: &str) -> bool {
    matches!(
        extension,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "tif" | "tiff"
    )
}

/// A PDF's first page, drawn on white at most [`PAGE_PIXELS`] on its longer
/// side, and how many pages it has. One past [`PDF_LIMIT`] is not read, as it
/// is read whole.
///
/// hayro is new and reads what others wrote: a panic in it is caught and
/// shown as a PDF it could not draw, rather than taking the window down.
fn pdf(path: &Path, size: u64) -> Content {
    if size > PDF_LIMIT {
        return Content::Other {
            kind: "PDF, too large to draw".to_string(),
            size,
        };
    }
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) => return Content::Unreadable(err.to_string()),
    };
    match panic::catch_unwind(|| first_page(bytes)) {
        Ok(Ok((page, pages))) => Content::Pdf { page, pages },
        Ok(Err(said)) => Content::Unreadable(said),
        Err(_) => Content::Unreadable("the PDF could not be drawn".to_string()),
    }
}

/// The first page of the PDF in `bytes`, drawn, and its number of pages.
fn first_page(bytes: Vec<u8>) -> Result<(Bitmap, usize), String> {
    use hayro::hayro_syntax::Pdf;
    use hayro::vello_cpu::color::palette::css::WHITE;
    use hayro::{PixmapSettings, RenderCache, RenderSettings};

    let pdf = Pdf::new(bytes).map_err(|err| err.to_string())?;
    let pages = pdf.pages();
    let page = pages.first().ok_or("the PDF has no pages")?;
    let (width, height) = page.render_dimensions();
    let scale = PAGE_PIXELS as f32 / width.max(height).max(1.0);
    let pixmap = hayro::render(
        page,
        &RenderCache::new(),
        &Default::default(),
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    // Drawn on white, every pixel is opaque, so premultiplied is straight.
    let mut bgra = pixmap.data_as_u8_slice().to_vec();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let page = Bitmap {
        width: u32::from(pixmap.width()),
        height: u32::from(pixmap.height()),
        bgra: bgra.into(),
    };
    Ok((page, pages.len()))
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
///
/// What it writes is read as it runs, as a full pipe would stop it: each of
/// its two by a thread, which ends with bsdtar and tells only this call.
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
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    let (tell, listed) = mpsc::channel();
    thread::spawn(move || tell.send(first_lines(stdout)));
    let said = thread::spawn(move || first_said(stderr));

    let listed = listed.recv_timeout(LIST_TIMEOUT);
    let ended = match &listed {
        // Listed to its end: how it ends says whether that is all.
        Ok(Ok((_, false))) => child.wait(),
        _ => {
            let _ = child.kill();
            child.wait()
        }
    };
    let (entries, cut) = match listed {
        Ok(Ok(listed)) => listed,
        Ok(Err(err)) => return Content::Unreadable(err.to_string()),
        Err(_) => return Content::Unreadable("listing the archive took too long".to_string()),
    };
    match ended {
        Ok(status) if cut || status.success() => Content::Archive { entries, cut },
        Ok(_) => {
            let said = said.join().unwrap_or_default();
            Content::Unreadable(if said.is_empty() {
                "bsdtar could not list it".to_string()
            } else {
                said
            })
        }
        Err(err) => Content::Unreadable(err.to_string()),
    }
}

/// The first [`ENTRY_LIMIT`] lines of `from`, and whether there was more.
fn first_lines(from: impl Read) -> io::Result<(Vec<String>, bool)> {
    let mut lines = Vec::new();
    for line in BufReader::new(from).split(b'\n') {
        let line = line?;
        if lines.len() == ENTRY_LIMIT {
            return Ok((lines, true));
        }
        lines.push(String::from_utf8_lossy(&line).into_owned());
    }
    Ok((lines, false))
}

/// The start of what `from` says, the rest of it read and let go.
fn first_said(mut from: impl Read) -> String {
    let mut said = Vec::new();
    let _ = from.by_ref().take(4096).read_to_end(&mut said);
    let _ = io::copy(&mut from, &mut io::sink());
    String::from_utf8_lossy(&said).trim().to_string()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::TempDir;

    /// Whether `path` holds an archive, told by its name alone: the app
    /// tells it more fully.
    fn by_name(path: &Path) -> bool {
        path.extension().is_some_and(|ext| ext == "zip")
    }

    /// A PDF of `pages` pages, each 200 × 100 points with its left half
    /// filled blue, written out with the offsets its cross-reference table
    /// needs.
    fn a_pdf(pages: usize) -> Vec<u8> {
        let kids: Vec<String> = (0..pages).map(|n| format!("{} 0 R", 4 + n)).collect();
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            format!(
                "<< /Type /Pages /Kids [{}] /Count {pages} >>",
                kids.join(" ")
            ),
            "<< /Length 25 >>\nstream\n0 0 1 rg 0 0 100 100 re f\nendstream".to_string(),
        ];
        for _ in 0..pages {
            objects.push(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 3 0 R >>"
                    .to_string(),
            );
        }
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (n, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend(format!("{} 0 obj\n{object}\nendobj\n", n + 1).bytes());
        }
        let table = pdf.len();
        pdf.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
        for offset in offsets {
            pdf.extend(format!("{offset:010} 00000 n \n").bytes());
        }
        pdf.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
                objects.len() + 1
            )
            .bytes(),
        );
        pdf
    }

    /// A PDF shows its first page, drawn to fit [`PAGE_PIXELS`], whatever
    /// its name; one that only starts like a PDF says it could not be read.
    #[test]
    fn a_pdf_shows_its_first_page_drawn() {
        let dir = TempDir::new("preview-pdf");
        let path = dir.join("two pages");
        fs::write(&path, a_pdf(2)).unwrap();
        let Content::Pdf { page, pages } = load(&path, by_name) else {
            panic!("{:?}", load(&path, by_name));
        };
        assert_eq!(pages, 2);
        assert_eq!((page.width, page.height), (PAGE_PIXELS, PAGE_PIXELS / 2));
        let pixel = |x: u32, y: u32| {
            let at = ((y * page.width + x) * 4) as usize;
            page.bgra[at..at + 4].to_vec()
        };
        assert_eq!(
            pixel(400, 400),
            [255, 0, 0, 255],
            "blue, as blue green red alpha"
        );
        assert_eq!(pixel(1200, 400), [255, 255, 255, 255], "white beside it");

        let broken = dir.join("broken.pdf");
        fs::write(&broken, b"%PDF-1.4\nnothing more").unwrap();
        let content = load(&broken, by_name);
        assert!(matches!(content, Content::Unreadable(_)), "{content:?}");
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

    /// More names than a pipe holds, and than are shown: bsdtar is read as
    /// it lists them, and stopped once there are enough.
    #[test]
    fn a_long_archive_shows_its_start() {
        let dir = TempDir::new("preview-long-archive");
        fs::create_dir(dir.join("many")).unwrap();
        for nth in 0..ENTRY_LIMIT + 500 {
            let name = format!("many/a-name-long-enough-to-fill-a-pipe-with-{nth}");
            fs::write(dir.join(name), "").unwrap();
        }
        let made = Command::new(BSDTAR)
            .args(["-a", "-cf", "x.zip", "many"])
            .current_dir(dir.join(""))
            .status()
            .expect("bsdtar runs");
        assert!(made.success());
        match load(&dir.join("x.zip"), by_name) {
            Content::Archive { entries, cut } => {
                assert_eq!(entries.len(), ENTRY_LIMIT);
                assert!(cut);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn what_is_no_archive_says_why() {
        let dir = TempDir::new("preview-no-archive");
        fs::write(dir.join("x.zip"), "not a zip").unwrap();
        let Content::Unreadable(why) = load(&dir.join("x.zip"), by_name) else {
            panic!("not listed");
        };
        assert!(why.contains("bsdtar"), "{why}");
    }

    /// Opening a named pipe waits until something writes to it.
    #[test]
    fn a_named_pipe_is_told_without_opening_it() {
        let dir = TempDir::new("preview-fifo");
        for name in ["pipe", "pipe.png", "pipe.zip"] {
            let pipe = dir.join(name);
            nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRWXU).unwrap();
            let (tell, told) = std::sync::mpsc::channel();
            std::thread::spawn(move || tell.send(load(&pipe, by_name)));
            let told = told.recv_timeout(Duration::from_secs(5));
            let kind = "named pipe".to_string();
            assert_eq!(told, Ok(Content::Other { kind, size: 0 }), "{name}");
        }
    }
}
