//! The user's settings: `$XDG_CONFIG_HOME/termfiles/config.toml`.
//!
//! One TOML file, one section per place a setting acts — the same split as
//! the action namespaces:
//!
//! ```toml
//! [terminal]
//! shell = "/run/current-system/sw/bin/fish"
//! font-family = "JetBrains Mono"
//! font-size = 14
//! cd-up-to-archive-dir = true
//!
//! [files]
//! opener = "handlr open"
//! vim-keys = true
//! show-hidden = true
//! sort-by = "modified"
//! columns = ["size"]
//!
//! [mouse]
//! hide-while-typing = true
//!
//! [confirm]
//! trash = true
//! archive = true
//!
//! [theme]
//! background = "#101318"
//!
//! [[keymap]]
//! keys = "ctrl-shift-x"
//! action = "terminal::SelectAll"
//! context = "Terminal"
//! ```
//!
//! Everything is optional; a missing file is the defaults. A mistake costs
//! only the item it is in: an unknown key, a value of the wrong type, or a
//! color that does not parse is reported and the default kept, so one typo
//! never takes the rest of the file down with it.
//!
//! The settings live in a gpui global, read where they are used, so a later
//! reload only has to replace the global and repaint.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use gpui::{App, Global};
use serde::de::DeserializeOwned;
use toml::{Table, Value};

use termfiles_files::{Columns, Sort, SortKey, ViewOptions};

use crate::keymap::{Binding, StepRow};

/// Everything the config file can set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub terminal: TerminalSettings,
    pub files: FilesSettings,
    pub mouse: MouseSettings,
    pub confirm: ConfirmSettings,
    pub theme: Theme,
    /// Bindings laid over the built-in keymap; a row here wins over a
    /// built-in one on the same keys in the same context.
    pub keymap: Vec<Binding>,
}

impl Global for Settings {}

/// `[terminal]`
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalSettings {
    /// The program a new terminal runs. `None` is nushell (`nu`), not `$SHELL`.
    pub shell: Option<String>,
    pub font_family: String,
    /// In pixels.
    pub font_size: f32,
    /// A multiple of the font's own line height.
    pub line_height: f32,
    /// Set, `cd ..` at the top of an archive goes on to where the archive
    /// is; unset, it stays in the directory the mounts are in, where it
    /// lands (see [`crate::archives`]).
    pub cd_up_to_archive_dir: bool,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            shell: None,
            // A Nerd Font with CJK coverage; gpui's fallback stack covers the
            // rest.
            font_family: "Maple Mono NF CN".into(),
            font_size: 13.0,
            line_height: 1.4,
            cd_up_to_archive_dir: false,
        }
    }
}

/// `[files]`
#[derive(Clone, Debug, PartialEq)]
pub struct FilesSettings {
    /// The program a file is opened with, given its path: the desktop's
    /// application for the file, by default (see [`crate::opener`]). Split
    /// on spaces, so it can carry arguments (`handlr open`).
    pub opener: String,
    /// Move about a file pane with vim's keys, as yazi does: `j`, `k`, `h`,
    /// `l`, `gg`, `G` and the rest (see `crate::keymap`). Characters typed
    /// then are commands, so the search bar is `/`, not any character.
    pub vim_keys: bool,
    /// How a new file pane shows its rows: whether names starting with `.`
    /// are among them (`show-hidden`), their order (`sort-by`,
    /// `sort-reverse`) and the columns beside the name (`columns`, a list of
    /// `"size"` and `"modified"`). A layout's file pane may say otherwise.
    pub view: ViewOptions,
}

impl Default for FilesSettings {
    fn default() -> Self {
        Self {
            opener: crate::opener::OPENER.into(),
            vim_keys: false,
            view: ViewOptions::default(),
        }
    }
}

/// `sort-by`, in `[files]` or a layout's file pane, as written: `"name"`,
/// `"size"` or `"modified"`.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum SortBy {
    Name,
    Size,
    Modified,
}

/// A column `columns` names, in `[files]` or a layout's file pane, as
/// written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Column {
    Size,
    Modified,
}

/// The columns `named` shows.
pub(crate) fn columns_of(named: &[Column]) -> Columns {
    Columns {
        size: named.contains(&Column::Size),
        modified: named.contains(&Column::Modified),
    }
}

impl From<SortBy> for SortKey {
    fn from(by: SortBy) -> Self {
        match by {
            SortBy::Name => Self::Name,
            SortBy::Size => Self::Size,
            SortBy::Modified => Self::Modified,
        }
    }
}

/// `[mouse]`
#[derive(Clone, Debug, PartialEq)]
pub struct MouseSettings {
    /// Hide the pointer while typing text, until the mouse moves.
    pub hide_while_typing: bool,
}

impl Default for MouseSettings {
    fn default() -> Self {
        Self {
            hide_while_typing: true,
        }
    }
}

/// `[confirm]`: which changes to files ask before they are made. Making a
/// file or a folder asks its name, which is asking enough, so it is not here.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfirmSettings {
    /// Copying files in, by a paste or a drop: files are made.
    pub copy: bool,
    /// Moving files, by a paste of a cut or a drop.
    pub moves: bool,
    /// Renaming a file, once its new name is typed.
    pub rename: bool,
    /// Moving files to the trash.
    pub trash: bool,
    /// Deleting files for good.
    pub delete: bool,
    /// Writing back an archive whose contents were changed, once no pane is
    /// in it any more (see [`crate::archives`]); asked only when something
    /// in it did change.
    pub archive: bool,
}

impl Default for ConfirmSettings {
    /// Only what cannot be undone: deleting for good.
    fn default() -> Self {
        Self {
            copy: false,
            moves: false,
            rename: false,
            trash: false,
            delete: true,
            archive: false,
        }
    }
}

/// `[theme]`: every color the app draws with, as `0xRRGGBB`.
///
/// Written in the file as `"#rrggbb"`.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    // The terminal's defaults; a program can still set its own colors.
    pub background: u32,
    pub foreground: u32,
    pub cursor: u32,
    // The file pane.
    pub files_directory: u32,
    pub files_executable: u32,
    pub files_selection: u32,
    pub files_border: u32,
    pub files_text: u32,
    pub files_text_muted: u32,
    pub files_error: u32,
    // The chrome around the panes.
    pub pane_background: u32,
    pub pane_border: u32,
    pub title_background: u32,
    pub title_text: u32,
    pub button_text: u32,
    pub button_hover_background: u32,
    pub button_hover_text: u32,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            background: 0x101318,
            foreground: 0xd7dee9,
            cursor: 0x62a0ea,
            files_directory: 0x8ab4f8,
            files_executable: 0x9ece6a,
            files_selection: 0x1f2f46,
            files_border: 0x232a35,
            files_text: 0xd7dee9,
            files_text_muted: 0x7d8899,
            files_error: 0xe06c75,
            pane_background: 0x1b1b21,
            pane_border: 0x4a4a56,
            title_background: 0x26262e,
            title_text: 0xc8c8d2,
            button_text: 0x9a9aa5,
            button_hover_background: 0x3a3a44,
            button_hover_text: 0xe4e4ea,
        }
    }
}

/// The defaults, for a context that has no settings installed (a test).
static DEFAULT: LazyLock<Settings> = LazyLock::new(Settings::default);

/// termfiles' config directory: `$XDG_CONFIG_HOME/termfiles`, with
/// `~/.config` when that is unset (or not absolute, which the XDG spec says
/// to ignore). The config file and the layouts both live here.
pub fn config_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("termfiles"))
}

impl Settings {
    /// The settings in effect.
    pub fn get(cx: &App) -> &Settings {
        cx.try_global::<Settings>().unwrap_or(&DEFAULT)
    }

    /// Where the config file lives: `config.toml` in [`config_dir`].
    pub fn path() -> Option<PathBuf> {
        config_dir().map(|dir| dir.join("config.toml"))
    }

    /// Read the config file, reporting every problem with it. A missing file
    /// is the defaults, and no problem.
    pub fn load(path: &Path) -> (Settings, Vec<String>) {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let (settings, problems) = Self::parse(&text);
                let problems = problems
                    .into_iter()
                    .map(|problem| format!("{}: {problem}", path.display()))
                    .collect();
                (settings, problems)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                (Settings::default(), Vec::new())
            }
            Err(err) => (
                Settings::default(),
                vec![format!("{}: cannot read it: {err}", path.display())],
            ),
        }
    }

    /// Parse a config file's text, reporting every problem with it.
    pub fn parse(text: &str) -> (Settings, Vec<String>) {
        let mut problems = Vec::new();
        let table = match text.parse::<Table>() {
            Ok(table) => table,
            Err(err) => {
                problems.push(format!("not valid TOML, so none of it applies: {err}"));
                return (Settings::default(), problems);
            }
        };

        let mut settings = Settings::default();
        let mut file = Reader::new(None, Some(&table), &mut problems);

        if let Some(section) = file.section("terminal") {
            let mut terminal = Reader::new(Some("terminal"), Some(section), &mut *file.problems);
            let defaults = TerminalSettings::default();
            settings.terminal = TerminalSettings {
                shell: terminal.value("shell"),
                font_family: terminal
                    .value("font-family")
                    .unwrap_or(defaults.font_family),
                font_size: terminal.positive("font-size").unwrap_or(defaults.font_size),
                line_height: terminal
                    .positive("line-height")
                    .unwrap_or(defaults.line_height),
                cd_up_to_archive_dir: terminal
                    .value("cd-up-to-archive-dir")
                    .unwrap_or(defaults.cd_up_to_archive_dir),
            };
            terminal.finish();
        }

        if let Some(section) = file.section("files") {
            let mut files = Reader::new(Some("files"), Some(section), &mut *file.problems);
            settings.files = FilesSettings {
                opener: files
                    .value("opener")
                    .filter(|opener: &String| !opener.trim().is_empty())
                    .unwrap_or_else(|| FilesSettings::default().opener),
                vim_keys: files.value("vim-keys").unwrap_or(false),
                view: ViewOptions {
                    show_hidden: files.value("show-hidden").unwrap_or(false),
                    sort: Sort {
                        key: files
                            .value::<SortBy>("sort-by")
                            .map_or(SortKey::Name, SortKey::from),
                        reverse: files.value("sort-reverse").unwrap_or(false),
                    },
                    columns: files
                        .value::<Vec<Column>>("columns")
                        .map_or_else(Columns::default, |named| columns_of(&named)),
                },
            };
            files.finish();
        }

        if let Some(section) = file.section("mouse") {
            let mut mouse = Reader::new(Some("mouse"), Some(section), &mut *file.problems);
            settings.mouse = MouseSettings {
                hide_while_typing: mouse
                    .value("hide-while-typing")
                    .unwrap_or(MouseSettings::default().hide_while_typing),
            };
            mouse.finish();
        }

        if let Some(section) = file.section("confirm") {
            let mut confirm = Reader::new(Some("confirm"), Some(section), &mut *file.problems);
            let defaults = ConfirmSettings::default();
            settings.confirm = ConfirmSettings {
                copy: confirm.value("copy").unwrap_or(defaults.copy),
                moves: confirm.value("move").unwrap_or(defaults.moves),
                rename: confirm.value("rename").unwrap_or(defaults.rename),
                trash: confirm.value("trash").unwrap_or(defaults.trash),
                delete: confirm.value("delete").unwrap_or(defaults.delete),
                archive: confirm.value("archive").unwrap_or(defaults.archive),
            };
            confirm.finish();
        }

        if let Some(section) = file.section("theme") {
            let mut theme = Reader::new(Some("theme"), Some(section), &mut *file.problems);
            let t = &mut settings.theme;
            for (key, slot) in [
                ("background", &mut t.background),
                ("foreground", &mut t.foreground),
                ("cursor", &mut t.cursor),
                ("files-directory", &mut t.files_directory),
                ("files-executable", &mut t.files_executable),
                ("files-selection", &mut t.files_selection),
                ("files-border", &mut t.files_border),
                ("files-text", &mut t.files_text),
                ("files-text-muted", &mut t.files_text_muted),
                ("files-error", &mut t.files_error),
                ("pane-background", &mut t.pane_background),
                ("pane-border", &mut t.pane_border),
                ("title-background", &mut t.title_background),
                ("title-text", &mut t.title_text),
                ("button-text", &mut t.button_text),
                ("button-hover-background", &mut t.button_hover_background),
                ("button-hover-text", &mut t.button_hover_text),
            ] {
                if let Some(color) = theme.color(key) {
                    *slot = color;
                }
            }
            theme.finish();
        }

        settings.keymap = file.keymap("keymap");
        file.finish();
        (settings, problems)
    }
}

/// Takes one table apart, key by key, noting what it could not use.
struct Reader<'a, 'p> {
    /// The table's name for messages: `None` for the file's top level.
    name: Option<&'static str>,
    table: Option<&'a Table>,
    problems: &'p mut Vec<String>,
    /// The keys asked for, so whatever is left over can be reported.
    known: Vec<&'static str>,
}

impl<'a, 'p> Reader<'a, 'p> {
    fn new(
        name: Option<&'static str>,
        table: Option<&'a Table>,
        problems: &'p mut Vec<String>,
    ) -> Self {
        Self {
            name,
            table,
            problems,
            known: Vec::new(),
        }
    }

    /// `key` for messages: `font-size`, or `terminal.font-size` in a section.
    fn path(&self, key: &str) -> String {
        match self.name {
            Some(section) => format!("{section}.{key}"),
            None => key.to_string(),
        }
    }

    fn raw(&mut self, key: &'static str) -> Option<&'a Value> {
        self.known.push(key);
        self.table?.get(key)
    }

    fn value<T: DeserializeOwned>(&mut self, key: &'static str) -> Option<T> {
        let value = self.raw(key)?;
        match value.clone().try_into() {
            Ok(value) => Some(value),
            Err(err) => {
                let path = self.path(key);
                self.problems
                    .push(format!("`{path}` is ignored: {}", err.message()));
                None
            }
        }
    }

    /// A number above zero; an integer is taken as one too (`font-size = 14`).
    fn positive(&mut self, key: &'static str) -> Option<f32> {
        let value = self.raw(key)?;
        let number = match value {
            Value::Float(number) => *number as f32,
            Value::Integer(number) => *number as f32,
            _ => f32::NAN,
        };
        if number > 0.0 && number.is_finite() {
            Some(number)
        } else {
            let path = self.path(key);
            self.problems.push(format!(
                "`{path}` is ignored: expected a number above zero, got {value}"
            ));
            None
        }
    }

    /// A `"#rrggbb"` color.
    fn color(&mut self, key: &'static str) -> Option<u32> {
        let value = self.raw(key)?;
        let parsed = value.as_str().and_then(|text| {
            let hex = text.strip_prefix('#')?;
            (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()))
                .then(|| u32::from_str_radix(hex, 16).ok())
                .flatten()
        });
        if parsed.is_none() {
            let path = self.path(key);
            self.problems.push(format!(
                "`{path}` is ignored: expected a color like \"#1a2b3c\", got {value}"
            ));
        }
        parsed
    }

    /// A sub-table, or `None` with a problem noted if `key` is something else.
    fn section(&mut self, key: &'static str) -> Option<&'a Table> {
        let value = self.raw(key)?;
        match value.as_table() {
            Some(table) => Some(table),
            None => {
                self.problems
                    .push(format!("`{key}` is ignored: expected a [{key}] section"));
                None
            }
        }
    }

    /// `[[keymap]]` rows. A row missing a field, or with one that is not a
    /// string, is dropped; whether its action exists is the keymap's to say
    /// when it is installed.
    fn keymap(&mut self, key: &'static str) -> Vec<Binding> {
        let Some(value) = self.raw(key) else {
            return Vec::new();
        };
        let Some(rows) = value.as_array() else {
            self.problems.push(format!(
                "`{key}` is ignored: expected [[{key}]] rows, each with keys, action and context"
            ));
            return Vec::new();
        };
        let mut bindings = Vec::new();
        for (ix, row) in rows.iter().enumerate() {
            match self.keymap_row(row) {
                Ok(binding) => bindings.push(binding),
                Err(why) => self
                    .problems
                    .push(format!("keymap row {} is ignored: {why}", ix + 1)),
            }
        }
        bindings
    }

    /// One `[[keymap]]` row: `keys` and `context`, and one `action` (with its
    /// `args`) or `actions`, each a table of `action`, `args` and `context`.
    /// Keys it does not know are noted and left out; a row without what it
    /// needs is refused, saying why.
    fn keymap_row(&mut self, row: &Value) -> Result<Binding, String> {
        let table = row.as_table().ok_or("a row has to be a table")?;
        let text = |name: &str| table.get(name).and_then(Value::as_str).map(str::to_owned);
        let needs = "it needs `keys` and `context`, each a string, and `action` or `actions`";
        let (Some(keys), Some(context)) = (text("keys"), text("context")) else {
            return Err(needs.into());
        };
        let extra: Vec<&String> = table
            .keys()
            .filter(|name| {
                !matches!(
                    name.as_str(),
                    "keys" | "action" | "actions" | "context" | "args"
                )
            })
            .collect();
        if !extra.is_empty() {
            self.problems.push(format!(
                "keymap row `{keys}`: unknown keys ignored: {extra:?}"
            ));
        }
        let args = table.get("args").and_then(Value::as_table).cloned();
        let (action, steps) = match (text("action"), table.get("actions")) {
            (Some(action), None) => (action, Vec::new()),
            (None, Some(steps)) => {
                let steps = steps.as_array().ok_or("`actions` has to be a list")?;
                if steps.is_empty() {
                    return Err("`actions` is empty".into());
                }
                let steps = steps
                    .iter()
                    .enumerate()
                    .map(|(ix, step)| {
                        let field =
                            |name: &str| step.get(name).and_then(Value::as_str).map(str::to_owned);
                        Ok(StepRow {
                            action: field("action").ok_or_else(|| {
                                format!("`actions[{ix}]` needs an `action`, a string")
                            })?,
                            args: step.get("args").and_then(Value::as_table).cloned(),
                            context: field("context"),
                        })
                    })
                    .collect::<Result<_, String>>()?;
                (String::new(), steps)
            }
            _ => return Err(needs.into()),
        };
        Ok(Binding {
            keys: Cow::Owned(keys),
            action: Cow::Owned(action),
            context: Cow::Owned(context),
            args,
            steps,
        })
    }

    /// Report the keys nothing asked for: most likely typos.
    fn finish(self) {
        let Some(table) = self.table else {
            return;
        };
        for key in table.keys() {
            if !self.known.contains(&key.as_str()) {
                let path = self.path(key);
                self.problems
                    .push(format!("`{path}` is not a setting, so it is ignored"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Columns, Settings, Sort, SortKey, Theme};

    #[test]
    fn an_empty_file_is_the_defaults() {
        assert_eq!(Settings::parse(""), (Settings::default(), Vec::new()));
    }

    #[test]
    fn every_section_is_read() {
        let (settings, problems) = Settings::parse(
            r##"
            [terminal]
            shell = "/bin/fish"
            font-family = "JetBrains Mono"
            font-size = 14
            line-height = 1.2
            cd-up-to-archive-dir = true

            [files]
            opener = "handlr open"
            vim-keys = true
            show-hidden = true
            sort-by = "size"
            sort-reverse = true
            columns = ["modified"]

            [mouse]
            hide-while-typing = false

            [confirm]
            move = true
            delete = false

            [theme]
            background = "#000000"
            files-directory = "#ABCDEF"

            [[keymap]]
            keys = "ctrl-shift-x"
            action = "terminal::SelectAll"
            context = "Terminal"
            "##,
        );
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(settings.terminal.shell.as_deref(), Some("/bin/fish"));
        assert_eq!(settings.terminal.font_family, "JetBrains Mono");
        assert_eq!(settings.terminal.font_size, 14.0);
        assert_eq!(settings.terminal.line_height, 1.2);
        assert!(settings.terminal.cd_up_to_archive_dir);
        assert_eq!(settings.files.opener, "handlr open");
        assert!(settings.files.vim_keys);
        assert!(settings.files.view.show_hidden);
        assert_eq!(
            settings.files.view.sort,
            Sort {
                key: SortKey::Size,
                reverse: true
            }
        );
        assert_eq!(
            settings.files.view.columns,
            Columns {
                size: false,
                modified: true
            }
        );
        assert!(!settings.mouse.hide_while_typing);
        assert!(settings.confirm.moves && !settings.confirm.delete);
        assert!(!settings.confirm.copy, "a key left out keeps its default");
        assert_eq!(settings.theme.background, 0x000000);
        assert_eq!(settings.theme.files_directory, 0xabcdef);
        assert_eq!(
            settings.theme.foreground,
            Theme::default().foreground,
            "a color left out keeps its default"
        );
        assert_eq!(settings.keymap.len(), 1);
        assert_eq!(settings.keymap[0].action, "terminal::SelectAll");
    }

    /// One mistake costs one item: the rest of the file still applies.
    #[test]
    fn a_mistake_costs_only_its_own_item() {
        let (settings, problems) = Settings::parse(
            r##"
            [terminal]
            font-size = "big"
            font-famly = "typo"
            font-family = "Iosevka"

            [theme]
            background = "black"
            cursor = "#ff0000"

            [[keymap]]
            keys = "ctrl-q"
            action = "workspace::NewTerminal"

            [colours]
            x = 1
            "##,
        );
        assert_eq!(settings.terminal.font_family, "Iosevka");
        assert_eq!(
            settings.terminal.font_size, 13.0,
            "the bad value kept its default"
        );
        assert_eq!(settings.theme.background, Theme::default().background);
        assert_eq!(settings.theme.cursor, 0xff0000);
        assert!(settings.keymap.is_empty(), "the incomplete row is dropped");

        let mentions = |needle: &str| problems.iter().any(|problem| problem.contains(needle));
        assert!(mentions("terminal.font-size"), "{problems:#?}");
        assert!(mentions("terminal.font-famly"), "{problems:#?}");
        assert!(mentions("theme.background"), "{problems:#?}");
        assert!(mentions("keymap row 1"), "{problems:#?}");
        assert!(mentions("colours"), "{problems:#?}");
        assert_eq!(problems.len(), 5, "{problems:#?}");
    }

    /// A file that is not TOML at all applies nothing, and says so.
    #[test]
    fn a_file_that_is_not_toml_is_the_defaults() {
        let (settings, problems) = Settings::parse("[terminal\nfont-size = 14");
        assert_eq!(settings, Settings::default());
        assert_eq!(problems.len(), 1);
    }

    #[test]
    fn a_missing_file_is_the_defaults_and_no_problem() {
        let dir = std::env::temp_dir().join("termfiles-settings-test-missing");
        let (settings, problems) = Settings::load(&dir.join("config.toml"));
        assert_eq!(settings, Settings::default());
        assert!(problems.is_empty());
    }
}
