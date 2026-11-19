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
//! `sends-to` the panes that follow its moves (`send` says all, or the one
//! focused last).
//!
//! The format is termfiles' own, not the dock's serialized state: it is meant
//! to be written by hand, and it must keep reading the same when the dock's
//! internals change. Unlike the config file, a layout is checked strictly —
//! it was asked for by name, so starting with something else would be a
//! surprise — and any mistake is an error naming where it is.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use termfiles_files::{expand_user_path, home_dir};

use crate::keymap::{Binding, StepRow};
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
    /// (`workspace::ToggleGroup`). Only a named group can be, for the key to
    /// find it by.
    pub hidden: bool,
    /// Hidden whenever it has no tabs, and shown again when one arrives:
    /// for a kept group, so a place for a pane takes no room while it is
    /// empty. Needs `keep` and a `name`, for a key to open a tab in it.
    pub hide_empty: bool,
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
    /// A name for `attached_to` and `sends_to` to refer to this pane by.
    pub name: Option<String>,
    /// The names of the panes this one closes with: when any of them
    /// closes, so does this.
    pub attached_to: Vec<String>,
    /// The names of the panes this one's moves are sent to: they follow it,
    /// as `send` says.
    pub sends_to: Vec<String>,
    pub send: Send,
}

/// Which of the panes in its `sends-to` a pane's move reaches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Send {
    /// Every one of them.
    #[default]
    All,
    /// Only the one of them that had the keyboard last.
    LastFocused,
}

/// What a tab shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Pane {
    Files {
        dir: PathBuf,
    },
    Terminal {
        dir: PathBuf,
        /// `None` is the configured or default shell.
        shell: Option<String>,
    },
}

/// Tabs on their own, for tests to build layouts with.
#[cfg(test)]
impl Tab {
    /// A file pane in `dir`, on its own.
    pub fn files(dir: impl Into<PathBuf>) -> Self {
        Self::alone(Pane::Files { dir: dir.into() })
    }

    /// A terminal in `dir`, running `shell` or the default, on its own.
    pub fn terminal(dir: impl Into<PathBuf>, shell: Option<&str>) -> Self {
        Self::alone(Pane::Terminal {
            dir: dir.into(),
            shell: shell.map(str::to_owned),
        })
    }

    fn alone(pane: Pane) -> Self {
        Self {
            pane,
            link: None,
            name: None,
            attached_to: Vec::new(),
            sends_to: Vec::new(),
            send: Send::All,
        }
    }
}

impl Tab {
    /// The key the pane is written under: `files` or `terminal`.
    fn kind(&self) -> &'static str {
        match self.pane {
            Pane::Files { .. } => "files",
            Pane::Terminal { .. } => "terminal",
        }
    }
}

// ---- the file, as written ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawLayout {
    version: u32,
    app_id: Option<String>,
    window: Option<RawWindow>,
    root: RawNode,
    #[serde(default)]
    keymap: Vec<RawBinding>,
}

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

/// When the surface gets the keyboard.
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawWindow {
    width: Option<RawLength>,
    height: Option<RawLength>,
    layer_shell: Option<LayerShell>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawLength {
    Number(f64),
    Text(String),
}

/// A `[[keymap]]` row, as written: the config file's rows, checked strictly.
/// It runs one `action`, or `actions` one after another.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBinding {
    keys: String,
    action: Option<String>,
    actions: Option<Vec<RawStep>>,
    context: String,
    args: Option<toml::Table>,
}

/// One of a row's `actions`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStep {
    action: String,
    args: Option<toml::Table>,
    context: Option<String>,
}

/// A row as a [`Binding`]: one action, or steps, never both, and `args`
/// only beside the one action they are for.
fn binding(row: RawBinding, at: &str) -> Result<Binding, String> {
    let (action, steps) = match (row.action, row.actions) {
        (Some(action), None) => (action, Vec::new()),
        (None, Some(steps)) if steps.is_empty() => {
            return Err(format!("`{at}.actions` is empty"));
        }
        (None, Some(_)) if row.args.is_some() => {
            return Err(format!(
                "`{at}.args`: a row of `actions` gives each its own `args`"
            ));
        }
        (None, Some(steps)) => {
            let steps = steps
                .into_iter()
                .map(|step| StepRow {
                    action: step.action,
                    args: step.args,
                    context: step.context,
                })
                .collect();
            (String::new(), steps)
        }
        (None, None) => {
            return Err(format!(
                "`{at}` runs nothing: give it `action` or `actions`"
            ));
        }
        (Some(_), Some(_)) => {
            return Err(format!(
                "`{at}` has both `action` and `actions`: a row runs one or the other"
            ));
        }
    };
    Ok(Binding {
        keys: row.keys.into(),
        action: action.into(),
        context: row.context.into(),
        args: row.args,
        steps,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNode {
    size: Option<RawLength>,
    split: Option<Axis>,
    children: Option<Vec<RawNode>>,
    tabs: Option<Vec<RawTab>>,
    name: Option<String>,
    keep: Option<bool>,
    hidden: Option<bool>,
    #[serde(rename = "hide-empty")]
    hide_empty: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTab {
    files: Option<RawPane>,
    terminal: Option<RawPane>,
}

/// A pane's fields, as written.
///
/// One struct for both kinds, with `shell` refused on a file pane when it is
/// checked: serde's `flatten`, which would share the common fields between
/// two structs, cannot be combined with refusing unknown keys.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawPane {
    dir: Option<String>,
    shell: Option<String>,
    link: Option<String>,
    name: Option<String>,
    #[serde(default)]
    attached_to: Vec<String>,
    #[serde(default)]
    sends_to: Vec<String>,
    send: Option<Send>,
}

// ---- reading and checking ----

impl Layout {
    /// Read a layout file's text. The error names the first mistake, and
    /// where it is.
    pub fn parse(text: &str) -> Result<Layout, String> {
        let raw: RawLayout = toml::from_str(text).map_err(|err| err.to_string())?;
        if raw.version != VERSION {
            return Err(format!(
                "version {} is not one this termfiles reads (it reads version {VERSION})",
                raw.version
            ));
        }
        let app_id = raw.app_id.unwrap_or_else(|| "termfiles".into());
        if app_id.trim().is_empty() {
            return Err("`app-id` is empty".into());
        }
        let (width, height, layer_shell) = match raw.window {
            Some(window) => (
                window
                    .width
                    .map(|width| length(width, "window.width"))
                    .transpose()?,
                window
                    .height
                    .map(|height| length(height, "window.height"))
                    .transpose()?,
                window.layer_shell.map(check_layer_shell).transpose()?,
            ),
            None => (None, None, None),
        };
        if raw.root.size.is_some() {
            return Err("`root.size`: the root has no split around it to take a size from".into());
        }
        let root = node(raw.root, "root")?;
        check_tabs(&root)?;
        let keymap = raw
            .keymap
            .into_iter()
            .enumerate()
            .map(|(ix, row)| binding(row, &format!("keymap[{ix}]")))
            .collect::<Result<_, _>>()?;
        Ok(Layout {
            app_id,
            width,
            height,
            layer_shell,
            root,
            keymap,
        })
    }
}

/// No two tab groups have the same `name`, since a key binding finds a group
/// by it. `seen` holds the names found so far.
fn check_group_names<'a>(node: &'a Node, at: &str, seen: &mut Vec<&'a str>) -> Result<(), String> {
    match node {
        Node::Tabs(group) => {
            if let Some(name) = &group.name {
                if seen.contains(&name.as_str()) {
                    return Err(format!(
                        "`{at}.name`: another group is named {name:?} already"
                    ));
                }
                seen.push(name);
            }
            Ok(())
        }
        Node::Split { children, .. } => {
            for (ix, (_, child)) in children.iter().enumerate() {
                check_group_names(child, &format!("{at}.children[{ix}]"), seen)?;
            }
            Ok(())
        }
    }
}

/// The checks that need the whole layout: every link name is on two panes
/// or more (one alone links nothing, and is most likely a misspelling of
/// another), no two panes have the same `name`, and every `attached-to` and
/// `sends-to` names another pane.
fn check_tabs(root: &Node) -> Result<(), String> {
    check_group_names(root, "root", &mut Vec::new())?;
    fn collect<'a>(node: &'a Node, at: &str, found: &mut Vec<(&'a Tab, String)>) {
        match node {
            Node::Tabs(group) => {
                for (ix, tab) in group.tabs.iter().enumerate() {
                    found.push((tab, format!("{at}.tabs[{ix}].{}", tab.kind())));
                }
            }
            Node::Split { children, .. } => {
                for (ix, (_, child)) in children.iter().enumerate() {
                    collect(child, &format!("{at}.children[{ix}]"), found);
                }
            }
        }
    }
    let mut tabs = Vec::new();
    collect(root, "root", &mut tabs);
    for (tab, at) in &tabs {
        if let Some(link) = &tab.link
            && tabs
                .iter()
                .filter(|(other, _)| other.link.as_ref() == Some(link))
                .count()
                == 1
        {
            return Err(format!(
                "`{at}.link`: no other pane has the link {link:?}; a link joins two panes or more"
            ));
        }
    }
    for (ix, (tab, at)) in tabs.iter().enumerate() {
        if let Some(name) = &tab.name
            && tabs[..ix]
                .iter()
                .any(|(other, _)| other.name.as_ref() == Some(name))
        {
            return Err(format!(
                "`{at}.name`: another pane is named {name:?} already"
            ));
        }
    }
    for (tab, at) in &tabs {
        for (key, names) in [
            ("attached-to", &tab.attached_to),
            ("sends-to", &tab.sends_to),
        ] {
            for (ix, to) in names.iter().enumerate() {
                if tab.name.as_ref() == Some(to) {
                    return Err(format!(
                        "`{at}.{key}[{ix}]`: {to:?} is this pane; it can only name others"
                    ));
                }
                if !tabs
                    .iter()
                    .any(|(other, _)| other.name.as_ref() == Some(to))
                {
                    return Err(format!("`{at}.{key}[{ix}]`: no pane is named {to:?}"));
                }
            }
        }
    }
    Ok(())
}

/// The checks serde cannot make on `[window.layer-shell]`.
fn check_layer_shell(shell: LayerShell) -> Result<LayerShell, String> {
    const AT: &str = "window.layer-shell";
    for (ix, edge) in shell.anchor.iter().enumerate() {
        if shell.anchor[..ix].contains(edge) {
            return Err(format!("`{AT}.anchor` names {edge:?} twice"));
        }
    }
    if shell.margin.iter().any(|margin| !margin.is_finite()) {
        return Err(format!("`{AT}.margin` has to be four numbers of pixels"));
    }
    if let Some(zone) = shell.exclusive_zone
        && !(zone >= -1.0 && zone.is_finite())
    {
        return Err(format!(
            "`{AT}.exclusive-zone` has to be pixels, or -1 to be drawn over others' zones; got {zone}"
        ));
    }
    if shell
        .namespace
        .as_deref()
        .is_some_and(|name| name.trim().is_empty())
    {
        return Err(format!("`{AT}.namespace` is empty"));
    }
    Ok(shell)
}

fn length(raw: RawLength, at: &str) -> Result<Length, String> {
    let parsed = match &raw {
        RawLength::Number(pixels) => (*pixels > 0.0).then_some(Length::Pixels(*pixels as f32)),
        RawLength::Text(text) => text
            .trim()
            .strip_suffix('%')
            .and_then(|number| number.trim().parse::<f32>().ok())
            .filter(|percent| *percent > 0.0 && *percent <= 100.0)
            .map(Length::Percent),
    };
    parsed.ok_or_else(|| {
        let got = match raw {
            RawLength::Number(pixels) => pixels.to_string(),
            RawLength::Text(text) => format!("{text:?}"),
        };
        format!("`{at}`: expected pixels above zero (`360`) or a percentage up to 100 (`\"40%\"`), got {got}")
    })
}

fn node(raw: RawNode, at: &str) -> Result<Node, String> {
    if raw.tabs.is_none() {
        if raw.name.is_some() {
            return Err(format!("`{at}.name`: only a tab group has a name"));
        }
        if raw.keep.is_some() {
            return Err(format!("`{at}.keep`: only a tab group can be kept"));
        }
        if raw.hide_empty.is_some() {
            return Err(format!("`{at}.hide-empty`: only a tab group can be hidden"));
        }
        if raw.hidden.is_some() {
            return Err(format!("`{at}.hidden`: only a tab group can be hidden"));
        }
    }
    let name = tab_name(raw.name, &format!("{at}.name"))?;
    // A group's name appears in key binding conditions (`side.empty`), where
    // what is written is handed to gpui with `.` made `-` (see
    // `crate::keymap`): no `-` of its own, then, nor anything else gpui does
    // not take in a name.
    if let Some(name) = &name
        && !name.chars().all(|c| c.is_alphanumeric() || c == '_')
    {
        return Err(format!(
            "`{at}.name`: {name:?} has to be letters, digits and `_` only, to be used in a key binding's condition"
        ));
    }
    let keep = raw.keep.unwrap_or(false);
    let hidden = raw.hidden.unwrap_or(false);
    let hide_empty = raw.hide_empty.unwrap_or(false);
    match (raw.split, raw.children, raw.tabs) {
        (Some(axis), Some(children), None) => {
            if children.is_empty() {
                return Err(format!("`{at}.children` is empty"));
            }
            let mut percent = 0.0;
            let mut built = Vec::with_capacity(children.len());
            for (ix, mut child) in children.into_iter().enumerate() {
                let child_at = format!("{at}.children[{ix}]");
                // Taken off before the child is checked, so the child's own
                // check does not see it.
                let size = child
                    .size
                    .take()
                    .map(|size| length(size, &format!("{child_at}.size")))
                    .transpose()?;
                if let Some(Length::Percent(share)) = size {
                    percent += share;
                }
                built.push((size, node(child, &child_at)?));
            }
            if percent > 100.0 + f32::EPSILON {
                return Err(format!(
                    "`{at}.children`: the percentages add up to {percent}%, more than the whole split"
                ));
            }
            Ok(Node::Split {
                axis,
                children: built,
            })
        }
        (None, None, Some(tabs)) => {
            if tabs.is_empty() && !keep {
                return Err(format!(
                    "`{at}.tabs` is empty: only a group with `keep = true` can start with none"
                ));
            }
            let tabs = tabs
                .into_iter()
                .enumerate()
                .map(|(ix, raw)| tab(raw, &format!("{at}.tabs[{ix}]")))
                .collect::<Result<_, _>>()?;
            if hidden && name.is_none() {
                return Err(format!(
                    "`{at}.hidden`: a hidden group needs a `name`, for a key to show it by"
                ));
            }
            if hide_empty && !keep {
                return Err(format!(
                    "`{at}.hide-empty`: only a kept group (`keep = true`) is ever empty"
                ));
            }
            if hide_empty && name.is_none() {
                return Err(format!(
                    "`{at}.hide-empty`: the group needs a `name`, for a key to open a tab in it"
                ));
            }
            Ok(Node::Tabs(Group {
                tabs,
                name,
                keep,
                hidden,
                hide_empty,
            }))
        }
        (None, None, None) => Err(format!(
            "`{at}` is empty: give it `tabs`, or `split` and `children`"
        )),
        (_, _, Some(_)) => Err(format!(
            "`{at}` has both `tabs` and a split: a node is one or the other"
        )),
        (Some(_), None, None) => Err(format!("`{at}` has `split` but no `children`")),
        (None, Some(_), None) => Err(format!(
            "`{at}` has `children` but no `split` to say which way they go"
        )),
    }
}

/// A tab's directory: `~` expanded, home when left out.
fn tab_dir(raw: Option<String>) -> PathBuf {
    match raw {
        Some(dir) => expand_user_path(&dir),
        None => home_dir().unwrap_or_else(|| PathBuf::from("/")),
    }
}

/// A name a tab gives (`link`, `name`, an `attached-to` entry), which has to
/// say something.
fn tab_name(raw: Option<String>, at: &str) -> Result<Option<String>, String> {
    match raw {
        Some(name) if name.trim().is_empty() => Err(format!("`{at}` is empty")),
        name => Ok(name),
    }
}

fn tab(raw: RawTab, at: &str) -> Result<Tab, String> {
    let (kind, raw) = match (raw.files, raw.terminal) {
        (Some(files), None) => ("files", files),
        (None, Some(terminal)) => ("terminal", terminal),
        (None, None) => {
            return Err(format!(
                "`{at}` is empty: a tab is `files = {{ ... }}` or `terminal = {{ ... }}`"
            ));
        }
        (Some(_), Some(_)) => {
            return Err(format!(
                "`{at}` has both `files` and `terminal`: a tab is one pane"
            ));
        }
    };
    let at = format!("{at}.{kind}");
    let dir = tab_dir(raw.dir);
    let pane = match kind {
        "files" if raw.shell.is_some() => {
            return Err(format!("`{at}.shell`: a file pane runs no shell"));
        }
        "files" => Pane::Files { dir },
        _ => Pane::Terminal {
            dir,
            shell: raw.shell,
        },
    };
    let names = |list: Vec<String>, key: &str| {
        list.into_iter()
            .enumerate()
            .map(|(ix, name)| {
                tab_name(Some(name), &format!("{at}.{key}[{ix}]")).map(Option::unwrap_or_default)
            })
            .collect::<Result<Vec<_>, _>>()
    };
    let attached_to = names(raw.attached_to, "attached-to")?;
    let sends_to = names(raw.sends_to, "sends-to")?;
    if raw.send.is_some() && sends_to.is_empty() {
        return Err(format!(
            "`{at}.send` says which panes a move reaches, but there is no `sends-to`"
        ));
    }
    Ok(Tab {
        pane,
        link: tab_name(raw.link, &format!("{at}.link"))?,
        name: tab_name(raw.name, &format!("{at}.name"))?,
        attached_to,
        sends_to,
        send: raw.send.unwrap_or_default(),
    })
}

// ---- finding layouts ----

/// Where layouts live: `$XDG_CONFIG_HOME/termfiles/layouts`.
pub fn layouts_dir() -> Option<PathBuf> {
    settings::config_dir().map(|dir| dir.join("layouts"))
}

/// A layout's name must be a plain file name, not a path.
fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) {
        Err(format!(
            "{name:?} is not a layout name: it has to be a plain name, like `terminal`"
        ))
    } else {
        Ok(())
    }
}

fn read(path: &Path) -> Result<(Layout, Source), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    let layout = Layout::parse(&text).map_err(|err| format!("{}: {err}", path.display()))?;
    let source = Source {
        path: Some(path.to_owned()),
        text,
    };
    Ok((layout, source))
}

/// The layout to start with, and where it came from.
///
/// `name` is a layout's name, or a path to a layout file when it has a `/`
/// in it (`./mine.toml`, `~/layouts/x.toml`) — a name cannot, so the two
/// never meet. Either one has to exist and be valid. With neither,
/// `default.toml` is used if there is one (and has to be valid too: it is
/// still the user's), and the built-in layout otherwise.
pub fn resolve(name: Option<&str>, dir: Option<&Path>) -> Result<(Layout, Source), String> {
    match name {
        Some(path) if path.contains('/') => {
            // `~` for a path the shell did not expand, as when it was quoted.
            let path = expand_user_path(path);
            if !path.is_file() {
                return Err(format!("there is no layout file at {}", path.display()));
            }
            read(&path)
        }
        Some(name) => {
            check_name(name)?;
            let dir = dir.ok_or("no config directory: set XDG_CONFIG_HOME or HOME")?;
            let path = dir.join(format!("{name}.toml"));
            if !path.is_file() {
                return Err(format!(
                    "there is no layout named {name:?} (looked for {})",
                    path.display()
                ));
            }
            read(&path)
        }
        None => match dir.map(|dir| dir.join("default.toml")) {
            Some(path) if path.is_file() => read(&path),
            path => Ok((
                Layout::parse(BUILTIN).expect("the built-in layout is valid"),
                Source {
                    path,
                    text: BUILTIN.trim_start().to_string(),
                },
            )),
        },
    }
}

/// The names of the layouts there are, sorted.
pub fn list(dir: &Path) -> Result<Vec<String>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("cannot read {}: {err}", dir.display())),
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml") && path.is_file())
        .filter_map(|path| Some(path.file_stem()?.to_str()?.to_owned()))
        .collect();
    names.sort();
    Ok(names)
}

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

/// The file a layout named `name` is saved to, in `dir`.
pub fn path_for_name(dir: &Path, name: &str) -> Result<PathBuf, String> {
    check_name(name)?;
    Ok(dir.join(format!("{name}.toml")))
}

/// `base` with its `[root]` replaced by `root`, and everything else — the
/// version, `app-id`, `[window]`, comments — left as it was written.
///
/// The result is read back before it is handed out, so a save can never
/// write a file that would refuse to start.
pub fn replace_root(base: &str, root: &Node) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = base
        .parse()
        .map_err(|err: toml_edit::TomlError| err.to_string())?;
    doc.remove("root");
    let mut text = doc.to_string();
    let trimmed = text.trim_end().len();
    text.truncate(trimmed);
    if !text.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str("[root]\n");
    text.push_str(&root_fields(root));
    Layout::parse(&text)?;
    Ok(text)
}

/// Write a layout file, replacing what is there in one step: a crash halfway
/// leaves the old file, not half of the new one.
pub fn write(path: &Path, text: &str) -> Result<(), String> {
    let fail = |err: std::io::Error| format!("cannot write {}: {err}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let temp = path.with_file_name(format!(".{name}.saving"));
    std::fs::write(&temp, text).map_err(fail)?;
    std::fs::rename(&temp, path).map_err(|err| {
        let _ = std::fs::remove_file(&temp);
        fail(err)
    })
}

/// The root's own keys, one per line, as `[root]` holds them.
fn root_fields(root: &Node) -> String {
    match root {
        Node::Tabs(group) => group_fields(group)
            .into_iter()
            .map(|field| format!("{field}\n"))
            .collect(),
        Node::Split { axis, children } => {
            format!(
                "split = {}\nchildren = {}\n",
                axis_value(*axis),
                children_value(children, "")
            )
        }
    }
}

/// A split's children, one per line, nested splits indented under them.
fn children_value(children: &[(Option<Length>, Node)], indent: &str) -> String {
    let inner = format!("{indent}  ");
    let mut text = String::from("[\n");
    for (size, node) in children {
        let mut fields = Vec::new();
        if let Some(size) = size {
            fields.push(format!("size = {}", length_value(*size)));
        }
        match node {
            Node::Tabs(group) => fields.extend(group_fields(group)),
            Node::Split { axis, children } => {
                fields.push(format!("split = {}", axis_value(*axis)));
                fields.push(format!("children = {}", children_value(children, &inner)));
            }
        }
        text.push_str(&format!("{inner}{{ {} }},\n", fields.join(", ")));
    }
    text.push_str(indent);
    text.push(']');
    text
}

/// A tab group's keys: its name and whether it is kept, when it says so,
/// then its tabs.
fn group_fields(group: &Group) -> Vec<String> {
    let mut fields = Vec::new();
    if let Some(name) = &group.name {
        fields.push(format!("name = {}", string_value(name)));
    }
    if group.keep {
        fields.push("keep = true".to_string());
    }
    if group.hidden {
        fields.push("hidden = true".to_string());
    }
    if group.hide_empty {
        fields.push("hide-empty = true".to_string());
    }
    fields.push(format!("tabs = {}", tabs_value(&group.tabs)));
    fields
}

fn tabs_value(tabs: &[Tab]) -> String {
    let tabs: Vec<String> = tabs
        .iter()
        .map(|tab| {
            let (dir, shell) = match &tab.pane {
                Pane::Files { dir } => (dir, None),
                Pane::Terminal { dir, shell } => (dir, shell.as_deref()),
            };
            let mut fields = vec![format!("dir = {}", dir_value(dir))];
            if let Some(shell) = shell {
                fields.push(format!("shell = {}", string_value(shell)));
            }
            if let Some(link) = &tab.link {
                fields.push(format!("link = {}", string_value(link)));
            }
            if let Some(name) = &tab.name {
                fields.push(format!("name = {}", string_value(name)));
            }
            for (key, names) in [
                ("attached-to", &tab.attached_to),
                ("sends-to", &tab.sends_to),
            ] {
                if !names.is_empty() {
                    let names: Vec<String> = names.iter().map(|name| string_value(name)).collect();
                    fields.push(format!("{key} = [{}]", names.join(", ")));
                }
            }
            if tab.send == Send::LastFocused && !tab.sends_to.is_empty() {
                fields.push("send = \"last-focused\"".to_string());
            }
            format!("{{ {} = {{ {} }} }}", tab.kind(), fields.join(", "))
        })
        .collect();
    format!("[{}]", tabs.join(", "))
}

fn axis_value(axis: Axis) -> &'static str {
    match axis {
        Axis::Horizontal => "\"horizontal\"",
        Axis::Vertical => "\"vertical\"",
    }
}

fn length_value(length: Length) -> String {
    match length {
        Length::Pixels(pixels) => format_number(pixels),
        Length::Percent(percent) => format!("\"{}%\"", format_number(percent)),
    }
}

/// A number with no more than one decimal, and none when it is whole.
fn format_number(value: f32) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded.fract() == 0.0 {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded:.1}")
    }
}

/// A directory as a layout spells it: under the home directory with `~`, so
/// the file still works for another user or a moved home.
fn dir_value(dir: &Path) -> String {
    let spelled = match home_dir().and_then(|home| dir.strip_prefix(home).ok().map(Path::to_owned))
    {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => dir.display().to_string(),
    };
    string_value(&spelled)
}

fn string_value(text: &str) -> String {
    toml_edit::Value::from(text).to_string().trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::{Axis, BUILTIN, Group, Layout, Length, Node, Pane, Tab, list, resolve};
    use std::path::PathBuf;

    fn parse(text: &str) -> Layout {
        Layout::parse(text).unwrap_or_else(|err| panic!("{err}"))
    }

    fn error(text: &str) -> String {
        Layout::parse(text).expect_err("this layout should be refused")
    }

    #[test]
    fn the_builtin_layout_is_a_file_pane_beside_a_terminal() {
        let layout = parse(BUILTIN);
        assert_eq!(layout.app_id, "termfiles");
        let Node::Split { axis, children } = layout.root else {
            panic!("a split at the root");
        };
        assert_eq!(axis, Axis::Horizontal);
        assert_eq!(children.len(), 2);
        assert_eq!(children[0].0, Some(Length::Pixels(360.0)));
        assert!(
            matches!(&children[0].1, Node::Tabs(Group { tabs, .. }) if matches!(tabs[..], [Tab { pane: Pane::Files { .. }, .. }]))
        );
        assert!(
            matches!(&children[1].1, Node::Tabs(Group { tabs, .. }) if matches!(tabs[..], [Tab { pane: Pane::Terminal { .. }, .. }]))
        );
    }

    #[test]
    fn every_part_is_read() {
        let layout = parse(
            r#"
            version = 1
            app-id = "termfiles-terminal"
            window = { width = "70%", height = 760 }

            [root]
            split = "vertical"
            children = [
              { size = "25%", tabs = [{ files = { dir = "/tmp" } }] },
              { tabs = [
                  { terminal = { dir = "/srv", shell = "/bin/bash" } },
                  { terminal = {} },
              ] },
            ]
            "#,
        );
        assert_eq!(layout.app_id, "termfiles-terminal");
        assert_eq!(layout.width, Some(Length::Percent(70.0)));
        assert_eq!(layout.height, Some(Length::Pixels(760.0)));
        let Node::Split { axis, children } = layout.root else {
            panic!("a split at the root");
        };
        assert_eq!(axis, Axis::Vertical);
        assert_eq!(children[0].0, Some(Length::Percent(25.0)));
        assert_eq!(children[1].0, None);
        assert_eq!(
            children[1].1,
            Node::Tabs(Group::of(vec![
                Tab::terminal(PathBuf::from("/srv"), Some("/bin/bash")),
                Tab::terminal(termfiles_files::home_dir().unwrap(), None),
            ]))
        );
    }

    #[test]
    fn a_single_pane_layout_needs_no_split() {
        let layout = parse("version = 1\n[root]\ntabs = [{ terminal = {} }]");
        assert!(matches!(layout.root, Node::Tabs(Group { tabs, .. }) if tabs.len() == 1));
    }

    /// A group can have a name and be kept, a kept one may start with no
    /// tabs, and either says so again when saved.
    #[test]
    fn a_group_is_named_and_kept() {
        let layout = parse(
            r#"
            version = 1
            [root]
            split = "horizontal"
            children = [
              { name = "side", keep = true, tabs = [] },
              { name = "main", tabs = [{ terminal = {} }] },
            ]
            "#,
        );
        let Node::Split { children, .. } = &layout.root else {
            panic!("a split");
        };
        let groups: Vec<(Option<&str>, bool, usize)> = children
            .iter()
            .map(|(_, node)| match node {
                Node::Tabs(group) => (group.name.as_deref(), group.keep, group.tabs.len()),
                Node::Split { .. } => panic!("groups"),
            })
            .collect();
        assert_eq!(groups, [(Some("side"), true, 0), (Some("main"), false, 1)]);

        let text = super::replace_root(BUILTIN, &layout.root).unwrap();
        assert_eq!(parse(&text).root, layout.root, "saved as:\n{text}");
    }

    #[test]
    fn only_a_kept_group_starts_empty_and_names_are_one_each() {
        let refused = |root: &str, wanted: &str| {
            let err = Layout::parse(&format!("version = 1\n[root]\n{root}")).expect_err("refused");
            assert!(err.contains(wanted), "{err}");
        };
        refused(
            "tabs = []",
            "only a group with `keep = true` can start with none",
        );
        refused(
            "split = \"horizontal\"\nkeep = true\nchildren = [{ tabs = [{ files = {} }] }]",
            "`root.keep`: only a tab group can be kept",
        );
        refused(
            "split = \"horizontal\"\nchildren = [{ name = \"a\", tabs = [{ files = {} }] }, { name = \"a\", tabs = [{ files = {} }] }]",
            "`root.children[1].name`: another group is named \"a\"",
        );
        refused(
            "name = \"\"\ntabs = [{ files = {} }]",
            "`root.name` is empty",
        );
        refused(
            "hidden = true\ntabs = [{ files = {} }]",
            "`root.hidden`: a hidden group needs a `name`",
        );
        refused(
            "split = \"horizontal\"\nhidden = true\nchildren = [{ tabs = [{ files = {} }] }]",
            "`root.hidden`: only a tab group can be hidden",
        );
        refused(
            "name = \"a\"\nhide-empty = true\ntabs = [{ files = {} }]",
            "`root.hide-empty`: only a kept group (`keep = true`) is ever empty",
        );
        refused(
            "keep = true\nhide-empty = true\ntabs = []",
            "`root.hide-empty`: the group needs a `name`",
        );
        refused(
            "name = \"my side\"\ntabs = [{ files = {} }]",
            "`root.name`: \"my side\" has to be letters, digits and `_` only",
        );
        refused(
            "name = \"my-side\"\ntabs = [{ files = {} }]",
            "`root.name`: \"my-side\" has to be letters, digits and `_` only",
        );
    }

    /// A layout's `[[keymap]]` rows are read as the config file's are, and
    /// as strictly as the rest of the layout.
    #[test]
    fn a_layout_has_keymap_rows() {
        let layout = parse(
            r#"
            version = 1
            [[keymap]]
            keys = "ctrl-alt-t"
            action = "workspace::NewTerminalIn"
            context = "Workspace"
            args = { group = "side" }

            [root]
            name = "side"
            keep = true
            tabs = []
            "#,
        );
        assert_eq!(layout.keymap.len(), 1);
        assert_eq!(layout.keymap[0].action, "workspace::NewTerminalIn");
        let group = layout.keymap[0]
            .args
            .as_ref()
            .and_then(|args| args.get("group"));
        assert_eq!(group.and_then(|group| group.as_str()), Some("side"));

        let err = Layout::parse(
            "version = 1\n[[keymap]]\nkeys = \"a\"\naction = \"x\"\ncontext = \"y\"\nwhen = 1\n[root]\ntabs = [{ files = {} }]",
        )
        .expect_err("an unknown key in a row");
        assert!(err.contains("when"), "{err}");
    }

    /// A row can run `actions`, each with its own `args` and `context`, in
    /// place of one `action`; it cannot have both, nor `args` of its own.
    #[test]
    fn a_keymap_row_can_run_steps() {
        let row = |fields: &str| {
            format!(
                "version = 1\n[[keymap]]\nkeys = \"ctrl-alt-t\"\ncontext = \"Workspace\"\n{fields}\n[root]\ntabs = [{{ files = {{}} }}]"
            )
        };
        let layout = parse(&row(r#"actions = [
              { action = "workspace::NewTerminalIn", args = { group = "side" } },
              { action = "workspace::ToggleGroup", args = { group = "side" }, context = "Workspace && side.hidden" },
            ]"#));
        let steps = &layout.keymap[0].steps;
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].action, "workspace::NewTerminalIn");
        assert_eq!(steps[0].context, None);
        assert_eq!(
            steps[1].context.as_deref(),
            Some("Workspace && side.hidden")
        );

        let refused = |fields: &str, wanted: &str| {
            let err = Layout::parse(&row(fields)).expect_err("refused");
            assert!(err.contains(wanted), "{err}");
        };
        refused(
            "action = \"workspace::NewTerminal\"\nactions = [{ action = \"workspace::NewFiles\" }]",
            "`keymap[0]` has both `action` and `actions`",
        );
        refused("actions = []", "`keymap[0].actions` is empty");
        refused(
            "actions = [{ action = \"workspace::NewFiles\" }]\nargs = { group = \"a\" }",
            "`keymap[0].args`: a row of `actions` gives each its own `args`",
        );
        refused("", "`keymap[0]` runs nothing");
    }

    #[test]
    fn a_percentage_is_a_share_of_its_whole() {
        assert_eq!(Length::Percent(25.0).resolve(800.0), 200.0);
        assert_eq!(Length::Pixels(120.0).resolve(800.0), 120.0);
    }

    /// Each mistake is refused, and the message says where it is.
    #[test]
    fn mistakes_are_refused_with_where_they_are() {
        let cases = [
            (
                "version = 2\n[root]\ntabs = [{ terminal = {} }]",
                "version 2",
            ),
            (
                "version = 1\n[root]\ntabs = [{ terminal = {} }]\ncolour = 1",
                "colour",
            ),
            ("version = 1\n[root]\ntabs = []", "root.tabs"),
            (
                "version = 1\n[root]\nsize = 10\ntabs = [{ terminal = {} }]",
                "root.size",
            ),
            ("version = 1\n[root]\ntabs = [{}]", "root.tabs[0]"),
            (
                "version = 1\n[root]\ntabs = [{ files = {}, terminal = {} }]",
                "root.tabs[0]",
            ),
            (
                "version = 1\n[root]\ntabs = [{ files = { path = \"/\" } }]",
                "path",
            ),
            (
                "version = 1\n[root]\nsplit = \"horizontal\"\ntabs = [{ terminal = {} }]",
                "both",
            ),
            (
                "version = 1\n[root]\nsplit = \"horizontal\"",
                "no `children`",
            ),
            (
                "version = 1\n[root]\nsplit = \"sideways\"\nchildren = []",
                "sideways",
            ),
            (
                "version = 1\n[root]\nsplit = \"horizontal\"\nchildren = [{ size = \"60%\", tabs = [{ terminal = {} }] }, { size = \"50%\", tabs = [{ files = {} }] }]",
                "110%",
            ),
            (
                "version = 1\n[root]\nsplit = \"horizontal\"\nchildren = [{ size = \"wide\", tabs = [{ terminal = {} }] }]",
                "root.children[0].size",
            ),
            (
                "version = 1\nwindow = { width = -5 }\n[root]\ntabs = [{ terminal = {} }]",
                "window.width",
            ),
            (
                "version = 1\napp-id = \"\"\n[root]\ntabs = [{ terminal = {} }]",
                "app-id",
            ),
        ];
        for (text, needle) in cases {
            let message = error(text);
            assert!(
                message.contains(needle),
                "for {text:?}, expected the error to mention {needle:?}, got: {message}"
            );
        }
    }

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "termfiles-layout-test-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_named_layout_is_read_from_the_directory() {
        let dir = scratch_dir("named");
        std::fs::write(
            dir.join("terminal.toml"),
            "version = 1\napp-id = \"tt\"\n[root]\ntabs = [{ terminal = {} }]",
        )
        .unwrap();
        assert_eq!(
            resolve(Some("terminal"), Some(&dir)).unwrap().0.app_id,
            "tt"
        );
        assert_eq!(list(&dir).unwrap(), vec!["terminal".to_string()]);
    }

    #[test]
    fn a_missing_or_unusable_name_is_an_error() {
        let dir = scratch_dir("missing");
        assert!(
            resolve(Some("nope"), Some(&dir))
                .unwrap_err()
                .contains("no layout named")
        );
        assert!(
            resolve(Some(".hidden"), Some(&dir))
                .unwrap_err()
                .contains("not a layout name")
        );
    }

    /// Anything with a `/` in it is a path to a layout file, wherever it is,
    /// rather than a name looked up in the layouts directory.
    #[test]
    fn a_path_is_read_as_a_layout_file() {
        let dir = scratch_dir("path");
        let elsewhere = scratch_dir("path-elsewhere");
        std::fs::write(
            elsewhere.join("mine.toml"),
            "version = 1\napp-id = \"from-path\"\n[root]\ntabs = [{ files = {} }]",
        )
        .unwrap();
        let path = elsewhere.join("mine.toml");
        assert_eq!(
            resolve(Some(path.to_str().unwrap()), Some(&dir))
                .unwrap()
                .0
                .app_id,
            "from-path"
        );
        let missing = elsewhere.join("nope.toml");
        assert!(
            resolve(Some(missing.to_str().unwrap()), Some(&dir))
                .unwrap_err()
                .contains("no layout file at")
        );
    }

    #[test]
    fn with_no_name_default_toml_wins_over_the_builtin() {
        let dir = scratch_dir("default");
        assert_eq!(
            resolve(None, Some(&dir)).unwrap().0,
            Layout::parse(BUILTIN).unwrap(),
            "no default.toml: the built-in layout"
        );
        std::fs::write(
            dir.join("default.toml"),
            "version = 1\napp-id = \"mine\"\n[root]\ntabs = [{ files = {} }]",
        )
        .unwrap();
        assert_eq!(resolve(None, Some(&dir)).unwrap().0.app_id, "mine");
        std::fs::write(dir.join("default.toml"), "version = 1\n[root]\ntabs = []").unwrap();
        assert!(
            resolve(None, Some(&dir)).is_err(),
            "a broken default.toml is an error, not a silent fallback"
        );
    }

    // ---- [window.layer-shell] ----

    const TERMINAL_ROOT: &str = "[root]\ntabs = [{ terminal = {} }]\n";

    #[test]
    fn a_layer_shell_window_is_read() {
        use super::{Edge, Keyboard, LayerShell, ShellLayer};

        let layout = parse(&format!(
            r#"
            version = 1
            [window]
            height = "40%"
            [window.layer-shell]
            layer = "overlay"
            anchor = ["top", "left", "right"]
            keyboard = "exclusive"
            margin = [8, 0, 0, 0]
            exclusive-zone = 32
            namespace = "dropdown"
            {TERMINAL_ROOT}"#
        ));
        assert_eq!(layout.height, Some(Length::Percent(40.0)));
        assert_eq!(
            layout.layer_shell,
            Some(LayerShell {
                layer: ShellLayer::Overlay,
                anchor: vec![Edge::Top, Edge::Left, Edge::Right],
                keyboard: Keyboard::Exclusive,
                margin: [8.0, 0.0, 0.0, 0.0],
                exclusive_zone: Some(32.0),
                namespace: Some("dropdown".into()),
            })
        );
    }

    /// An empty `[window.layer-shell]` is a layer surface with every default.
    #[test]
    fn layer_shell_fields_have_defaults() {
        use super::{Keyboard, LayerShell, ShellLayer};

        let layout = parse(&format!(
            "version = 1\n[window.layer-shell]\n{TERMINAL_ROOT}"
        ));
        assert_eq!(
            layout.layer_shell,
            Some(LayerShell {
                layer: ShellLayer::Top,
                anchor: Vec::new(),
                keyboard: Keyboard::OnDemand,
                margin: [0.0; 4],
                exclusive_zone: None,
                namespace: None,
            })
        );
        assert_eq!(
            parse(BUILTIN).layer_shell,
            None,
            "an ordinary window by default"
        );
    }

    #[test]
    fn layer_shell_mistakes_are_refused() {
        let cases = [
            ("layer = \"middle\"", "middle"),
            ("anchor = [\"top\", \"top\"]", "twice"),
            ("anchor = [\"up\"]", "up"),
            ("keyboard = \"sometimes\"", "sometimes"),
            ("margin = [1, 2, 3]", "margin"),
            ("exclusive-zone = -2", "exclusive-zone"),
            ("namespace = \" \"", "namespace"),
            ("anchors = [\"top\"]", "anchors"),
        ];
        for (line, needle) in cases {
            let text = format!("version = 1\n[window.layer-shell]\n{line}\n{TERMINAL_ROOT}");
            let message = error(&text);
            assert!(
                message.contains(needle),
                "for {line:?}, expected the error to mention {needle:?}, got: {message}"
            );
        }
    }

    // ---- saving ----

    use super::{path_for_name, replace_root, write};

    fn nested_root() -> Node {
        let home = termfiles_files::home_dir().unwrap();
        Node::Split {
            axis: Axis::Horizontal,
            children: vec![
                (
                    Some(Length::Percent(30.5)),
                    Node::Tabs(Group::of(vec![Tab::files(home.clone())])),
                ),
                (
                    None,
                    Node::Split {
                        axis: Axis::Vertical,
                        children: vec![
                            (
                                Some(Length::Pixels(240.0)),
                                Node::Tabs(Group::of(vec![
                                    Tab::terminal(home.join("src"), Some("/bin/bash")),
                                    Tab::terminal(PathBuf::from("/tmp/a \"quoted\" dir"), None),
                                ])),
                            ),
                            (None, Node::Tabs(Group::of(vec![Tab::files("/")]))),
                        ],
                    },
                ),
            ],
        }
    }

    /// What is saved reads back as the same arrangement.
    #[test]
    fn a_saved_root_reads_back_the_same() {
        let text = replace_root(BUILTIN, &nested_root()).unwrap();
        assert_eq!(parse(&text).root, nested_root(), "saved as:\n{text}");
        assert!(
            text.contains("dir = \"~/src\""),
            "a directory under home is spelled with `~`:\n{text}"
        );
        let single = Node::Tabs(Group::of(vec![Tab::files("/")]));
        assert_eq!(parse(&replace_root(BUILTIN, &single).unwrap()).root, single);

        let linked = Node::Tabs(Group::of(vec![
            Tab {
                link: Some("1".into()),
                ..Tab::files("/")
            },
            Tab {
                link: Some("1".into()),
                ..Tab::terminal("/", None)
            },
        ]));
        let text = replace_root(BUILTIN, &linked).unwrap();
        assert_eq!(parse(&text).root, linked, "saved as:\n{text}");
    }

    /// A link name is read on either kind of pane, and has to be on two or
    /// more; the error says where the lone one is.
    #[test]
    fn a_link_joins_two_panes_or_more() {
        let layout = |a: &str, b: &str| {
            format!(
                r#"
                version = 1
                [root]
                split = "horizontal"
                children = [
                  {{ tabs = [{{ files = {{ {a} }} }}] }},
                  {{ tabs = [{{ terminal = {{ {b} }} }}] }},
                ]
                "#
            )
        };
        let Node::Split { children, .. } = Layout::parse(&layout(r#"link = "x""#, r#"link = "x""#))
            .unwrap()
            .root
        else {
            panic!("a split");
        };
        let links: Vec<_> = children
            .iter()
            .map(|(_, node)| match node {
                Node::Tabs(Group { tabs, .. }) => tabs[0].link.clone(),
                Node::Split { .. } => None,
            })
            .collect();
        assert_eq!(links, [Some("x".to_string()), Some("x".to_string())]);

        let err = Layout::parse(&layout(r#"link = "x""#, r#"link = "y""#)).unwrap_err();
        assert!(
            err.contains("`root.children[0].tabs[0].files.link`") && err.contains("\"x\""),
            "{err}"
        );
        let err = Layout::parse(&layout(r#"link = " ""#, "")).unwrap_err();
        assert!(
            err.contains("`root.children[0].tabs[0].files.link` is empty"),
            "{err}"
        );
    }

    /// `attached-to` and `sends-to` name a pane by its `name`: one that is
    /// there, not the pane itself, and no two panes share a name. A file pane
    /// has no shell, and `send` needs a `sends-to`.
    #[test]
    fn attachments_and_sends_name_other_panes() {
        let layout = |a: &str, b: &str| {
            format!(
                r#"
                version = 1
                [root]
                split = "horizontal"
                children = [
                  {{ tabs = [{{ files = {{ {a} }} }}] }},
                  {{ tabs = [{{ terminal = {{ {b} }} }}] }},
                ]
                "#
            )
        };
        let read = Layout::parse(&layout(r#"attached-to = ["t"]"#, r#"name = "t""#)).unwrap();
        let Node::Split { children, .. } = read.root else {
            panic!("a split");
        };
        let tabs: Vec<_> = children
            .iter()
            .filter_map(|(_, node)| match node {
                Node::Tabs(Group { tabs, .. }) => {
                    Some((tabs[0].name.clone(), tabs[0].attached_to.clone()))
                }
                Node::Split { .. } => None,
            })
            .collect();
        assert_eq!(
            tabs,
            [
                (None, vec!["t".to_string()]),
                (Some("t".to_string()), vec![])
            ]
        );

        let refused = |a: &str, b: &str, wanted: &str| {
            let err = Layout::parse(&layout(a, b)).expect_err("refused");
            assert!(err.contains(wanted), "{err}");
        };
        refused(
            r#"attached-to = ["x"]"#,
            r#"name = "t""#,
            "`root.children[0].tabs[0].files.attached-to[0]`: no pane is named \"x\"",
        );
        refused(
            r#"name = "t""#,
            r#"name = "t""#,
            "`root.children[1].tabs[0].terminal.name`: another pane is named \"t\"",
        );
        refused(r#"name = "f", attached-to = ["f"]"#, "", "is this pane");
        refused(
            r#"attached-to = [""]"#,
            "",
            "`root.children[0].tabs[0].files.attached-to[0]` is empty",
        );
        refused(r#"shell = "/bin/sh""#, "", "a file pane runs no shell");
        refused(
            r#"sends-to = ["x"]"#,
            r#"name = "t""#,
            "`root.children[0].tabs[0].files.sends-to[0]`: no pane is named \"x\"",
        );
        refused(
            r#"send = "last-focused""#,
            "",
            "`root.children[0].tabs[0].files.send` says which panes a move reaches",
        );
        refused(r#"send = "some""#, "", "unknown variant");

        let root = Node::Tabs(Group::of(vec![
            Tab {
                attached_to: vec!["1".into()],
                ..Tab::files("/")
            },
            Tab {
                name: Some("1".into()),
                ..Tab::terminal("/", None)
            },
        ]));
        let text = super::replace_root(BUILTIN, &root).unwrap();
        assert_eq!(parse(&text).root, root, "saved as:\n{text}");
    }

    /// Only `[root]` is rewritten: the rest of the file, comments included,
    /// stays as the user wrote it.
    #[test]
    fn saving_keeps_the_rest_of_the_file() {
        let base = "# my dropdown\nversion = 1\napp-id = \"drop\" # its own app\n\n[root]\n# old arrangement\ntabs = [{ files = {} }]\n\n[window.layer-shell]\nlayer = \"overlay\"\n";
        let text = replace_root(base, &nested_root()).unwrap();
        let layout = parse(&text);
        assert_eq!(layout.app_id, "drop");
        assert!(layout.layer_shell.is_some());
        assert_eq!(layout.root, nested_root());
        assert!(text.starts_with("# my dropdown\n"), "saved as:\n{text}");
        assert!(text.contains("# its own app"), "saved as:\n{text}");
        assert!(!text.contains("old arrangement"), "saved as:\n{text}");
    }

    #[test]
    fn a_layout_is_saved_by_name_and_replaced_whole() {
        let dir = scratch_dir("save");
        assert!(path_for_name(&dir, "../escape").is_err());
        let path = path_for_name(&dir.join("layouts"), "mine").unwrap();
        write(&path, "version = 1\n[root]\ntabs = [{ files = {} }]\n").unwrap();
        write(
            &path,
            "version = 1\napp-id = \"second\"\n[root]\ntabs = [{ files = {} }]\n",
        )
        .unwrap();
        assert_eq!(
            resolve(Some("mine"), Some(&dir.join("layouts")))
                .unwrap()
                .0
                .app_id,
            "second"
        );
        assert_eq!(
            list(&dir.join("layouts")).unwrap(),
            vec!["mine".to_string()]
        );
    }

    /// With nothing named and no `default.toml`, saving goes to
    /// `default.toml`: the file the same command line reads next time.
    #[test]
    fn the_builtin_layout_saves_to_default_toml() {
        let dir = scratch_dir("builtin-source");
        let (_, source) = resolve(None, Some(&dir)).unwrap();
        assert_eq!(source.path, Some(dir.join("default.toml")));
        assert_eq!(parse(&source.text), parse(BUILTIN));
    }
}
