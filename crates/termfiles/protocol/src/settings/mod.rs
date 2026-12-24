//! The user's settings: `$XDG_CONFIG_HOME/termfiles/config.toml`.
//!
//! One TOML file, one section per place a setting acts — the same split as
//! the action namespaces:
//!
//! ```toml
//! [font]
//! family = "IBM Plex Sans JP"
//!
//! [terminal]
//! shell = "/run/current-system/sw/bin/fish"
//! cd-up-to-archive-dir = true
//! scroll = "rows"
//!
//! [terminal.font]
//! family = "JetBrains Mono"
//! size = 14
//!
//! [terminal.cursor]
//! shape = "bar"
//! blink = 500
//!
//! [files]
//! opener = "handlr open"
//! vim-keys = true
//! view = "grid"
//! show-hidden = true
//! columns = ["size"]
//!
//! [files.sort]
//! by = "modified"
//!
//! [mouse]
//! hide-while-typing = true
//!
//! [confirm]
//! trash = true
//! archive = true
//!
//! [name-taken]
//! do = "rename"
//! new-name = "{name}_{number}{extension}"
//!
//! [bar]
//! default-icon = "square-terminal"
//!
//! [places]
//! dirs = ["~", "~/Downloads", { path = "~/src", name = "Code", icon = "code" }]
//!
//! [layouts.default]
//! start = "work"
//!
//! [layouts.default.pick]
//! any = "~/layouts/picker.toml"
//! save = "saving"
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
//! Everything is optional; a missing file is the defaults. Reading notes
//! every problem, item by item (an unknown key, a value of the wrong type, a
//! color that does not parse), keeping the default for that item; termfiles
//! then refuses to start with any problem at all (see `main`), so the
//! defaults kept are only ever seen by a test.
//!
//! The types are here; `reading` parses the file's text into them. The
//! core reads the file, and the UI keeps the settings in a gpui global,
//! read where they are used, so a later reload only has to replace the
//! global and repaint.

mod reading;
#[cfg(test)]
mod tests;

use termfiles_files_protocol::{Arrangement, Columns, SortKey, ViewOptions};
use termfiles_terminal_protocol::CursorShape;

use crate::keymap::Binding;

/// Everything the config file can set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    /// `family`, in `[font]`: what everything but a terminal is written in.
    /// `None` is the first gpui finds of the few it knows.
    pub font_family: Option<String>,
    pub terminal: TerminalSettings,
    pub files: FilesSettings,
    pub mouse: MouseSettings,
    pub confirm: ConfirmSettings,
    pub name_taken: NameTakenSettings,
    pub bar: BarSettings,
    pub places: PlacesSettings,
    pub layouts: LayoutSettings,
    pub theme: Theme,
    /// Bindings laid over the built-in keymap; a row here wins over a
    /// built-in one on the same keys in the same context.
    pub keymap: Vec<Binding>,
}

/// `[terminal]`
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalSettings {
    /// The program a new terminal runs. `None` is nushell (`nu`), not `$SHELL`.
    pub shell: Option<String>,
    pub font: FontSettings,
    pub cursor: CursorSettings,
    /// Pixels of the terminal's background around its text: top, right,
    /// bottom, left. One number, written alone, is all four.
    pub padding: [f32; 4],
    /// Set, `cd ..` at the top of an archive goes on to where the archive
    /// is; unset, it stays in the directory the mounts are in, where it
    /// lands (see [`crate::archives`]).
    pub cd_up_to_archive_dir: bool,
    /// How the wheel and a touchpad move through the scrollback.
    pub scroll: Scrolling,
    /// Show each command as a block in a frame of its own, where the shell
    /// marks its prompts.
    pub blocks: bool,
    /// `output-rows`: the most rows of a command's output shown, in a block;
    /// a taller one scrolls on its own. 0 shows all of any.
    pub output_rows: u16,
    /// Leave out the empty rows at the edges of a prompt, in a block.
    pub trim_prompt: bool,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            shell: None,
            font: FontSettings::default(),
            cursor: CursorSettings::default(),
            padding: [0.0; 4],
            cd_up_to_archive_dir: false,
            scroll: Scrolling::default(),
            blocks: true,
            output_rows: 20,
            trim_prompt: true,
        }
    }
}

/// `scroll`, in `[terminal]`: `"smooth"` or `"rows"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scrolling {
    /// Pixel by pixel; a row scrolled partly into view is drawn partly, and
    /// a wheel notch or a jump to a prompt glides there.
    #[default]
    Smooth,
    /// One row at a time, jumping there.
    Rows,
}

/// `[terminal.font]`
#[derive(Clone, Debug, PartialEq)]
pub struct FontSettings {
    pub family: String,
    /// In pixels.
    pub size: f32,
    /// A multiple of the font's own line height.
    pub line_height: f32,
}

impl Default for FontSettings {
    fn default() -> Self {
        Self {
            // A Nerd Font with CJK coverage; gpui's fallback stack covers the
            // rest.
            family: "Maple Mono NF CN".into(),
            size: 13.0,
            line_height: 1.4,
        }
    }
}

/// `[terminal.cursor]`: the cursor until a program asks for another.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CursorSettings {
    /// `"block"`, `"bar"` or `"underline"`.
    pub shape: CursorShape,
    /// How long, in milliseconds, the cursor of the pane with focus is
    /// shown and then hidden, by turns. 0 is no blinking at all, though a
    /// program asks for it.
    pub blink: u32,
}

/// `shape`, in `[terminal.cursor]`, as written: `"block"`, `"bar"` or
/// `"underline"`.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum CursorShapeName {
    Block,
    Bar,
    Underline,
}

impl From<CursorShapeName> for CursorShape {
    fn from(name: CursorShapeName) -> Self {
        match name {
            CursorShapeName::Block => Self::Block,
            CursorShapeName::Bar => Self::Bar,
            CursorShapeName::Underline => Self::Underline,
        }
    }
}

/// `[files]`
#[derive(Clone, Debug, PartialEq)]
pub struct FilesSettings {
    /// The program a file is opened with, given its path, or a link in a
    /// terminal, given its address: the desktop's application for it, by
    /// default (see `termfiles_core::opener`). Split
    /// on spaces, so it can carry arguments (`handlr open`).
    pub opener: String,
    /// Move about a file pane with vim's keys, as yazi does: `j`, `k`, `h`,
    /// `l`, `gg`, `G` and the rest (see `crate::keymap`). Characters typed
    /// then are commands, so the search bar is `/`, not any character.
    pub vim_keys: bool,
    /// Let a file pane's cursor be on no entry (`empty-cursor`): it starts
    /// on none, in a directory just shown, until a click or a key puts it
    /// on one, and a click on no row or Escape takes it off again. Not with
    /// `vim_keys`, which a config file is refused for.
    pub empty_cursor: bool,
    /// How a new file pane shows its rows: as a list, a grid or columns (`view`; a
    /// grid not with `vim_keys`, see [`Self::allows_grid`]), whether names
    /// starting with `.` are among them (`show-hidden`), their order (`by` and
    /// `reverse` in `[files.sort]`), the columns beside the name (`columns`, a list of
    /// `"size"` and `"modified"`) and, in columns, whether the file under the
    /// cursor is previewed (`preview-column`). A layout's file pane may say otherwise.
    pub view: ViewOptions,
}

impl FilesSettings {
    /// Whether a file pane can show a grid. Not with vim's keys: `h` and `l`
    /// go up and into a directory, where a grid needs them to go sideways.
    pub fn allows_grid(&self) -> bool {
        !self.vim_keys
    }

    /// `view` as a file pane can show it: a grid, as a list where none is
    /// allowed.
    pub fn allowed_view(&self, view: ViewOptions) -> ViewOptions {
        if view.arrangement != Arrangement::Grid || self.allows_grid() {
            return view;
        }
        ViewOptions {
            arrangement: Arrangement::List,
            ..view
        }
    }
}

impl Default for FilesSettings {
    fn default() -> Self {
        Self {
            opener: crate::OPENER.into(),
            vim_keys: false,
            empty_cursor: false,
            view: ViewOptions::default(),
        }
    }
}

/// `view`, in `[files]` or a layout's file pane, as written: `"list"`,
/// `"grid"` or `"columns"`.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ViewName {
    List,
    Grid,
    Columns,
}

impl From<ViewName> for Arrangement {
    fn from(name: ViewName) -> Self {
        match name {
            ViewName::List => Self::List,
            ViewName::Grid => Self::Grid,
            ViewName::Columns => Self::Columns,
        }
    }
}

/// `by`, in `[files.sort]` or the `sort` of a layout's file pane, as written: `"name"`,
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
    /// Deleting files permanently.
    pub delete: bool,
    /// Writing back an archive whose contents were changed, once no pane is
    /// in it any more (see [`crate::archives`]); asked only when something
    /// in it did change.
    pub archive: bool,
}

impl Default for ConfirmSettings {
    /// Only what cannot be undone: deleting permanently.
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

/// `[name-taken]`: what a change to files does when the name it would
/// give is already in the folder: a copy or a move (a paste or a drop), a
/// rename, making a file, compressing and extracting. Nothing is ever
/// written over unasked.
#[derive(Clone, Debug, PartialEq)]
pub struct NameTakenSettings {
    /// `do`.
    pub then: WhenTaken,
    /// `new-name`: the name [`WhenTaken::Rename`] gives, and
    /// [`WhenTaken::Ask`] offers (see [`crate::new_names`]).
    pub new_name: crate::new_names::NamePattern,
}

impl Default for NameTakenSettings {
    fn default() -> Self {
        Self {
            then: WhenTaken::Ask,
            new_name: crate::new_names::NamePattern::default(),
        }
    }
}

/// `[name-taken]`'s `do`, as written: `"ask"`, `"rename"`, `"skip"` or
/// `"refuse"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WhenTaken {
    /// Ask, offering the name `new-name` gives, which can be changed; or
    /// to put the one there in the trash and take its place, or to leave
    /// this one out. Several can be answered at once.
    Ask,
    /// Give the name `new-name` gives, unasked.
    Rename,
    /// Leave out what would land on a taken name, and do the rest.
    Skip,
    /// Do nothing at all, and say why.
    Refuse,
}

/// `[bar]`: the bar along the window's bottom (see `panels::bar`).
#[derive(Clone, Debug, PartialEq)]
pub struct BarSettings {
    /// `default-icon`: the Lucide icon a group is given when it is dropped
    /// on the bar, until its button's menu changes it.
    pub default_icon: String,
}

impl Default for BarSettings {
    fn default() -> Self {
        Self {
            default_icon: "app-window".into(),
        }
    }
}

/// `[places]`: the folders a places pane lists (see `panels::places`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlacesSettings {
    /// `dirs`, in order. `None` lists the usual ones: the home folder, those
    /// of the desktop's own folders (Downloads, Documents, ...) that exist,
    /// and `/`.
    pub dirs: Option<Vec<PlaceSetting>>,
}

/// One of `dirs` in `[places]`: a path (`"~/src"`), or a table of `path`
/// with a `name` and an `icon` to show it by.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceSetting {
    /// As written: `~` is the home folder.
    pub path: String,
    /// What it is shown as; by default, its folder's name.
    pub name: Option<String>,
    /// A Lucide icon; by default, a folder.
    pub icon: Option<String>,
}

/// `[layouts]`: what is set of layouts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutSettings {
    /// `[layouts.default]`
    pub default: DefaultLayouts,
}

/// `[layouts.default]`: the layout each way of starting opens when
/// `--layout` names none, as a layout's name or a path to a layout file
/// (as `--layout` takes). `None` is what termfiles opens of itself: `default.toml` or the
/// built-in layout to start, a file pane of its own to pick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DefaultLayouts {
    /// `start`: `termfiles` on its own.
    pub start: Option<String>,
    /// `[layouts.default.pick]`
    pub pick: PickLayouts,
}

/// `[layouts.default.pick]`: the layout each kind of `termfiles pick` opens.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PickLayouts {
    /// `any`: every kind the keys below leave out.
    pub any: Option<String>,
    /// `multiple`: `pick --multiple`, files.
    pub multiple: Option<String>,
    /// `directory`: `pick --directory`, a folder.
    pub directory: Option<String>,
    /// `multiple-directory`: `pick --multiple --directory`.
    pub multiple_directory: Option<String>,
    /// `save`: `pick --save`.
    pub save: Option<String>,
}

impl PickLayouts {
    /// The layout for a pick, and the key that named it: the one for its
    /// kind, else `any`; `None` with neither set.
    pub fn for_kind(
        &self,
        multiple: bool,
        directory: bool,
        save: bool,
    ) -> Option<(&'static str, &str)> {
        let (key, kind) = match (save, multiple, directory) {
            (true, _, _) => ("save", &self.save),
            (false, true, true) => ("multiple-directory", &self.multiple_directory),
            (false, false, true) => ("directory", &self.directory),
            (false, true, false) => ("multiple", &self.multiple),
            (false, false, false) => ("any", &self.any),
        };
        match (kind, &self.any) {
            (Some(name), _) => Some((key, name)),
            (None, Some(name)) => Some(("any", name)),
            (None, None) => None,
        }
    }
}

/// `[theme]`: every color the app draws with, as `0xRRGGBB`, and the shape
/// of the panes. The window's own colors are `[theme]`'s keys; each part's
/// are in its table (`[theme.terminal]`, `[theme.files]`, `[theme.pane]`,
/// `[theme.title]`, `[theme.button]`), the fields named for it.
///
/// Written in the file as `"#rrggbb"`, and kept so; one said to have an alpha
/// may be written as `"#rrggbbaa"`, and is kept as that.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// Text drawn over the window rather than in a pane: the palette,
    /// notices, dialogs.
    pub text: u32,
    /// What is picked out: the groups chosen while editing, the controls
    /// acting on them, a folder's icon in a preview.
    pub accent: u32,
    // The terminal's defaults; a program can still set its own colors.
    pub terminal_background: u32,
    pub terminal_foreground: u32,
    pub terminal_cursor: u32,
    /// What is drawn over selected text, under its letters: this color, as
    /// opaque as `terminal_selection_opacity` (above 0, to 1) says.
    pub terminal_selection: u32,
    pub terminal_selection_opacity: f32,
    /// Its corners, in pixels.
    pub terminal_selection_radius: f32,
    /// What is drawn under what a search has found, and under the match gone
    /// to. Each has an alpha.
    pub terminal_search_match: u32,
    pub terminal_search_current: u32,
    /// The frame around a command in a block, and what is written in its
    /// bottom edge, while the command runs and once it has succeeded or
    /// failed. Each has an alpha, which is the frame's alone.
    pub terminal_command_running: u32,
    pub terminal_command_succeeded: u32,
    pub terminal_command_failed: u32,
    /// The same of every other block: a prompt no command was run at yet, a
    /// command only just started, one the shell did not say the end of.
    /// `None` for the terminal's foreground, faintly.
    pub terminal_command_other: Option<u32>,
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
    pub pane_gap: u32,
    // The panes' shape, in pixels.
    /// The distance between two docked panes, and from them to the window's edge.
    pub pane_spacing: f32,
    /// The corners of a pane, a floating pane and a dialog.
    pub pane_radius: f32,
    /// A line between two docked panes, in `pane-border`.
    pub pane_divider: bool,
    pub title_background: u32,
    pub title_text: u32,
    /// No title bar over a group that shows one pane.
    pub title_hide_alone: bool,
    /// The `+` after a group's tabs, or a lone pane's title.
    pub title_new_tab_button: bool,
    pub button_text: u32,
    pub button_hover_background: u32,
    pub button_hover_text: u32,
}

impl Theme {
    /// What each docked pane keeps around itself: half the spacing, so two
    /// sit a whole spacing apart.
    pub fn card_gap(&self) -> f32 {
        self.pane_spacing / 2.0
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            text: 0xe8e8e8,
            accent: 0x7cb0ff,
            terminal_background: 0x000000,
            terminal_foreground: 0xe8e8e8,
            terminal_cursor: 0x7cb0ff,
            terminal_selection: 0x7cb0ff,
            terminal_selection_opacity: 0.3,
            terminal_selection_radius: 4.0,
            terminal_search_match: 0xedb21d4d,
            terminal_search_current: 0xf2701ab3,
            terminal_command_running: 0xedb21d99,
            terminal_command_succeeded: 0x43b26259,
            terminal_command_failed: 0xd94e4e59,
            terminal_command_other: None,
            files_directory: 0x7cb0ff,
            files_executable: 0x7ee0a1,
            files_selection: 0x1f1f1f,
            files_border: 0x3a3a3a,
            files_text: 0xe8e8e8,
            files_text_muted: 0x808080,
            files_error: 0xff6b7a,
            pane_background: 0x000000,
            pane_border: 0x262626,
            pane_gap: 0x121212,
            pane_spacing: 6.0,
            pane_radius: 10.0,
            pane_divider: false,
            title_background: 0x000000,
            title_text: 0xbdbdbd,
            title_hide_alone: false,
            title_new_tab_button: true,
            button_text: 0x707070,
            button_hover_background: 0x1c1c1c,
            button_hover_text: 0xffffff,
        }
    }
}
