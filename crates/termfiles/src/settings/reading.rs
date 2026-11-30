//! Reading the config file: item by item, so a mistake costs only the item
//! it is in, with every problem noted.

use std::borrow::Cow;

use serde::de::DeserializeOwned;
use toml::{Table, Value};

use termfiles_files::{Columns, Sort, SortKey, ViewOptions};

use crate::keymap::{Binding, StepRow};

use super::*;

impl Settings {
    /// Parse a config file's text, reporting every problem with it.
    pub fn parse(text: &str) -> (Settings, Vec<String>) {
        let mut problems = Vec::new();
        let table = match text.parse::<Table>() {
            Ok(table) => table,
            Err(err) => {
                problems.push(format!("not valid TOML: {err}"));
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

        if let Some(section) = file.section("name-taken") {
            let mut taken = Reader::new(Some("name-taken"), Some(section), &mut *file.problems);
            let defaults = NameTakenSettings::default();
            let new_name = taken.value::<String>("new-name").and_then(|text| {
                crate::new_names::NamePattern::parse(&text)
                    .map_err(|err| taken.problems.push(format!("`name-taken.new-name`: {err}")))
                    .ok()
            });
            settings.name_taken = NameTakenSettings {
                then: taken.value("do").unwrap_or(defaults.then),
                new_name: new_name.unwrap_or(defaults.new_name),
            };
            taken.finish();
        }

        if let Some(section) = file.section("bar") {
            let mut bar = Reader::new(Some("bar"), Some(section), &mut *file.problems);
            let icon = bar.value::<String>("default-icon").filter(|icon| {
                let known = crate::panels::is_icon(icon);
                if !known {
                    bar.problems.push(format!(
                        "`bar.default-icon`: {icon:?} is not one of Lucide's icons (lucide.dev/icons names them, as \"square-terminal\")"
                    ));
                }
                known
            });
            settings.bar = BarSettings {
                default_icon: icon.unwrap_or_else(|| BarSettings::default().default_icon),
            };
            bar.finish();
        }

        if let Some(section) = file.section("layouts") {
            let mut layouts = Reader::new(Some("layouts"), Some(section), &mut *file.problems);
            if let Some(section) = layouts.section("default") {
                let mut default = Reader::new(
                    Some("layouts.default"),
                    Some(section),
                    &mut *layouts.problems,
                );
                settings.layouts.default = default_layouts(&mut default);
                default.finish();
            }
            layouts.finish();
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
                ("pane-gap", &mut t.pane_gap),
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
            for (key, slot) in [
                ("pane-spacing", &mut t.pane_spacing),
                ("pane-radius", &mut t.pane_radius),
            ] {
                if let Some(length) = theme.length(key) {
                    *slot = length;
                }
            }
            if let Some(on) = theme.value("pane-divider") {
                t.pane_divider = on;
            }
            theme.finish();
        }

        settings.keymap = file.keymap("keymap");
        file.finish();
        (settings, problems)
    }
}

/// `[layouts.default]`: the layout each way of starting opens.
fn default_layouts(default: &mut Reader) -> DefaultLayouts {
    let mut layout = |key: &'static str| {
        default.value::<String>(key).filter(|name| {
            let given = !name.trim().is_empty();
            if !given {
                let path = default.path(key);
                default.problems.push(format!(
                    "`{path}` is empty: it is a layout's name, or a path to a layout file"
                ));
            }
            given
        })
    };
    DefaultLayouts {
        start: layout("start"),
        pick: layout("pick"),
        pick_multiple: layout("pick-multiple"),
        pick_directory: layout("pick-directory"),
        pick_multiple_directory: layout("pick-multiple-directory"),
        pick_save: layout("pick-save"),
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
                self.problems.push(format!("`{path}`: {}", err.message()));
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
                "`{path}`: expected a number above zero, got {value}"
            ));
            None
        }
    }

    /// A length in pixels: zero or more (`pane-spacing = 0` is no space).
    fn length(&mut self, key: &'static str) -> Option<f32> {
        let value = self.raw(key)?;
        let number = match value {
            Value::Float(number) => *number as f32,
            Value::Integer(number) => *number as f32,
            _ => f32::NAN,
        };
        if number >= 0.0 && number.is_finite() {
            Some(number)
        } else {
            let path = self.path(key);
            self.problems.push(format!(
                "`{path}`: expected a number, zero or more, got {value}"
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
                "`{path}`: expected a color like \"#1a2b3c\", got {value}"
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
                let path = self.path(key);
                self.problems
                    .push(format!("`{path}`: expected a [{path}] section"));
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
                "`{key}`: expected [[{key}]] rows, each with keys, action and context"
            ));
            return Vec::new();
        };
        let mut bindings = Vec::new();
        for (ix, row) in rows.iter().enumerate() {
            match self.keymap_row(row) {
                Ok(binding) => bindings.push(binding),
                Err(why) => self.problems.push(format!("keymap row {}: {why}", ix + 1)),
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
            self.problems
                .push(format!("keymap row `{keys}`: unknown keys {extra:?}"));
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
                self.problems.push(format!("`{path}` is not a setting"));
            }
        }
    }
}
