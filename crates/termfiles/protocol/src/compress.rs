//! Making an archive of files, as the Compress modal asks it of the core:
//! the formats offered, how hard to compress, and what to make.

use std::path::{Path, PathBuf};

/// A format an archive can be made in.
pub struct Format {
    /// What the archive's name ends in, which is also how bsdtar is told
    /// the format (`-a`).
    pub ending: &'static str,
    /// What its button says.
    pub label: &'static str,
    /// What it is good for, under the buttons while it is picked.
    pub about: &'static str,
    /// Whether it can be encrypted: libarchive encrypts zip only.
    pub takes_password: bool,
    /// Whether it compresses at all, so a level means something.
    pub compresses: bool,
}

/// The formats offered, in order: the first is the default.
pub const FORMATS: &[Format] = &[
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
pub enum Level {
    Fast,
    #[default]
    Normal,
    Best,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Fast, Level::Normal, Level::Best];

    pub fn label(self) -> &'static str {
        match self {
            Level::Fast => "Fast",
            Level::Normal => "Normal",
            Level::Best => "Best",
        }
    }

    /// bsdtar's `compression-level` for it in a format ending in `ending`;
    /// `None` for each format's own default.
    pub fn bsdtar_level(self, ending: &str) -> Option<u32> {
        match self {
            Level::Fast => Some(1),
            Level::Normal => None,
            // zstd goes well past the others' 9.
            Level::Best if ending == ".tar.zst" => Some(19),
            Level::Best => Some(9),
        }
    }
}

/// An archive to make: what goes in it, and how.
#[derive(Clone, Debug, PartialEq)]
pub struct Making {
    /// Where the names are.
    pub base: PathBuf,
    /// The names to put in, as they are in `base`.
    pub names: Vec<PathBuf>,
    /// The archive's file name, with its ending.
    pub file: String,
    pub level: Level,
    /// For a zip, the password to encrypt it with.
    pub password: Option<String>,
    /// The size of each part, in bytes, if it is split.
    pub part_size: Option<u64>,
}

/// Part `n` (from 1) of the archive `to`: `a.zip.001`, as 7-Zip names
/// parts, which it opens joined, as `cat a.zip.* > a.zip` joins them.
pub fn part_path(to: &Path, n: usize) -> PathBuf {
    let mut name = to.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{n:03}"));
    to.with_file_name(name)
}
