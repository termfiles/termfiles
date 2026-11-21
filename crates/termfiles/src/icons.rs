//! Finding an application's icon, as the XDG icon theme spec says: by the
//! name in its entry's `Icon=`, in the user's icon theme, the themes it
//! inherits from, then `hicolor`, then the `pixmaps` directories.
//!
//! The user's theme is the one KDE (`kdeglobals`) or GTK (`settings.ini`)
//! is set to; with neither, only `hicolor` is looked in. Within a theme, its
//! `index.theme` lists the directories and the size each holds, and the
//! ones nearest the size wanted are tried first. Only PNG and SVG are taken,
//! the two gpui draws.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The size in pixels icons are looked for at: twice the size they are
/// drawn at, for a display that doubles.
const WANTED: u32 = 40;

/// Looks icons up, reading each theme's `index.theme` once.
pub struct IconFinder {
    /// The base directories themes are in: `$XDG_DATA_DIRS/icons` and
    /// `~/.icons`, the nearest first.
    bases: Vec<PathBuf>,
    /// Where `pixmaps` are, last of all.
    pixmaps: Vec<PathBuf>,
    /// The themes to look in, in order: the user's, those it inherits, and
    /// `hicolor`.
    themes: Vec<String>,
    /// Each theme's directories, nearest the wanted size first.
    dirs: HashMap<String, Vec<String>>,
}

impl IconFinder {
    /// A finder over `data_dirs` (the nearest first), for `theme` if there
    /// is one, and `home` for `~/.icons`.
    pub fn new(data_dirs: &[PathBuf], home: Option<&Path>, theme: Option<String>) -> Self {
        let mut bases: Vec<PathBuf> = home.map(|home| home.join(".icons")).into_iter().collect();
        bases.extend(data_dirs.iter().map(|dir| dir.join("icons")));
        let pixmaps = data_dirs.iter().map(|dir| dir.join("pixmaps")).collect();
        let mut finder = Self {
            bases,
            pixmaps,
            themes: Vec::new(),
            dirs: HashMap::new(),
        };
        let mut pending: Vec<String> = theme.into_iter().collect();
        while let Some(name) = pending.pop() {
            if finder.themes.contains(&name) || name == "hicolor" {
                continue;
            }
            let (dirs, inherits) = finder.read_theme(&name);
            finder.themes.push(name.clone());
            finder.dirs.insert(name, dirs);
            // Inherited themes in the order given: pushed in reverse, so
            // the first is popped first.
            pending.extend(inherits.into_iter().rev());
        }
        let (dirs, _) = finder.read_theme("hicolor");
        finder.themes.push("hicolor".into());
        finder.dirs.insert("hicolor".into(), dirs);
        finder
    }

    /// As the environment says: the XDG data directories, `$HOME`, and the
    /// theme KDE or GTK is set to.
    pub fn from_env(data_dirs: &[PathBuf]) -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| home.as_ref().map(|home| home.join(".config")));
        let theme = config.as_deref().and_then(configured_theme);
        Self::new(data_dirs, home.as_deref(), theme)
    }

    /// The file of the icon `name` (an `Icon=` value), if one is found. A
    /// path is taken as it is.
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        let path = Path::new(name);
        if path.is_absolute() {
            return path.is_file().then(|| path.to_path_buf());
        }
        // Some entries give the file's name, extension and all.
        let name = name
            .strip_suffix(".png")
            .or_else(|| name.strip_suffix(".svg"))
            .unwrap_or(name);
        for theme in &self.themes {
            for dir in self.dirs.get(theme).into_iter().flatten() {
                for base in &self.bases {
                    if let Some(found) = icon_file(&base.join(theme).join(dir), name) {
                        return Some(found);
                    }
                }
            }
        }
        self.pixmaps.iter().find_map(|dir| icon_file(dir, name))
    }

    /// A theme's directories, nearest the wanted size first, and the themes
    /// it inherits from, from the first `index.theme` of it found.
    fn read_theme(&self, theme: &str) -> (Vec<String>, Vec<String>) {
        let Some(text) = self
            .bases
            .iter()
            .find_map(|base| std::fs::read_to_string(base.join(theme).join("index.theme")).ok())
        else {
            return (Vec::new(), Vec::new());
        };
        let sections = ini_sections(&text);
        let main = sections.get("Icon Theme");
        let list = |key: &str| -> Vec<String> {
            main.and_then(|keys| keys.get(key))
                .map(|value| {
                    value
                        .split(',')
                        .map(str::trim)
                        .filter(|item| !item.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default()
        };
        let inherits = list("Inherits");
        let mut dirs: Vec<(u32, String)> = list("Directories")
            .into_iter()
            .chain(list("ScaledDirectories"))
            .map(|dir| {
                let distance = sections
                    .get(dir.as_str())
                    .map_or(u32::MAX, |keys| distance(keys, WANTED));
                (distance, dir)
            })
            .collect();
        dirs.sort();
        (dirs.into_iter().map(|(_, dir)| dir).collect(), inherits)
    }
}

/// The icon theme the user's desktop is set to, from KDE's `kdeglobals` or
/// GTK's `settings.ini` under `config`.
fn configured_theme(config: &Path) -> Option<String> {
    let read = |file: &str, section: &str, key: &str| -> Option<String> {
        let text = std::fs::read_to_string(config.join(file)).ok()?;
        let sections = ini_sections(&text);
        let value = sections.get(section)?.get(key)?.trim();
        (!value.is_empty()).then(|| value.to_owned())
    };
    read("kdeglobals", "Icons", "Theme")
        .or_else(|| read("gtk-4.0/settings.ini", "Settings", "gtk-icon-theme-name"))
        .or_else(|| read("gtk-3.0/settings.ini", "Settings", "gtk-icon-theme-name"))
}

/// How far an icon directory's size is from `wanted`, as the spec measures
/// it: 0 for one that holds that size.
fn distance(keys: &HashMap<&str, &str>, wanted: u32) -> u32 {
    let number = |key: &str| {
        keys.get(key)
            .and_then(|value| value.trim().parse::<u32>().ok())
    };
    let Some(size) = number("Size") else {
        return u32::MAX;
    };
    let scale = number("Scale").unwrap_or(1).max(1);
    let wanted = wanted.div_ceil(scale).max(1);
    let (min, max) = match keys.get("Type").map(|kind| kind.trim()) {
        Some("Scalable") => (
            number("MinSize").unwrap_or(size),
            number("MaxSize").unwrap_or(size),
        ),
        Some("Threshold") | None => {
            let threshold = number("Threshold").unwrap_or(2);
            (size.saturating_sub(threshold), size + threshold)
        }
        Some(_) => (size, size),
    };
    if wanted < min {
        min - wanted
    } else {
        wanted.saturating_sub(max)
    }
}

/// `dir/name.png` or `dir/name.svg`, whichever is there.
fn icon_file(dir: &Path, name: &str) -> Option<PathBuf> {
    ["png", "svg"]
        .iter()
        .map(|ext| dir.join(format!("{name}.{ext}")))
        .find(|path| path.is_file())
}

/// An INI file's sections, each its keys and values (the first of a key
/// kept).
fn ini_sections(text: &str) -> HashMap<&str, HashMap<&str, &str>> {
    let mut sections: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
    let mut current = "";
    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            current = name;
            continue;
        }
        if line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            sections
                .entry(current)
                .or_default()
                .entry(key.trim())
                .or_insert(value.trim());
        }
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Scratch {
        let dir =
            std::env::temp_dir().join(format!("termfiles-icons-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn put(root: &Path, rest: &str, text: &str) {
        let path = root.join(rest);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    const HICOLOR: &str = "\
[Icon Theme]
Name=Hicolor
Directories=16x16/apps,48x48/apps,scalable/apps

[16x16/apps]
Size=16
Type=Fixed

[48x48/apps]
Size=48
Type=Fixed

[scalable/apps]
Size=128
MinSize=8
MaxSize=512
Type=Scalable
";

    #[test]
    fn the_size_nearest_the_wanted_one_is_taken() {
        let dir = scratch("size");
        let data = dir.0.join("share");
        put(&data, "icons/hicolor/index.theme", HICOLOR);
        put(&data, "icons/hicolor/16x16/apps/zed.png", "");
        put(&data, "icons/hicolor/48x48/apps/zed.png", "");
        put(&data, "icons/hicolor/16x16/apps/tiny.png", "");
        let finder = IconFinder::new(std::slice::from_ref(&data), None, None);
        assert_eq!(
            finder.find("zed"),
            Some(data.join("icons/hicolor/48x48/apps/zed.png"))
        );
        assert_eq!(
            finder.find("tiny"),
            Some(data.join("icons/hicolor/16x16/apps/tiny.png")),
            "a size off is better than none"
        );
        assert_eq!(finder.find("missing"), None);
    }

    #[test]
    fn the_users_theme_and_what_it_inherits_come_before_hicolor() {
        let dir = scratch("theme");
        let data = dir.0.join("share");
        put(&data, "icons/hicolor/index.theme", HICOLOR);
        put(&data, "icons/hicolor/48x48/apps/editor.png", "");
        put(&data, "icons/hicolor/48x48/apps/viewer.png", "");
        put(&data, "icons/hicolor/48x48/apps/other.png", "");
        put(
            &data,
            "icons/Mine/index.theme",
            "[Icon Theme]\nInherits=Base\nDirectories=apps/48\n\n[apps/48]\nSize=48\n",
        );
        put(&data, "icons/Mine/apps/48/editor.svg", "");
        put(
            &data,
            "icons/Base/index.theme",
            "[Icon Theme]\nDirectories=apps\n\n[apps]\nSize=32\nType=Scalable\nMinSize=16\nMaxSize=256\n",
        );
        put(&data, "icons/Base/apps/viewer.svg", "");
        put(&data, "pixmaps/legacy.png", "");

        let finder = IconFinder::new(std::slice::from_ref(&data), None, Some("Mine".into()));
        assert_eq!(
            finder.find("editor"),
            Some(data.join("icons/Mine/apps/48/editor.svg"))
        );
        assert_eq!(
            finder.find("viewer"),
            Some(data.join("icons/Base/apps/viewer.svg"))
        );
        assert_eq!(
            finder.find("other"),
            Some(data.join("icons/hicolor/48x48/apps/other.png"))
        );
        assert_eq!(
            finder.find("legacy.png"),
            Some(data.join("pixmaps/legacy.png"))
        );
        let absolute = data.join("pixmaps/legacy.png");
        assert_eq!(
            finder.find(absolute.to_str().unwrap()),
            Some(absolute.clone())
        );
    }

    #[test]
    fn the_theme_is_read_from_kde_then_gtk() {
        let dir = scratch("config");
        put(
            &dir.0,
            "gtk-3.0/settings.ini",
            "[Settings]\ngtk-icon-theme-name=Adwaita\n",
        );
        assert_eq!(configured_theme(&dir.0).as_deref(), Some("Adwaita"));
        put(
            &dir.0,
            "kdeglobals",
            "[General]\nName=x\n\n[Icons]\nTheme=breeze-dark\n",
        );
        assert_eq!(configured_theme(&dir.0).as_deref(), Some("breeze-dark"));
    }
}
