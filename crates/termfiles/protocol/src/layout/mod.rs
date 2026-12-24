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
//! A tab may hold groups of its own in place of a pane, arranged as a node is:
//! `{ split = "horizontal", children = [..] }`, or `{ tabs = [..] }`.
//! A pane may have a `name`, `attached-to` names the panes it closes with any
//! of, `attached-to-all` those it closes with the last of, and `feeds` what it feeds which panes: `{ dir = [..] }` its directory, which
//! they follow, `{ cursor = [..] }` the entry under its cursor, which
//! previews show, either with `only = "last-focused"` to feed only the one
//! of them focused last. A file pane may say how it shows its rows, with the keys
//! `[files]` has for a new pane (`view`, `show-hidden`, `sort`,
//! `columns`, `preview-column`); those it leaves out are as `[files]` says.
//!
//! The format is termfiles' own, not the dock's serialized state: it is meant
//! to be written by hand, and it must keep reading the same when the dock's
//! internals change. Unlike the config file, a layout is checked strictly —
//! it was asked for by name, so starting with something else would be a
//! surprise — and any mistake is an error naming where it is.
//!
//! This module is the layout itself, as the rest of termfiles builds from it;
//! `read` turns the TOML into one and checks it, and `serialize`
//! writes what is on screen back into one. Finding, listing and writing
//! layout files, and checking the command line's paths against a layout,
//! is the core's.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use termfiles_files_protocol::{Arrangement, Columns, SortKey, ViewOptions, home_or_root};

use crate::keymap::Binding;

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
    /// What each of the command line's paths must be, in order: `args`.
    /// Empty for a layout that takes one path to start every pane in (see
    /// [`Node::start_in`]).
    pub args: Vec<ArgKind>,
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
    pub tabs: Vec<GroupTab>,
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

impl Group {
    /// A group of `tabs`, unnamed and not kept.
    pub fn of(tabs: Vec<impl Into<GroupTab>>) -> Self {
        Self {
            tabs: tabs.into_iter().map(Into::into).collect(),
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

/// One tab of a group.
#[derive(Clone, Debug, PartialEq)]
pub enum GroupTab {
    Pane(Tab),
    /// A combined tab: groups of its own, arranged as a window's are, which
    /// are shown, and closed, as one tab.
    Combined(Node),
}

impl GroupTab {
    /// The pane it is, unless it is a combined tab.
    pub fn pane(&self) -> Option<&Tab> {
        match self {
            Self::Pane(tab) => Some(tab),
            Self::Combined(_) => None,
        }
    }
}

impl From<Tab> for GroupTab {
    fn from(tab: Tab) -> Self {
        Self::Pane(tab)
    }
}

/// One pane, as a tab: what it is, and how it goes with other panes.
#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub pane: Pane,
    /// The link this pane is in: the panes with the same name follow each
    /// other's directory. A name is only a label within one layout.
    pub link: Option<String>,
    /// A name for the lists below to refer to this pane by.
    pub name: Option<String>,
    /// The names of the panes this one closes with: when any of them
    /// closes, so does this.
    pub attached_to: Vec<String>,
    /// The names of the panes this one closes after: once all of them have
    /// closed, so does this.
    pub attached_to_all: Vec<String>,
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
    Places,
}

impl PaneKind {
    pub const ALL: [PaneKind; 6] = [
        PaneKind::Files,
        PaneKind::Terminal,
        PaneKind::Preview,
        PaneKind::Places,
        PaneKind::FileLog,
        PaneKind::Chosen,
    ];

    /// The key a layout writes it under: `files`, `terminal`, `log`,
    /// `chosen`, `preview` or `places`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Places => "places",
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
            Self::Places => "a places pane",
        }
    }

    /// Whether it can feed `what` to other panes: a directory, a file pane
    /// or a terminal its own (one in no directory has none), and a places
    /// pane the one clicked; the entry under its cursor, a file pane.
    pub fn feeds(self, what: Feed) -> bool {
        match what {
            Feed::Dir => matches!(self, Self::Files | Self::Terminal | Self::Places),
            Feed::Cursor => self == Self::Files,
        }
    }

    /// Whether it is in a directory, and follows another's: a file pane, a
    /// terminal. A pane linked with it is one.
    pub fn follows(self) -> bool {
        matches!(self, Self::Files | Self::Terminal)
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
    /// `panels::picker::chosen`): `chosen = {}`.
    Chosen,
    /// What a file or folder holds, once one is dropped on it or a pane
    /// feeds it one (see `panels::preview`): `preview = {}`, with `path`
    /// what it shows at the start.
    Preview {
        path: Option<StartPath>,
    },
    /// Folders to go to, which it feeds as one is clicked (see
    /// `panels::places`): `places = {}`.
    Places,
}

/// What one of the paths the command line gives a layout must be: the
/// layout's `args`, in order (`termfiles -l <layout> <path>...`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArgKind {
    /// A folder.
    Dir,
    /// A file, not a folder.
    File,
    /// Either.
    Path,
}

impl ArgKind {
    /// The word it is written as.
    pub fn key(self) -> &'static str {
        match self {
            Self::Dir => "dir",
            Self::File => "file",
            Self::Path => "path",
        }
    }
}

/// A path a layout gives a pane to start with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartPath {
    /// Written out.
    Given(PathBuf),
    /// One of the command line's, `"$args.N"`, counting from 0.
    Arg(usize),
}

impl StartPath {
    /// The path itself, of the command line's `given` ones for one that
    /// names one; `None` for one not given.
    pub fn resolve(&self, given: &[PathBuf]) -> Option<PathBuf> {
        match self {
            Self::Given(path) => Some(path.clone()),
            Self::Arg(arg) => given.get(*arg).cloned(),
        }
    }
}

/// Where a file pane or a terminal starts, as its layout says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaneDir {
    /// `dir`: here, whatever termfiles is started on.
    Fixed(PathBuf),
    /// `default-dir`, or the home directory when neither is given: here,
    /// unless termfiles is started on a folder (`termfiles <path>`), which
    /// it starts in instead (see [`Node::start_in`]).
    Default(PathBuf),
    /// `dir` or `default-dir` naming one of the command line's paths.
    Arg(ArgDir),
}

/// `dir = "$args.N"` (`fixed`), or `default-dir = "$args.N"`: the command
/// line's path `arg`, and where the pane starts when it is not given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArgDir {
    pub arg: usize,
    pub fixed: bool,
    /// The `default-dir` written beside `dir = "$args.N"`, which the pane
    /// starts in when that path is not given.
    pub fallback: Option<PathBuf>,
}

impl PaneDir {
    /// Where the pane starts, the command line having given `given`: its
    /// path, or for one naming a path not given, its `default-dir` beside,
    /// or `home` (`/` with none). The core's `check_args` has refused a
    /// `dir` naming one not given with no `default-dir` beside.
    pub fn start(&self, given: &[PathBuf], home: Option<&Path>) -> PathBuf {
        match self {
            Self::Fixed(path) | Self::Default(path) => path.clone(),
            Self::Arg(arg) => given
                .get(arg.arg)
                .or(arg.fallback.as_ref())
                .cloned()
                .unwrap_or_else(|| home_or_root(home)),
        }
    }

    /// This, written for a pane now in `dir`: there, under the key it was
    /// given with, or still the command line's path it named, as a template
    /// does.
    pub fn moved_to(&self, dir: PathBuf) -> Self {
        match self {
            Self::Fixed(_) => Self::Fixed(dir),
            Self::Default(_) => Self::Default(dir),
            Self::Arg(arg) => Self::Arg(arg.clone()),
        }
    }

    pub fn is_fixed(&self) -> bool {
        match self {
            Self::Fixed(_) => true,
            Self::Default(_) => false,
            Self::Arg(arg) => arg.fixed,
        }
    }
}

impl PaneDir {
    /// For a pane no layout started: `home` (`/` with none), saved with
    /// `default-dir`.
    pub fn at_home(home: Option<&Path>) -> Self {
        Self::Default(home_or_root(home))
    }
}

impl Node {
    /// Run `visit` on every tab under this node, in reading order, with
    /// where it is (`root.children[0].tabs[1].files`), `at` being this
    /// node's place. The first error stops it, and is the result.
    pub fn each_tab<'a>(
        &'a self,
        at: &str,
        visit: &mut impl FnMut(&'a Tab, &str) -> Result<(), String>,
    ) -> Result<(), String> {
        match self {
            Self::Split { children, .. } => {
                for (ix, (_, child)) in children.iter().enumerate() {
                    child.each_tab(&format!("{at}.children[{ix}]"), visit)?;
                }
            }
            Self::Tabs(group) => {
                for (ix, tab) in group.tabs.iter().enumerate() {
                    let at = format!("{at}.tabs[{ix}]");
                    match tab {
                        GroupTab::Pane(tab) => visit(tab, &format!("{at}.{}", tab.kind()))?,
                        GroupTab::Combined(node) => node.each_tab(&at, visit)?,
                    }
                }
            }
        }
        Ok(())
    }

    /// Run `visit` on every tab group under this node, one before those in its
    /// combined tabs, with where it is (`root.children[0]`), as
    /// [`Self::each_tab`] does.
    pub fn each_group<'a>(
        &'a self,
        at: &str,
        visit: &mut impl FnMut(&'a Group, &str) -> Result<(), String>,
    ) -> Result<(), String> {
        match self {
            Self::Split { children, .. } => {
                for (ix, (_, child)) in children.iter().enumerate() {
                    child.each_group(&format!("{at}.children[{ix}]"), visit)?;
                }
            }
            Self::Tabs(group) => {
                visit(group, at)?;
                for (ix, tab) in group.tabs.iter().enumerate() {
                    if let GroupTab::Combined(node) = tab {
                        node.each_group(&format!("{at}.tabs[{ix}]"), visit)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Run `change` on every tab under this node, in reading order.
    pub fn each_tab_mut(&mut self, change: &mut impl FnMut(&mut Tab)) {
        match self {
            Self::Split { children, .. } => {
                for (_, child) in children {
                    child.each_tab_mut(change);
                }
            }
            Self::Tabs(group) => {
                for tab in &mut group.tabs {
                    match tab {
                        GroupTab::Pane(tab) => change(tab),
                        GroupTab::Combined(node) => node.each_tab_mut(change),
                    }
                }
            }
        }
    }

    /// Start every pane without a `dir` of its own in `folder`: those with
    /// a `default-dir`, and those with neither.
    pub fn start_in(&mut self, folder: &Path) {
        self.each_tab_mut(&mut |tab| {
            if let Pane::Files { dir, .. } | Pane::Terminal { dir, .. } = &mut tab.pane
                && !dir.is_fixed()
            {
                *dir = PaneDir::Default(folder.to_path_buf());
            }
        });
    }
}

/// What a layout's file pane says of how it shows its rows (see
/// [`ViewOptions`]): each `None` is as `[files]` says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FilesView {
    /// A list, a grid or columns: `view`.
    pub arrangement: Option<Arrangement>,
    pub show_hidden: Option<bool>,
    pub sort_by: Option<SortKey>,
    pub sort_reverse: Option<bool>,
    pub columns: Option<Columns>,
    /// `preview-column`.
    pub preview: Option<bool>,
}

impl FilesView {
    /// How the pane shows its rows: `base`, what `[files]` says, with what
    /// this says in its place.
    pub fn over(self, base: ViewOptions) -> ViewOptions {
        ViewOptions {
            arrangement: self.arrangement.unwrap_or(base.arrangement),
            show_hidden: self.show_hidden.unwrap_or(base.show_hidden),
            sort: termfiles_files_protocol::Sort {
                key: self.sort_by.unwrap_or(base.sort.key),
                reverse: self.sort_reverse.unwrap_or(base.sort.reverse),
            },
            columns: self.columns.unwrap_or(base.columns),
            preview: self.preview.unwrap_or(base.preview),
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
            arrangement: differs(shown.arrangement, base.arrangement),
            show_hidden: differs(shown.show_hidden, base.show_hidden),
            sort_by: differs(shown.sort.key, base.sort.key),
            sort_reverse: differs(shown.sort.reverse, base.sort.reverse),
            columns: differs(shown.columns, base.columns),
            preview: differs(shown.preview, base.preview),
        }
    }
}

/// Tabs on their own, for tests to build layouts with.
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
            attached_to_all: Vec::new(),
            feeds: Vec::new(),
        }
    }
}

impl Tab {
    /// The key the pane is written under (see [`PaneKind::key`]).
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
            Pane::Preview { .. } => PaneKind::Preview,
            Pane::Places => PaneKind::Places,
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

mod read;
mod serialize;
#[cfg(test)]
mod tests;

pub use serialize::replace_root;

/// Whether `name` can name a tab group: letters, digits and `_` only.
///
/// A group's name appears in key binding conditions (`side.empty`), where
/// what is written is handed to gpui with `.` made `-` (see
/// the UI's keymap): no `-` of its own, then, nor anything else gpui does
/// not take in a name.
pub fn is_group_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}
