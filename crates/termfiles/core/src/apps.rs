//! The applications a file can be opened with, as the desktop knows them:
//! the `.desktop` entries in the XDG data directories' `applications`, and
//! the file's type and the desktop's default for it as [`crate::mime`]
//! tells them.
//!
//! An application is offered for a file when its entry names the file's
//! type, or a type that one is a kind of (shared-mime-info's `subclasses`:
//! a Rust source is a kind of plain text, so a text editor opens it). The
//! desktop's default for the type comes first. Every other application that
//! takes a file follows, for when none of those is the one wanted.
//!
//! Left out: hidden entries, and ones whose command takes no file. One that
//! runs in a terminal (`Terminal=true`: vim, htop) is offered too, to run
//! in a terminal pane of termfiles' own. One
//! kept out of menus (`NoDisplay=true`) is offered only as the default: a
//! desktop often makes such an entry when a default is set.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use termfiles_protocol::apps::unescape;
pub use termfiles_protocol::apps::{Choices, DesktopApp};

use crate::icons::IconFinder;

/// Where the applications, the type relations and the defaults are read
/// from.
pub struct Sources {
    /// The data directories, the most important first: `$XDG_DATA_HOME`,
    /// then each of `$XDG_DATA_DIRS`.
    pub data_dirs: Vec<PathBuf>,
    /// The config directories, the most important first:
    /// `$XDG_CONFIG_HOME`, then each of `$XDG_CONFIG_DIRS`.
    pub config_dirs: Vec<PathBuf>,
    /// The desktops running, from `$XDG_CURRENT_DESKTOP`, in lower case:
    /// each may have a `mimeapps.list` of its own.
    pub desktops: Vec<String>,
    /// The language the names are wanted in: `ja_JP.UTF-8`, or empty.
    pub locale: String,
}

impl Sources {
    /// As the environment says.
    pub fn from_env() -> Self {
        let data_dirs = base_dirs(
            termfiles_files_core::data_home(),
            "XDG_DATA_DIRS",
            "/usr/local/share:/usr/share",
        );
        let config_dirs = base_dirs(
            termfiles_files_core::config_home(),
            "XDG_CONFIG_DIRS",
            "/etc/xdg",
        );
        let desktops = std::env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .split(':')
            .filter(|desktop| !desktop.is_empty())
            .map(str::to_lowercase)
            .collect();
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|var| std::env::var(var).ok().filter(|value| !value.is_empty()))
            .unwrap_or_default();
        Self {
            data_dirs,
            config_dirs,
            desktops,
            locale,
        }
    }

    /// The texts of the `mimeapps.list` files, the one that counts most
    /// first.
    fn mimeapps(&self) -> Vec<String> {
        crate::mime::read_lists(&crate::mime::mimeapps_lists(
            &self.config_dirs,
            &self.data_dirs,
            &self.desktops,
        ))
    }
}

/// `home`, then each absolute directory in `$var` (`default` when it is
/// unset or empty), each once: an XDG base directory and the ones searched
/// after it.
fn base_dirs(home: Option<PathBuf>, var: &str, default: &str) -> Vec<PathBuf> {
    let dirs = std::env::var(var)
        .ok()
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| default.into());
    let mut found: Vec<PathBuf> = home.into_iter().collect();
    for dir in dirs.split(':').map(PathBuf::from) {
        if dir.is_absolute() && !found.contains(&dir) {
            found.push(dir);
        }
    }
    found
}

/// The applications to offer for `path`, by its type and the default for
/// that type. Reads the disk: not for the UI thread.
pub fn choices_for(path: &Path, sources: &Sources) -> Choices {
    let apps = applications(sources);
    let file_type = crate::mime::database().and_then(|db| crate::mime::file_type(path, &db));
    let default = file_type
        .as_deref()
        .and_then(|kind| crate::mime::default_app(kind, &sources.mimeapps(), &apps));
    let mut choices = choices(&apps, file_type, default.as_deref(), &type_parents(sources));
    find_icons(&mut choices, &IconFinder::from_env(&sources.data_dirs));
    choices
}

/// The desktop's default application for `path`, by its type, if one is
/// installed. Reads the disk: not for the UI thread.
pub fn default_for(path: &Path, sources: &Sources) -> Option<DesktopApp> {
    let kind = crate::mime::file_type(path, &crate::mime::database()?)?;
    let apps = applications(sources);
    let id = crate::mime::default_app(&kind, &sources.mimeapps(), &apps)?;
    apps.into_iter().find(|app| app.id == id)
}

/// Look up the icon of every application `choices` offers.
fn find_icons(choices: &mut Choices, finder: &IconFinder) {
    for app in choices.for_type.iter_mut().chain(&mut choices.others) {
        app.icon = app.icon_name.as_deref().and_then(|name| finder.find(name));
    }
}

/// Sort `apps` into those for `file_type` (the one with id `default` first)
/// and the rest.
fn choices(
    apps: &[DesktopApp],
    file_type: Option<String>,
    default: Option<&str>,
    parents: &HashMap<String, Vec<String>>,
) -> Choices {
    let kinds = file_type
        .as_deref()
        .map(|kind| kinds_of(kind, parents))
        .unwrap_or_default();
    let (mut for_type, mut others): (Vec<_>, Vec<_>) = apps
        .iter()
        .cloned()
        .partition(|app| app.types.iter().any(|kind| kinds.contains(kind)));
    let by_name =
        |a: &DesktopApp, b: &DesktopApp| a.name.to_lowercase().cmp(&b.name.to_lowercase());
    for_type.sort_by(by_name);
    others.sort_by(by_name);
    // The default leads, even when its entry does not name the type (the
    // user set it in mimeapps.list).
    let mut has_default = false;
    if let Some(default) = default {
        let found = for_type
            .iter()
            .position(|app| app.id == default)
            .map(|at| for_type.remove(at))
            .or_else(|| {
                let at = others.iter().position(|app| app.id == default)?;
                Some(others.remove(at))
            });
        if let Some(app) = found {
            for_type.insert(0, app);
            has_default = true;
        }
    }
    // Out of menus, and not the default: not offered.
    let at = usize::from(has_default);
    let mut rest = for_type.split_off(at);
    rest.retain(|app| app.listed);
    for_type.extend(rest);
    others.retain(|app| app.listed);
    Choices {
        file_type,
        for_type,
        has_default,
        others,
    }
}

/// `kind` and every type it is a kind of, nearest first.
fn kinds_of(kind: &str, parents: &HashMap<String, Vec<String>>) -> Vec<String> {
    let mut kinds = vec![kind.to_owned()];
    let mut at = 0;
    while at < kinds.len() {
        let mut next: Vec<String> = parents.get(&kinds[at]).cloned().unwrap_or_default();
        // Every text type is plain text too, listed or not.
        if kinds[at].starts_with("text/") {
            next.push("text/plain".into());
        }
        for parent in next {
            if !kinds.contains(&parent) {
                kinds.push(parent);
            }
        }
        at += 1;
    }
    kinds
}

/// The types each type is a kind of, from every data directory's
/// `mime/subclasses` (`child parent` per line).
fn type_parents(sources: &Sources) -> HashMap<String, Vec<String>> {
    let mut parents: HashMap<String, Vec<String>> = HashMap::new();
    for dir in &sources.data_dirs {
        let Ok(text) = std::fs::read_to_string(dir.join("mime/subclasses")) else {
            continue;
        };
        for line in text.lines() {
            if let Some((child, parent)) = line.split_once(' ') {
                let list = parents.entry(child.to_owned()).or_default();
                if !list.iter().any(|known| known == parent) {
                    list.push(parent.trim().to_owned());
                }
            }
        }
    }
    parents
}

/// Every application to offer, from each data directory's `applications`.
/// An id found in a directory nearer the front hides the same id further
/// back, as the desktop does.
fn applications(sources: &Sources) -> Vec<DesktopApp> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for dir in &sources.data_dirs {
        let root = dir.join("applications");
        for (id, path) in desktop_files(&root) {
            if !seen.insert(id.clone()) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            if let Some(app) = parse_entry(&id, &text, &sources.locale) {
                apps.push(app);
            }
        }
    }
    apps
}

/// The `.desktop` files under `root`, with their ids: the path below `root`
/// with `/` as `-`.
fn desktop_files(root: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "desktop")
                && let Ok(below) = path.strip_prefix(root)
            {
                let id = below.to_string_lossy().replace('/', "-");
                found.push((id, path));
            }
        }
    }
    found.sort();
    found
}

/// The application a `.desktop` file's text describes, if it is one to
/// offer.
fn parse_entry(id: &str, text: &str, locale: &str) -> Option<DesktopApp> {
    let mut in_entry = false;
    let mut keys: HashMap<&str, &str> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            keys.entry(key.trim()).or_insert(value.trim());
        }
    }
    let yes = |key: &str| keys.get(key).is_some_and(|value| *value == "true");
    if keys.get("Type") != Some(&"Application") || yes("Hidden") {
        return None;
    }
    let exec = keys.get("Exec")?.to_string();
    if !["%f", "%F", "%u", "%U"]
        .iter()
        .any(|code| exec.contains(code))
    {
        return None;
    }
    let name = localized(&keys, "Name", locale)?.to_owned();
    let types = keys
        .get("MimeType")
        .map(|types| {
            types
                .split(';')
                .filter(|kind| !kind.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some(DesktopApp {
        id: id.to_owned(),
        name: unescape(&name),
        exec,
        types,
        listed: !yes("NoDisplay"),
        terminal: yes("Terminal"),
        icon_name: keys
            .get("Icon")
            .map(|icon| unescape(icon))
            .filter(|icon| !icon.is_empty()),
        icon: None,
    })
}

/// `key` in the user's language (`Name[ja_JP]`, then `Name[ja]`), else as
/// it is.
fn localized<'a>(keys: &HashMap<&str, &'a str>, key: &str, locale: &str) -> Option<&'a str> {
    let lang = locale.split(['.', '@']).next().unwrap_or("");
    let short = lang.split('_').next().unwrap_or("");
    [lang, short]
        .iter()
        .filter(|tag| !tag.is_empty())
        .find_map(|tag| keys.get(format!("{key}[{tag}]").as_str()).copied())
        .or_else(|| keys.get(key).copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, name: &str, types: &[&str]) -> DesktopApp {
        DesktopApp {
            id: id.into(),
            name: name.into(),
            exec: format!("{name} %f"),
            types: types.iter().map(|kind| kind.to_string()).collect(),
            listed: true,
            terminal: false,
            icon_name: None,
            icon: None,
        }
    }

    fn names(apps: &[DesktopApp]) -> Vec<&str> {
        apps.iter().map(|app| app.name.as_str()).collect()
    }

    #[test]
    fn an_entry_is_read_with_its_name_in_the_users_language() {
        let text = "\
[Desktop Entry]
Type=Application
Name=Image Viewer
Name[ja]=画像ビューアー
Exec=loupe %U
MimeType=image/png;image/jpeg;

[Desktop Action new-window]
Name=Should not be read
Exec=other
";
        let app = parse_entry("org.gnome.Loupe.desktop", text, "ja_JP.UTF-8").unwrap();
        assert_eq!(app.name, "画像ビューアー");
        assert_eq!(app.types, ["image/png", "image/jpeg"]);
        let app = parse_entry("org.gnome.Loupe.desktop", text, "C").unwrap();
        assert_eq!(app.name, "Image Viewer");
    }

    #[test]
    fn entries_not_to_offer_are_left_out() {
        for extra in ["Hidden=true", "Type=Link"] {
            let text = format!("[Desktop Entry]\n{extra}\nType=Application\nName=A\nExec=a %f\n");
            assert_eq!(parse_entry("a.desktop", &text, ""), None, "{extra}");
        }
        let no_file = "[Desktop Entry]\nType=Application\nName=A\nExec=a\n";
        assert_eq!(parse_entry("a.desktop", no_file, ""), None);
        let in_terminal =
            "[Desktop Entry]\nType=Application\nName=Vim\nExec=vim %F\nTerminal=true\n";
        assert!(
            parse_entry("vim.desktop", in_terminal, "")
                .unwrap()
                .terminal
        );
    }

    #[test]
    fn the_command_fills_in_the_path_and_drops_the_other_codes() {
        let mut viewer = app("v.desktop", "Viewer", &[]);
        viewer.exec = r#"env "A B=1" viewer --name=%c %i %U"#.into();
        assert_eq!(
            viewer.command_for(Path::new("/tmp/a photo.png")).unwrap(),
            [
                "env",
                "A B=1",
                "viewer",
                "--name=Viewer",
                "/tmp/a photo.png"
            ]
        );
        // As written in the file: a string escape (`\\`) around a quoting one.
        viewer.exec = r#"sh -c "echo \\"%%done\\"" --file=%f"#.into();
        assert_eq!(
            viewer.command_for(Path::new("/x")).unwrap(),
            ["sh", "-c", "echo \"%done\"", "--file=/x"]
        );
        viewer.exec = r#"broken "quote %f"#.into();
        assert!(viewer.command_for(Path::new("/x")).is_err());
    }

    #[test]
    fn the_default_comes_first_then_the_rest_for_the_type_then_the_others() {
        let apps = [
            app("zed.desktop", "Zed", &["text/plain"]),
            app("gimp.desktop", "GIMP", &["image/png"]),
            app("helix.desktop", "Helix", &["text/x-rust"]),
            app("browser.desktop", "Browser", &["text/html"]),
        ];
        let parents = HashMap::from([("text/x-rust".to_string(), vec!["text/x-csrc".to_string()])]);
        let found = choices(
            &apps,
            Some("text/x-rust".into()),
            Some("zed.desktop"),
            &parents,
        );
        assert_eq!(
            names(&found.for_type),
            ["Zed", "Helix"],
            "plain text is a parent"
        );
        assert!(found.has_default);
        assert_eq!(names(&found.others), ["Browser", "GIMP"]);

        let found = choices(&apps, None, None, &parents);
        assert!(found.for_type.is_empty());
        assert!(!found.has_default);
        assert_eq!(found.others.len(), 4);
    }

    /// An entry kept out of menus is offered only when it is the default,
    /// as a desktop makes one when a default is set (Okular's per-type
    /// entries).
    #[test]
    fn an_entry_out_of_menus_is_offered_only_as_the_default() {
        let hidden = "[Desktop Entry]\nType=Application\nName=Okular\nExec=okular %U\nNoDisplay=true\nMimeType=text/markdown;\n";
        let okular = parse_entry("okularApplication_md.desktop", hidden, "").unwrap();
        let apps = [okular, app("zed.desktop", "Zed", &["text/plain"])];
        let parents = HashMap::new();
        let found = choices(
            &apps,
            Some("text/markdown".into()),
            Some("okularApplication_md.desktop"),
            &parents,
        );
        assert_eq!(names(&found.for_type), ["Okular", "Zed"]);
        let found = choices(&apps, Some("text/markdown".into()), None, &parents);
        assert_eq!(names(&found.for_type), ["Zed"]);
        assert!(found.others.is_empty());
    }

    #[test]
    fn a_nearer_directory_hides_the_same_entry_further_back() {
        let root = crate::scratch::TempDir::new("apps");
        let entry =
            |name: &str| format!("[Desktop Entry]\nType=Application\nName={name}\nExec=x %f\n");
        std::fs::create_dir_all(root.join("home/applications/kde")).unwrap();
        std::fs::create_dir_all(root.join("system/applications")).unwrap();
        std::fs::write(root.join("home/applications/a.desktop"), entry("Mine")).unwrap();
        std::fs::write(
            root.join("home/applications/kde/b.desktop"),
            entry("Nested"),
        )
        .unwrap();
        std::fs::write(root.join("system/applications/a.desktop"), entry("System")).unwrap();
        std::fs::create_dir_all(root.join("system/mime")).unwrap();
        std::fs::write(
            root.join("system/mime/subclasses"),
            "text/x-rust text/plain\n",
        )
        .unwrap();
        let sources = Sources {
            data_dirs: vec![root.join("home"), root.join("system")],
            config_dirs: Vec::new(),
            desktops: Vec::new(),
            locale: String::new(),
        };

        let apps = applications(&sources);
        let mut ids: Vec<(&str, &str)> = apps
            .iter()
            .map(|app| (app.id.as_str(), app.name.as_str()))
            .collect();
        ids.sort();
        assert_eq!(ids, [("a.desktop", "Mine"), ("kde-b.desktop", "Nested")]);
        assert_eq!(
            type_parents(&sources).get("text/x-rust"),
            Some(&vec!["text/plain".to_string()])
        );
    }
}
