//! The applications a file can be opened with, as the desktop knows them:
//! the `.desktop` entries in the XDG data directories' `applications`, and
//! the file's type as `xdg-mime` tells it.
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
use std::process::Command;

use crate::icons::IconFinder;

/// An application a file can be opened with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopApp {
    /// The entry's desktop file id: `org.gnome.Loupe.desktop`.
    pub id: String,
    /// Its name, in the user's language where the entry has it.
    pub name: String,
    /// Its command, with field codes (`%f`) to fill in.
    exec: String,
    /// The types it says it opens.
    types: Vec<String>,
    /// Shown in menus (not `NoDisplay`): offered whether or not it is the
    /// default.
    listed: bool,
    /// It runs in a terminal (`Terminal=true`), which termfiles gives it.
    pub terminal: bool,
    /// The icon its entry names (`Icon=`).
    icon_name: Option<String>,
    /// The file of that icon, once looked up ([`Choices::find_icons`]).
    pub icon: Option<PathBuf>,
}

/// The applications to offer for one file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choices {
    /// The file's type, if it could be told.
    pub file_type: Option<String>,
    /// The applications for its type, the default first.
    pub for_type: Vec<DesktopApp>,
    /// Whether the first of `for_type` is the desktop's default.
    pub has_default: bool,
    /// Every other application that opens a file, by name.
    pub others: Vec<DesktopApp>,
}

/// Where the applications and the type relations are read from.
pub struct Sources {
    /// The data directories, the most important first: `$XDG_DATA_HOME`,
    /// then each of `$XDG_DATA_DIRS`.
    pub data_dirs: Vec<PathBuf>,
    /// The language the names are wanted in: `ja_JP.UTF-8`, or empty.
    pub locale: String,
}

impl Sources {
    /// As the environment says.
    pub fn from_env() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| home.map(|home| home.join(".local/share")));
        let dirs = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|dirs| !dirs.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let mut data_dirs: Vec<PathBuf> = data_home.into_iter().collect();
        for dir in dirs.split(':').map(PathBuf::from) {
            if dir.is_absolute() && !data_dirs.contains(&dir) {
                data_dirs.push(dir);
            }
        }
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|var| std::env::var(var).ok().filter(|value| !value.is_empty()))
            .unwrap_or_default();
        Self { data_dirs, locale }
    }
}

/// The applications to offer for `path`, asking `xdg-mime` its type and the
/// default for that type. Reads the disk, and runs `xdg-mime`: not for the
/// UI thread.
pub fn choices_for(path: &Path, sources: &Sources) -> Choices {
    let file_type = xdg_mime(&["query", "filetype"], path.as_os_str());
    let default = file_type
        .as_deref()
        .and_then(|kind| xdg_mime(&["query", "default"], kind.as_ref()));
    let mut choices = choices(
        &applications(sources),
        file_type,
        default.as_deref(),
        &type_parents(sources),
    );
    choices.find_icons(&IconFinder::from_env(&sources.data_dirs));
    choices
}

/// The desktop's default application for `path`, as `xdg-mime` has it, if
/// its entry is installed. Runs `xdg-mime`: not for the UI thread.
pub fn default_for(path: &Path, sources: &Sources) -> Option<DesktopApp> {
    let kind = xdg_mime(&["query", "filetype"], path.as_os_str())?;
    let id = xdg_mime(&["query", "default"], kind.as_ref())?;
    applications(sources).into_iter().find(|app| app.id == id)
}

impl Choices {
    /// Look up the icon of every application offered.
    pub fn find_icons(&mut self, finder: &IconFinder) {
        for app in self.for_type.iter_mut().chain(&mut self.others) {
            app.icon = app.icon_name.as_deref().and_then(|name| finder.find(name));
        }
    }
}

/// What `xdg-mime <args> <last>` prints, trimmed, when it succeeds with
/// something.
fn xdg_mime(args: &[&str], last: &std::ffi::OsStr) -> Option<String> {
    let output = Command::new("xdg-mime")
        .args(args)
        .arg(last)
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (output.status.success() && !text.is_empty()).then(|| text.to_owned())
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

/// A string value with its escapes (`\s`, `\n`, `\t`, `\\`) undone.
fn unescape(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

impl DesktopApp {
    /// This application, run in a terminal, for tests.
    #[cfg(test)]
    pub fn in_terminal(mut self) -> Self {
        self.terminal = true;
        self
    }

    /// An application as an entry would give it, for tests.
    #[cfg(test)]
    pub fn new(id: &str, name: &str, exec: &str, types: &[&str]) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            exec: exec.into(),
            types: types.iter().map(|kind| kind.to_string()).collect(),
            listed: true,
            terminal: false,
            icon_name: None,
            icon: None,
        }
    }

    /// The command that opens `path` with this application, as program and
    /// arguments: the entry's `Exec`, split as the spec quotes it, with
    /// `%f`, `%F`, `%u` and `%U` the path and the other field codes dropped.
    pub fn command_for(&self, path: &Path) -> Result<Vec<String>, String> {
        let path = path.to_string_lossy();
        let mut argv = Vec::new();
        for word in split_exec(&unescape(&self.exec))? {
            match word.as_str() {
                "%f" | "%F" | "%u" | "%U" => argv.push(path.to_string()),
                "%i" | "%c" | "%k" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {}
                _ => {
                    let mut out = String::new();
                    let mut chars = word.chars();
                    while let Some(c) = chars.next() {
                        if c != '%' {
                            out.push(c);
                            continue;
                        }
                        match chars.next() {
                            Some('%') => out.push('%'),
                            Some('f' | 'F' | 'u' | 'U') => out.push_str(&path),
                            Some('c') => out.push_str(&self.name),
                            _ => {}
                        }
                    }
                    argv.push(out);
                }
            }
        }
        if argv.is_empty() {
            return Err(format!("{} has no command", self.name));
        }
        Ok(argv)
    }
}

/// `exec` split into words: on spaces, with double quotes holding a word
/// together and a backslash in them taking the next character as it is.
fn split_exec(exec: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => word.extend(chars.next()),
                        Some(c) => word.push(c),
                        None => return Err(format!("an unclosed quote in `{exec}`")),
                    }
                }
            }
            ' ' | '\t' => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            c => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Ok(words)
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
