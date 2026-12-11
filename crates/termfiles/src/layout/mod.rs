//! Named layouts: which panes a window starts with, and how they are arranged.
//!
//! A layout is a TOML file in `$XDG_CONFIG_HOME/termfiles/layouts/`, chosen
//! by name at startup (`termfiles --layout <name>`):
//!
//! ```toml
//! version = 1
//! app-id = "termfiles-terminal"            # default "termfiles"
//! window = { width = "70%", height = 760 }  # pixels, or a share of the screen
//!
//! [root]
//! split = "horizontal"                      # side by side; "vertical" stacks
//! children = [
//!   { size = "30%", tabs = [{ files = { dir = "~/src", link = "src" } }] },
//!   { tabs = [{ terminal = { dir = "~/src", shell = "/bin/bash", link = "src" } }] },
//! ]
//! ```
//!
//! A node is either a split (`split` and `children`) or a tab group (`tabs`).
//! A split's child may have a `size`: pixels, or a percentage of that split.
//! Children without one share what is left. A pane may have a `link`: the
//! panes with the same name are linked, following each other's directory.
//! A pane may have a `name`, `attached-to` names the panes it closes with, and
//! `feeds` what it feeds which panes: `{ dir = [..] }` its directory, which
//! they follow, `{ cursor = [..] }` the entry under its cursor, which
//! previews show, either with `only = "last-focused"` to feed only the one
//! of them focused last. A file pane may say how it shows its rows, with the keys
//! `[files]` has for a new pane (`show-hidden`, `sort-by`, `sort-reverse`,
//! `columns`); those it leaves out are as `[files]` says.
//!
//! The format is termfiles' own, not the dock's serialized state: it is meant
//! to be written by hand, and it must keep reading the same when the dock's
//! internals change. Unlike the config file, a layout is checked strictly —
//! it was asked for by name, so starting with something else would be a
//! surprise — and any mistake is an error naming where it is.
//!
//! This module is the layout itself, as the rest of termfiles builds from it;
//! [`read`] turns the TOML into one and checks it, [`files`] finds, lists
//! and writes layout files, and [`serialize`] writes what is on screen back
//! into one.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use termfiles_files::{Columns, SortKey, ViewOptions, expand_user_path, home_dir};

use crate::keymap::Binding;
use crate::settings;

/// The one format version this build reads.
const VERSION: u32 = 1;

/// The layout used when none is named and there is no `default.toml`: a file
/// pane beside a terminal. Kept in the file format itself, so it goes through
/// the same reader as a user's and cannot drift from it.
pub const BUILTIN: &str = r#"
version = 1

[root]
split = "horizontal"
children = [
  { size = 360, tabs = [{ files = {} }] },
  { tabs = [{ terminal = {} }] },
]
"#;

/// A layout, checked and ready to build.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// The window's application id, which desktops group windows and pick
    /// icons by.
    pub app_id: String,
    pub width: Option<Length>,
    pub height: Option<Length>,
    /// Open as a Wayland layer-shell surface instead of an ordinary window.
    pub layer_shell: Option<LayerShell>,
    pub root: Node,
    /// Key bindings of this layout's own, laid over the built-in keymap and
    /// the config file's.
    pub keymap: Vec<Binding>,
}

/// A size: pixels, or a percentage of what contains it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Pixels(f32),
    Percent(f32),
}

impl Length {
    /// This length in pixels, as a share of `whole` for a percentage.
    pub fn resolve(self, whole: f32) -> f32 {
        match self {
            Self::Pixels(pixels) => pixels,
            Self::Percent(percent) => whole * percent / 100.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    /// Children side by side.
    Horizontal,
    /// Children stacked.
    Vertical,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Split {
        axis: Axis,
        /// Each child with the size it asked for, if any.
        children: Vec<(Option<Length>, Node)>,
    },
    Tabs(Group),
}

/// A tab group: its tabs, a name a key binding can find it by, and whether
/// it stays when its last tab goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub tabs: Vec<Tab>,
    pub name: Option<String>,
    /// Kept when its last tab closes or moves away, showing that it is empty
    /// until a tab comes back. A kept group may start with no tabs.
    pub keep: bool,
    /// Not shown: it gives up its place to the groups beside it, its panes
    /// going on as they were, until a key shows it again
    /// (`workspace::ToggleGroup`), or its button in the bar. Only a group
    /// with a name or an icon can be, for the key or the button to show it.
    pub hidden: bool,
    /// Hidden whenever it has no tabs, and shown again when one arrives:
    /// for a kept group, so a place for a pane takes no room while it is
    /// empty. Needs `keep` and a `name`, for a key to open a tab in it.
    pub hide_empty: bool,
    /// The Lucide icon of its button in the window's bottom bar, by name
    /// (`"square-terminal"`), which hides and shows it: a group without one
    /// has no button. See `panels::bar`.
    pub icon: Option<String>,
    /// Its tabs, and its button in the bar, kept as they are: no tab
    /// opened in it, closed, moved in or out, nor its icon changed, until it
    /// is made mutable again. It can still be hidden and shown. See
    /// `panels::immutable`.
    pub immutable: bool,
    /// The tab it shows at first, by its place in `tabs`: the first, unless
    /// one says `shown = true`.
    pub shown: usize,
    /// Focus starts here, on the tab it shows (`focus = true`); one
    /// group at most. With none, it starts on the first terminal shown, or
    /// else the first file pane.
    pub focus: bool,
}

#[cfg(test)]
impl Group {
    /// A group of `tabs`, unnamed and not kept.
    pub fn of(tabs: Vec<Tab>) -> Self {
        Self {
            tabs,
            name: None,
            keep: false,
            hidden: false,
            hide_empty: false,
            icon: None,
            immutable: false,
            shown: 0,
            focus: false,
        }
    }
}

/// One pane, as a tab: what it is, and how it goes with other panes.
#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub pane: Pane,
    /// The link this pane is in: the panes with the same name follow each
    /// other's directory. A name is only a label within one layout.
    pub link: Option<String>,
    /// A name for `attached_to` and `feeds` to refer to this pane by.
    pub name: Option<String>,
    /// The names of the panes this one closes with: when any of them
    /// closes, so does this.
    pub attached_to: Vec<String>,
    /// What this pane feeds other panes, and which, in the order written.
    pub feeds: Vec<FeedTo>,
}

/// What a pane feeds others: they follow it, one way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feed {
    /// The directory it is in, as it moves and as it gains focus: a file
    /// pane or a terminal follows it, a preview shows it.
    Dir,
    /// The entry under its cursor (a file or a folder),
    /// as the user moves the cursor and as the pane gains focus: a
    /// preview shows it. Only a file pane has a cursor.
    Cursor,
}

impl Feed {
    /// Every kind of feed, in the order they are offered.
    pub const ALL: [Feed; 2] = [Feed::Dir, Feed::Cursor];

    /// The key it is written under: `dir` or `cursor`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Dir => "dir",
            Self::Cursor => "cursor",
        }
    }
}

/// The kinds of pane: what a layout's tab is, and what a user opens.
///
/// What each can feed and take is set here, and only here: a layout is
/// checked against it, and the right-click menu and the panes offered to
/// feed come from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneKind {
    Terminal,
    Files,
    FileLog,
    Chosen,
    Preview,
}

impl PaneKind {
    pub const ALL: [PaneKind; 5] = [
        PaneKind::Files,
        PaneKind::Terminal,
        PaneKind::Preview,
        PaneKind::FileLog,
        PaneKind::Chosen,
    ];

    /// The key a layout writes it under: `files`, `terminal`, `log`,
    /// `chosen` or `preview`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Terminal => "terminal",
            Self::FileLog => "log",
            Self::Chosen => "chosen",
            Self::Preview => "preview",
        }
    }

    /// As a sentence names it: "a file pane".
    pub fn named(self) -> &'static str {
        match self {
            Self::Files => "a file pane",
            Self::Terminal => "a terminal",
            Self::FileLog => "a file log",
            Self::Chosen => "a chosen pane",
            Self::Preview => "a preview pane",
        }
    }

    /// Whether it can feed `what` to other panes: its directory, a file pane
    /// or a terminal (one in no directory has none); the entry under its
    /// cursor, a file pane.
    pub fn feeds(self, what: Feed) -> bool {
        match what {
            Feed::Dir => matches!(self, Self::Files | Self::Terminal),
            Feed::Cursor => self == Self::Files,
        }
    }

    /// Whether it takes `what` when another pane feeds it: a directory, to
    /// follow (a file pane, a terminal) or to show (a preview); the entry
    /// under a cursor, to show (a preview).
    pub fn takes(self, what: Feed) -> bool {
        match what {
            Feed::Dir => matches!(self, Self::Files | Self::Terminal | Self::Preview),
            Feed::Cursor => self == Self::Preview,
        }
    }

    /// The kinds that take `what`, as a sentence lists them: "a file pane,
    /// a terminal or a preview pane".
    pub fn takers(what: Feed) -> String {
        let names: Vec<&str> = Self::ALL
            .into_iter()
            .filter(|kind| kind.takes(what))
            .map(Self::named)
            .collect();
        match names.split_last() {
            Some((last, [])) => last.to_string(),
            Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
            None => "nothing".to_string(),
        }
    }
}

/// One of a pane's feeds: `what` it feeds, to the panes named `to`.
#[derive(Clone, Debug, PartialEq)]
pub struct FeedTo {
    pub what: Feed,
    pub to: Vec<String>,
    /// Only the one of them that had focus last is fed (`only =
    /// "last-focused"`), not every one.
    pub last_focused: bool,
}

/// What a tab shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Pane {
    Files {
        dir: PaneDir,
        view: FilesView,
    },
    Terminal {
        dir: PaneDir,
        /// `None` is the configured or default shell.
        shell: Option<String>,
    },
    /// What has been done to files since termfiles started (see
    /// `panels::file_log`): `log = {}`.
    FileLog,
    /// What `termfiles pick --multiple` has added (see
    /// `panels::chosen_pane`): `chosen = {}`.
    Chosen,
    /// What a file or folder holds, once one is dropped on it or a pane
    /// feeds it one (see `panels::preview`): `preview = {}`.
    Preview,
}

/// Where a file pane or a terminal starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaneDir {
    /// `dir`: here, whatever termfiles is started on.
    Fixed(PathBuf),
    /// `default-dir`, or the home directory when neither is given: here,
    /// unless termfiles is started on a folder (`termfiles <path>`), which
    /// it starts in instead (see [`Node::start_in`]).
    Default(PathBuf),
}

impl PaneDir {
    /// `path`, as `dir` when `fixed`, else as `default-dir`.
    pub fn new(path: PathBuf, fixed: bool) -> Self {
        if fixed {
            Self::Fixed(path)
        } else {
            Self::Default(path)
        }
    }

    pub fn path(&self) -> &Path {
        match self {
            Self::Fixed(path) | Self::Default(path) => path,
        }
    }

    pub fn is_fixed(&self) -> bool {
        matches!(self, Self::Fixed(_))
    }
}

impl Node {
    /// Start every pane without a `dir` of its own in `folder`: those with
    /// a `default-dir`, and those with neither.
    pub fn start_in(&mut self, folder: &Path) {
        match self {
            Self::Split { children, .. } => {
                for (_, child) in children {
                    child.start_in(folder);
                }
            }
            Self::Tabs(group) => {
                for tab in &mut group.tabs {
                    if let Pane::Files { dir, .. } | Pane::Terminal { dir, .. } = &mut tab.pane
                        && !dir.is_fixed()
                    {
                        *dir = PaneDir::Default(folder.to_path_buf());
                    }
                }
            }
        }
    }
}

/// What a layout's file pane says of how it shows its rows (see
/// [`ViewOptions`]): each `None` is as `[files]` says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FilesView {
    pub show_hidden: Option<bool>,
    pub sort_by: Option<SortKey>,
    pub sort_reverse: Option<bool>,
    pub columns: Option<Columns>,
}

impl FilesView {
    /// How the pane shows its rows: `base`, what `[files]` says, with what
    /// this says in its place.
    pub fn over(self, base: ViewOptions) -> ViewOptions {
        ViewOptions {
            show_hidden: self.show_hidden.unwrap_or(base.show_hidden),
            sort: termfiles_files::Sort {
                key: self.sort_by.unwrap_or(base.sort.key),
                reverse: self.sort_reverse.unwrap_or(base.sort.reverse),
            },
            columns: self.columns.unwrap_or(base.columns),
        }
    }

    /// What a layout keeps of a pane showing its rows as `shown`: where it
    /// differs from `base`, what `[files]` says. The rest is left to
    /// `[files]`, so the layout reads back the same while it says the same.
    pub fn differing(shown: ViewOptions, base: ViewOptions) -> Self {
        fn differs<T: PartialEq>(shown: T, base: T) -> Option<T> {
            (shown != base).then_some(shown)
        }
        Self {
            show_hidden: differs(shown.show_hidden, base.show_hidden),
            sort_by: differs(shown.sort.key, base.sort.key),
            sort_reverse: differs(shown.sort.reverse, base.sort.reverse),
            columns: differs(shown.columns, base.columns),
        }
    }
}

/// Tabs on their own, for tests to build layouts with.
#[cfg(test)]
impl Tab {
    /// A file pane in `dir`, on its own.
    pub fn files(dir: impl Into<PathBuf>) -> Self {
        Self::alone(Pane::Files {
            dir: PaneDir::Fixed(dir.into()),
            view: FilesView::default(),
        })
    }

    /// A terminal in `dir`, running `shell` or the default, on its own.
    pub fn terminal(dir: impl Into<PathBuf>, shell: Option<&str>) -> Self {
        Self::alone(Pane::Terminal {
            dir: PaneDir::Fixed(dir.into()),
            shell: shell.map(str::to_owned),
        })
    }

    fn alone(pane: Pane) -> Self {
        Self {
            pane,
            link: None,
            name: None,
            attached_to: Vec::new(),
            feeds: Vec::new(),
        }
    }
}

impl Tab {
    /// The key the pane is written under: `files`, `terminal`, `log`,
    /// `chosen` or `preview`.
    pub(super) fn kind(&self) -> &'static str {
        self.pane.kind().key()
    }
}

impl Pane {
    pub fn kind(&self) -> PaneKind {
        match self {
            Pane::Files { .. } => PaneKind::Files,
            Pane::Terminal { .. } => PaneKind::Terminal,
            Pane::FileLog => PaneKind::FileLog,
            Pane::Chosen => PaneKind::Chosen,
            Pane::Preview => PaneKind::Preview,
        }
    }
}

// ---- the file, as written ----

/// `[window.layer-shell]`: the window as a Wayland layer-shell surface —
/// pinned to edges of the screen, on a layer above or below ordinary
/// windows, as a dock, a drop-down terminal or a wallpaper is.
///
/// Kept in this module's own terms rather than gpui's, like the rest of the
/// format, and turned into gpui's options where the window is opened.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct LayerShell {
    #[serde(default)]
    pub layer: ShellLayer,
    /// The edges it is pinned to. Two opposite edges stretch it across the
    /// screen; none centers it.
    #[serde(default)]
    pub anchor: Vec<Edge>,
    #[serde(default)]
    pub keyboard: Keyboard,
    /// Space between it and the edges, in pixels: top, right, bottom, left.
    #[serde(default)]
    pub margin: [f32; 4],
    /// How much of its edge other windows keep clear of, in pixels; `-1`
    /// asks to be drawn over anything else's zone. Left out, nothing is
    /// kept clear.
    pub exclusive_zone: Option<f32>,
    /// The name compositor rules match it by; left out, the app id.
    pub namespace: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShellLayer {
    Background,
    Bottom,
    /// Above ordinary windows.
    #[default]
    Top,
    /// Above everything, fullscreen windows included.
    Overlay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

/// When the surface gets focus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Keyboard {
    /// Never.
    None,
    /// Always, while it is on top.
    Exclusive,
    /// When clicked, like an ordinary window.
    #[default]
    OnDemand,
}

// ---- reading and checking ----

// ---- finding layouts ----

// ---- saving ----

/// Where a running layout came from, which is what saving it keeps.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// The file "Save Layout" writes over: the one that was read, or for the
    /// built-in layout `default.toml`, which the same command line reads
    /// next time. `None` with no config directory to put it in.
    pub path: Option<PathBuf>,
    /// The text as it was read. A save keeps all of it but the `[root]`.
    pub text: String,
}

mod files;
mod read;
mod serialize;
#[cfg(test)]
mod tests;

pub use files::{layouts_dir, list, path_for_name, resolve, write};
pub use serialize::replace_root;

/// Whether `name` can name a tab group: letters, digits and `_` only.
///
/// A group's name appears in key binding conditions (`side.empty`), where
/// what is written is handed to gpui with `.` made `-` (see
/// `crate::keymap`): no `-` of its own, then, nor anything else gpui does
/// not take in a name.
pub fn is_group_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}
