//! Reading the config file: item by item, so a mistake costs only the item
//! it is in, with every problem noted.

use std::borrow::Cow;

use serde::de::DeserializeOwned;
use toml::{Table, Value};

use termfiles_files_protocol::{Arrangement, Columns, Sort, SortKey, ViewOptions};

use crate::IsIcon;
use crate::keymap::{Binding, StepRow};

use super::*;

impl Settings {
    /// Parse a config file's text, reporting every problem with it, an
    /// icon checked by `is_icon`.
    pub fn parse(text: &str, is_icon: IsIcon) -> (Settings, Vec<String>) {
        let mut problems = Vec::new();
        let table = match text.parse::<Table>() {
            Ok(table) => table,
            Err(err) => {
                problems.push(format!("not valid TOML: {err}"));
                return (Settings::default(), problems);
            }
        };
        let mut file = Reader::new(None, Some(&table), &mut problems);
        let settings = Settings {
            font_family: file.read_section("font", |font| font.value("family")),
            terminal: file.read_section("terminal", terminal_settings),
            files: file.read_section("files", files_settings),
            mouse: file.read_section("mouse", mouse_settings),
            confirm: file.read_section("confirm", confirm_settings),
            name_taken: file.read_section("name-taken", name_taken_settings),
            bar: file.read_section("bar", |bar| bar_settings(bar, is_icon)),
            places: file.read_section("places", |places| places_settings(places, is_icon)),
            layouts: file.read_section("layouts", layout_settings),
            theme: file.read_section("theme", theme),
            keymap: file.keymap("keymap"),
        };
        file.finish();
        (settings, problems)
    }
}

/// `[terminal]`.
fn terminal_settings(terminal: &mut Reader) -> TerminalSettings {
    let defaults = TerminalSettings::default();
    TerminalSettings {
        shell: terminal.value("shell"),
        font: terminal.read_section("font", |font| {
            let defaults = FontSettings::default();
            FontSettings {
                family: font.value("family").unwrap_or(defaults.family),
                size: font.positive("size").unwrap_or(defaults.size),
                line_height: font.positive("line-height").unwrap_or(defaults.line_height),
            }
        }),
        cursor: terminal.read_section("cursor", |cursor| CursorSettings {
            shape: cursor
                .value::<CursorShapeName>("shape")
                .map_or_else(CursorShape::default, CursorShape::from),
            blink: cursor.value("blink").unwrap_or_default(),
        }),
        padding: terminal.sides("padding").unwrap_or_default(),
        cd_up_to_archive_dir: terminal.value("cd-up-to-archive-dir").unwrap_or_default(),
        scroll: terminal.value("scroll").unwrap_or_default(),
        blocks: terminal.value("blocks").unwrap_or(defaults.blocks),
        output_rows: terminal
            .value("output-rows")
            .unwrap_or(defaults.output_rows),
        trim_prompt: terminal
            .value("trim-prompt")
            .unwrap_or(defaults.trim_prompt),
    }
}

/// `[files]`.
fn files_settings(files: &mut Reader) -> FilesSettings {
    let vim_keys = files.value("vim-keys").unwrap_or(false);
    let empty_cursor = files.value("empty-cursor").unwrap_or(false);
    // vim's keys act on the entry under the cursor (`y`, `d`, `r`), which
    // an empty cursor would leave them without.
    if vim_keys && empty_cursor {
        files.problems.push(
            "`files.empty-cursor` cannot be on with `files.vim-keys`: vim's keys need a \
             cursor that is always on an entry"
                .to_string(),
        );
    }
    let arrangement = files
        .value::<ViewName>("view")
        .map_or(Arrangement::List, Arrangement::from);
    if vim_keys && arrangement == Arrangement::Grid {
        files.problems.push(
            "`files.view` cannot be \"grid\" with `files.vim-keys`: `h` and `l` go up and into \
             a directory, where a grid needs them to go sideways"
                .to_string(),
        );
    }
    let settings = FilesSettings {
        opener: files
            .value("opener")
            .filter(|opener: &String| !opener.trim().is_empty())
            .unwrap_or_else(|| FilesSettings::default().opener),
        vim_keys,
        empty_cursor: empty_cursor && !vim_keys,
        view: ViewOptions {
            arrangement,
            show_hidden: files.value("show-hidden").unwrap_or(false),
            sort: files.read_section("sort", |sort| Sort {
                key: sort
                    .value::<SortBy>("by")
                    .map_or(SortKey::Name, SortKey::from),
                reverse: sort.value("reverse").unwrap_or(false),
            }),
            columns: files
                .value::<Vec<Column>>("columns")
                .map_or_else(Columns::default, |named| columns_of(&named)),
            preview: files.value("preview-column").unwrap_or(false),
        },
    };
    FilesSettings {
        view: settings.allowed_view(settings.view),
        ..settings
    }
}

/// `[mouse]`.
fn mouse_settings(mouse: &mut Reader) -> MouseSettings {
    MouseSettings {
        hide_while_typing: mouse
            .value("hide-while-typing")
            .unwrap_or(MouseSettings::default().hide_while_typing),
    }
}

/// `[confirm]`.
fn confirm_settings(confirm: &mut Reader) -> ConfirmSettings {
    let defaults = ConfirmSettings::default();
    ConfirmSettings {
        copy: confirm.value("copy").unwrap_or(defaults.copy),
        moves: confirm.value("move").unwrap_or(defaults.moves),
        rename: confirm.value("rename").unwrap_or(defaults.rename),
        trash: confirm.value("trash").unwrap_or(defaults.trash),
        delete: confirm.value("delete").unwrap_or(defaults.delete),
        archive: confirm.value("archive").unwrap_or(defaults.archive),
    }
}

/// `[name-taken]`.
fn name_taken_settings(taken: &mut Reader) -> NameTakenSettings {
    let defaults = NameTakenSettings::default();
    let new_name = taken.value::<String>("new-name").and_then(|text| {
        crate::new_names::NamePattern::parse(&text)
            .map_err(|err| taken.problems.push(format!("`name-taken.new-name`: {err}")))
            .ok()
    });
    NameTakenSettings {
        then: taken.value("do").unwrap_or(defaults.then),
        new_name: new_name.unwrap_or(defaults.new_name),
    }
}

/// `[bar]`.
fn bar_settings(bar: &mut Reader, is_icon: IsIcon) -> BarSettings {
    let icon = bar.value::<String>("default-icon").filter(|icon| {
        crate::check_icon(icon, "bar.default-icon", is_icon)
            .map_err(|problem| bar.problems.push(problem))
            .is_ok()
    });
    BarSettings {
        default_icon: icon.unwrap_or_else(|| BarSettings::default().default_icon),
    }
}

/// `[places]`.
fn places_settings(places: &mut Reader, is_icon: IsIcon) -> PlacesSettings {
    PlacesSettings {
        dirs: places.places("dirs", is_icon),
    }
}

/// `[layouts]`.
fn layout_settings(layouts: &mut Reader) -> LayoutSettings {
    LayoutSettings {
        default: layouts.read_section("default", default_layouts),
    }
}

/// `[theme]`: each color or length given in place of the default one. The
/// colors of the whole window are its own keys; those of one part of it
/// are in that part's table (`[theme.terminal]`, or `terminal.background`
/// in `[theme]`, as Zed names them).
fn theme(theme: &mut Reader) -> Theme {
    let mut t = Theme::default();
    colors(theme, [("text", &mut t.text), ("accent", &mut t.accent)]);
    theme.read_section("terminal", |terminal| {
        colors(
            terminal,
            [
                ("background", &mut t.terminal_background),
                ("foreground", &mut t.terminal_foreground),
                ("cursor", &mut t.terminal_cursor),
            ],
        );
        terminal.read_section("selection", |selection| {
            colors(selection, [("color", &mut t.terminal_selection)]);
            if let Some(opacity) = selection.opacity("opacity") {
                t.terminal_selection_opacity = opacity;
            }
            if let Some(radius) = selection.length("radius") {
                t.terminal_selection_radius = radius;
            }
        });
        terminal.read_section("search", |search| {
            for (key, slot) in [
                ("match", &mut t.terminal_search_match),
                ("current", &mut t.terminal_search_current),
            ] {
                if let Some(color) = search.color_with_alpha(key) {
                    *slot = color;
                }
            }
        });
        terminal.read_section("command", |command| {
            for (key, slot) in [
                ("running", &mut t.terminal_command_running),
                ("succeeded", &mut t.terminal_command_succeeded),
                ("failed", &mut t.terminal_command_failed),
            ] {
                if let Some(color) = command.color_with_alpha(key) {
                    *slot = color;
                }
            }
            t.terminal_command_other = command.color_with_alpha("other");
        });
    });
    theme.read_section("files", |files| {
        colors(
            files,
            [
                ("directory", &mut t.files_directory),
                ("executable", &mut t.files_executable),
                ("selection", &mut t.files_selection),
                ("border", &mut t.files_border),
                ("text", &mut t.files_text),
                ("text-muted", &mut t.files_text_muted),
                ("error", &mut t.files_error),
            ],
        );
    });
    theme.read_section("pane", |pane| {
        colors(
            pane,
            [
                ("background", &mut t.pane_background),
                ("border", &mut t.pane_border),
                ("gap", &mut t.pane_gap),
            ],
        );
        for (key, slot) in [
            ("spacing", &mut t.pane_spacing),
            ("radius", &mut t.pane_radius),
        ] {
            if let Some(length) = pane.length(key) {
                *slot = length;
            }
        }
        if let Some(on) = pane.value("divider") {
            t.pane_divider = on;
        }
    });
    theme.read_section("title", |title| {
        colors(
            title,
            [
                ("background", &mut t.title_background),
                ("text", &mut t.title_text),
            ],
        );
        if let Some(on) = title.value("hide-alone") {
            t.title_hide_alone = on;
        }
        if let Some(on) = title.value("new-tab-button") {
            t.title_new_tab_button = on;
        }
    });
    theme.read_section("button", |button| {
        colors(button, [("text", &mut t.button_text)]);
        button.read_section("hover", |hover| {
            colors(
                hover,
                [
                    ("background", &mut t.button_hover_background),
                    ("text", &mut t.button_hover_text),
                ],
            );
        });
    });
    t
}

/// Each color of `slots` that `table` gives, in place of the one there.
fn colors<const N: usize>(table: &mut Reader, slots: [(&'static str, &mut u32); N]) {
    for (key, slot) in slots {
        if let Some(color) = table.color(key) {
            *slot = color;
        }
    }
}

/// The number after the `#` of `text`, if it is of `count` hexadecimal digits.
fn hex_digits(text: &str, count: usize) -> Option<u32> {
    let hex = text.strip_prefix('#')?;
    let is_hex = hex.len() == count && hex.chars().all(|c| c.is_ascii_hexdigit());
    is_hex.then(|| u32::from_str_radix(hex, 16).ok()).flatten()
}

/// `[layouts.default]`: the layout each way of starting opens.
fn default_layouts(default: &mut Reader) -> DefaultLayouts {
    DefaultLayouts {
        start: default.layout("start"),
        pick: default.read_section("pick", |pick| PickLayouts {
            any: pick.layout("any"),
            multiple: pick.layout("multiple"),
            directory: pick.layout("directory"),
            multiple_directory: pick.layout("multiple-directory"),
            save: pick.layout("save"),
        }),
    }
}

/// One of `[places]`'s `dirs`, at `at`.
fn place(row: &Value, at: &str, is_icon: IsIcon) -> Result<PlaceSetting, String> {
    let text = |value: Option<&Value>, key: &str| -> Result<Option<String>, String> {
        match value {
            None => Ok(None),
            Some(Value::String(text)) if !text.trim().is_empty() => Ok(Some(text.clone())),
            Some(_) => Err(format!("`{at}{key}`: expected text, not empty")),
        }
    };
    if let Value::String(_) = row {
        let path = text(Some(row), "")?.unwrap_or_default();
        return Ok(PlaceSetting {
            path,
            name: None,
            icon: None,
        });
    }
    let Some(table) = row.as_table() else {
        return Err(format!(
            "`{at}`: expected a path, or {{ path = ..., name = ..., icon = ... }}"
        ));
    };
    if let Some(key) = table
        .keys()
        .find(|key| !matches!(key.as_str(), "path" | "name" | "icon"))
    {
        return Err(format!(
            "`{at}.{key}` is not a setting: a place has `path`, `name` and `icon`"
        ));
    }
    let Some(path) = text(table.get("path"), ".path")? else {
        return Err(format!("`{at}` has no `path`"));
    };
    let icon = text(table.get("icon"), ".icon")?;
    if let Some(icon) = &icon {
        crate::check_icon(icon, &format!("{at}.icon"), is_icon)?;
    }
    Ok(PlaceSetting {
        path,
        name: text(table.get("name"), ".name")?,
        icon,
    })
}

/// Reads one table, key by key, noting what it could not use.
struct Reader<'a, 'p> {
    /// The table's name for messages, as `layouts.default`: `None` for the
    /// file's top level.
    name: Option<String>,
    table: Option<&'a Table>,
    problems: &'p mut Vec<String>,
    /// The keys asked for, so whatever is left over can be reported.
    known: Vec<&'static str>,
}

impl<'a, 'p> Reader<'a, 'p> {
    fn new(name: Option<String>, table: Option<&'a Table>, problems: &'p mut Vec<String>) -> Self {
        Self {
            name,
            table,
            problems,
            known: Vec::new(),
        }
    }

    /// `key` for messages: `size`, or `terminal.font.size` in a section.
    fn path(&self, key: &str) -> String {
        match &self.name {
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

    /// A number above zero; an integer is taken as one too (`size = 14`).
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

    /// Lengths in pixels for the four sides, top, right, bottom and left
    /// (`padding = [4, 8, 4, 8]`), or one for them all (`padding = 8`).
    fn sides(&mut self, key: &'static str) -> Option<[f32; 4]> {
        let value = self.raw(key)?;
        let length = |value: &Value| {
            let number = match value {
                Value::Float(number) => *number as f32,
                Value::Integer(number) => *number as f32,
                _ => return None,
            };
            (number >= 0.0 && number.is_finite()).then_some(number)
        };
        let sides = match value {
            Value::Array(sides) => sides
                .iter()
                .map(length)
                .collect::<Option<Vec<_>>>()
                .and_then(|sides| sides.try_into().ok()),
            value => length(value).map(|all| [all; 4]),
        };
        if sides.is_none() {
            let path = self.path(key);
            self.problems.push(format!(
                "`{path}`: expected a number, zero or more, or four of them \
                 ([top, right, bottom, left]), got {value}"
            ));
        }
        sides
    }

    /// A layout's name, or a path to one.
    fn layout(&mut self, key: &'static str) -> Option<String> {
        let name = self.value::<String>(key)?;
        if name.trim().is_empty() {
            let path = self.path(key);
            self.problems.push(format!(
                "`{path}` is empty: it is a layout's name, or a path to a layout file"
            ));
            return None;
        }
        Some(name)
    }

    /// A list of places: each a path, or a table of `path`, `name` and
    /// `icon`. One that is neither is left out, with a problem noted.
    fn places(&mut self, key: &'static str, is_icon: IsIcon) -> Option<Vec<PlaceSetting>> {
        let value = self.raw(key)?;
        let path = self.path(key);
        let Some(rows) = value.as_array() else {
            self.problems.push(format!(
                "`{path}`: expected a list of folders, each a path or {{ path = ..., name = ..., icon = ... }}"
            ));
            return None;
        };
        let mut places = Vec::new();
        for (ix, row) in rows.iter().enumerate() {
            match place(row, &format!("{path}[{ix}]"), is_icon) {
                Ok(place) => places.push(place),
                Err(problem) => self.problems.push(problem),
            }
        }
        Some(places)
    }

    /// How opaque something is, 1 hiding what is under it. Not 0, which
    /// would leave nothing to see.
    fn opacity(&mut self, key: &'static str) -> Option<f32> {
        let value = self.raw(key)?;
        let number = match value {
            Value::Float(number) => *number as f32,
            Value::Integer(number) => *number as f32,
            _ => f32::NAN,
        };
        if number > 0.0 && number <= 1.0 {
            Some(number)
        } else {
            let path = self.path(key);
            self.problems.push(format!(
                "`{path}`: expected a number above 0, up to 1, got {value}"
            ));
            None
        }
    }

    /// A `"#rrggbb"` color.
    fn color(&mut self, key: &'static str) -> Option<u32> {
        let value = self.raw(key)?;
        let parsed = value.as_str().and_then(|text| hex_digits(text, 6));
        if parsed.is_none() {
            let path = self.path(key);
            self.problems.push(format!(
                "`{path}`: expected a color like \"#1a2b3c\", got {value}"
            ));
        }
        parsed
    }

    /// A `"#rrggbbaa"` color, or a `"#rrggbb"` one, which is opaque.
    fn color_with_alpha(&mut self, key: &'static str) -> Option<u32> {
        let value = self.raw(key)?;
        let parsed = value.as_str().and_then(|text| {
            let opaque = || Some(hex_digits(text, 6)? << 8 | 0xff);
            hex_digits(text, 8).or_else(opaque)
        });
        if parsed.is_none() {
            let path = self.path(key);
            self.problems.push(format!(
                "`{path}`: expected a color like \"#1a2b3c\", or \"#1a2b3c80\" with \
                 how opaque it is, got {value}"
            ));
        }
        parsed
    }

    /// A sub-table, or `None` with a problem noted if `key` is something else.
    /// The section `key`, read by `read`, every key it leaves unread
    /// reported; the defaults when there is none, or it is not a table.
    fn read_section<T: Default>(
        &mut self,
        key: &'static str,
        read: impl FnOnce(&mut Reader) -> T,
    ) -> T {
        let Some(table) = self.section(key) else {
            return T::default();
        };
        let name = self.path(key);
        let mut section = Reader::new(Some(name), Some(table), &mut *self.problems);
        let read = read(&mut section);
        section.finish();
        read
    }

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
