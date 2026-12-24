//! Reading a layout's TOML, and checking it: every mistake is an error
//! naming where it is (see the module above).

use serde::Deserialize;
use std::path::Path;

use termfiles_files_protocol::{expand_user_path, home_or_root};

use crate::IsIcon;
use crate::keymap::{Binding, StepRow};
use crate::settings::{Column, SortBy, ViewName, columns_of};

use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawLayout {
    version: u32,
    app_id: Option<String>,
    #[serde(default)]
    args: Vec<ArgKind>,
    window: Option<RawWindow>,
    root: RawNode,
    #[serde(default)]
    keymap: Vec<RawBinding>,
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
    icon: Option<String>,
    immutable: Option<bool>,
    focus: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTab {
    files: Option<RawPane>,
    terminal: Option<RawPane>,
    log: Option<RawPane>,
    chosen: Option<RawPane>,
    preview: Option<RawPane>,
    places: Option<RawPane>,
    // A combined tab's: a node's keys, but for `size`.
    split: Option<Axis>,
    children: Option<Vec<RawNode>>,
    tabs: Option<Vec<RawTab>>,
    name: Option<String>,
    keep: Option<bool>,
    hidden: Option<bool>,
    #[serde(rename = "hide-empty")]
    hide_empty: Option<bool>,
    icon: Option<String>,
    immutable: Option<bool>,
    focus: Option<bool>,
    /// The tab its group shows at first, for a combined tab; a pane has its
    /// own.
    shown: Option<bool>,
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
    default_dir: Option<String>,
    /// What a preview shows at the start.
    path: Option<String>,
    shell: Option<String>,
    link: Option<String>,
    name: Option<String>,
    #[serde(default)]
    attached_to: Vec<String>,
    #[serde(default)]
    attached_to_all: Vec<String>,
    #[serde(default)]
    feeds: Vec<RawFeed>,
    // The keys `feeds` replaced, read only to say so.
    sends_to: Option<toml::Value>,
    send: Option<toml::Value>,
    /// The tab its group shows at first.
    shown: Option<bool>,
    // How a file pane shows its rows, as `[files]` says it for a new one.
    view: Option<ViewName>,
    show_hidden: Option<bool>,
    sort: Option<RawSort>,
    columns: Option<Vec<Column>>,
    preview_column: Option<bool>,
}

/// A file pane's `sort`, as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawSort {
    by: Option<SortBy>,
    reverse: Option<bool>,
}

/// One of a pane's `feeds`, as written: what it feeds (`dir` or `cursor`,
/// naming the panes), and to which of them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawFeed {
    dir: Option<Vec<String>>,
    cursor: Option<Vec<String>>,
    only: Option<Only>,
}

/// Which of the panes a feed names are fed, past every one of them.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Only {
    /// The one focused last.
    LastFocused,
}

impl Layout {
    /// Read a layout file's text, an icon checked by `is_icon`, and `~`
    /// as `home`. The error names the first mistake, and where it is.
    pub fn parse(text: &str, is_icon: IsIcon, home: Option<&Path>) -> Result<Layout, String> {
        let reading = Reading { is_icon, home };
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
        let root = node(raw.root, "root", reading)?;
        check_tabs(&root)?;
        check_args(&root, &raw.args)?;
        let keymap = raw
            .keymap
            .into_iter()
            .enumerate()
            .map(|(ix, row)| binding(row, &format!("keymap[{ix}]")))
            .collect::<Result<_, _>>()?;
        Ok(Layout {
            args: raw.args,
            app_id,
            width,
            height,
            layer_shell,
            root,
            keymap,
        })
    }
}

/// One group at most takes focus at start (`focus`), and it can be seen then:
/// no combined tab it is in is behind another, or in a hidden group.
fn check_focus(root: &Node) -> Result<(), String> {
    let mut found = false;
    root.each_group("root", &mut |group, at| {
        if group.focus && std::mem::replace(&mut found, true) {
            return Err(format!(
                "`{at}.focus`: another group takes focus at start already"
            ));
        }
        for (ix, tab) in group.tabs.iter().enumerate() {
            let GroupTab::Combined(node) = tab else {
                continue;
            };
            if ix != group.shown || group.hidden {
                node.each_group(&format!("{at}.tabs[{ix}]"), &mut |inner, at| {
                    if inner.focus {
                        return Err(format!(
                            "`{at}.focus`: the tab the group is in is not shown to take focus"
                        ));
                    }
                    Ok(())
                })?;
            }
        }
        Ok(())
    })
}

/// No two tab groups have the same `name`, since a key binding finds a group
/// by it.
fn check_group_names(root: &Node) -> Result<(), String> {
    let mut seen: Vec<&str> = Vec::new();
    root.each_group("root", &mut |group, at| {
        if let Some(name) = &group.name {
            if seen.contains(&name.as_str()) {
                return Err(format!(
                    "`{at}.name`: another group is named {name:?} already"
                ));
            }
            seen.push(name);
        }
        Ok(())
    })
}

/// The checks that need the whole layout: every link name is on two panes
/// or more (one alone links nothing, and is most likely a misspelling of
/// another), no two panes have the same `name`, and every `attached-to`,
/// `attached-to-all` and
/// `feeds` entry names another pane, one that takes what is fed.
fn check_tabs(root: &Node) -> Result<(), String> {
    check_group_names(root)?;
    check_focus(root)?;
    let mut tabs: Vec<(&Tab, String)> = Vec::new();
    root.each_tab("root", &mut |tab, at| {
        tabs.push((tab, at.to_string()));
        Ok(())
    })?;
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
    let named = |to: &String| {
        tabs.iter()
            .find(|(other, _)| other.name.as_ref() == Some(to))
            .map(|(other, _)| *other)
    };
    for (tab, at) in &tabs {
        for (ix, to) in tab.attached_to_all.iter().enumerate() {
            if tab.attached_to.contains(to) {
                return Err(format!(
                    "`{at}.attached-to-all[{ix}]`: {to:?} is in `attached-to` too; \
                     the pane closes either as soon as it does, or once all have"
                ));
            }
        }
        let attached = [
            ("attached-to".to_string(), None, &tab.attached_to),
            ("attached-to-all".to_string(), None, &tab.attached_to_all),
        ];
        let lists = attached
            .into_iter()
            .chain(tab.feeds.iter().enumerate().map(|(ix, feed)| {
                (
                    format!("feeds[{ix}].{}", feed.what.key()),
                    Some(feed.what),
                    &feed.to,
                )
            }));
        for (key, fed, names) in lists {
            for (ix, to) in names.iter().enumerate() {
                if tab.name.as_ref() == Some(to) {
                    return Err(format!(
                        "`{at}.{key}[{ix}]`: {to:?} is this pane; it can only name others"
                    ));
                }
                let Some(other) = named(to) else {
                    return Err(format!("`{at}.{key}[{ix}]`: no pane is named {to:?}"));
                };
                let kind = other.pane.kind();
                if let Some(what) = fed
                    && !kind.takes(what)
                {
                    return Err(format!(
                        "`{at}.{key}[{ix}]`: {to:?} is {}, which takes no `{}` fed; {} does",
                        kind.named(),
                        what.key(),
                        PaneKind::takers(what)
                    ));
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

/// What reading a layout is given besides its text: how to tell an icon,
/// and the home `~` names.
#[derive(Clone, Copy)]
struct Reading<'a> {
    is_icon: IsIcon,
    home: Option<&'a Path>,
}

/// The node at `at`: a split of children, or a group of tabs.
fn node(mut raw: RawNode, at: &str, reading: Reading<'_>) -> Result<Node, String> {
    if raw.tabs.is_none() {
        refuse_group_keys(&raw, at)?;
    }
    match (raw.split.take(), raw.children.take(), raw.tabs.take()) {
        (Some(axis), Some(children), None) => split(axis, children, at, reading),
        (None, None, Some(tabs)) => group(raw, tabs, at, reading),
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

/// Refuse what only a tab group can have on the node at `at`, which has no
/// tabs.
fn refuse_group_keys(raw: &RawNode, at: &str) -> Result<(), String> {
    for (given, key, why) in [
        (raw.name.is_some(), "name", "only a tab group has a name"),
        (raw.keep.is_some(), "keep", "only a tab group can be kept"),
        (
            raw.hide_empty.is_some(),
            "hide-empty",
            "only a tab group can be hidden",
        ),
        (
            raw.hidden.is_some(),
            "hidden",
            "only a tab group can be hidden",
        ),
        (
            raw.immutable.is_some(),
            "immutable",
            "only a tab group can be immutable",
        ),
        (
            raw.icon.is_some(),
            "icon",
            "only a tab group has a button in the bar",
        ),
        (raw.focus.is_some(), "focus", "only a tab group takes focus"),
    ] {
        if given {
            return Err(format!("`{at}.{key}`: {why}"));
        }
    }
    Ok(())
}

/// The split at `at` along `axis`: each of its `children` with the size it
/// asks for, the percentages adding up to the whole at most.
fn split(
    axis: Axis,
    children: Vec<RawNode>,
    at: &str,
    reading: Reading<'_>,
) -> Result<Node, String> {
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
        built.push((size, node(child, &child_at, reading)?));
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

/// The tab group at `at` holding `tabs`, the rest of it in `raw`.
fn group(raw: RawNode, tabs: Vec<RawTab>, at: &str, reading: Reading<'_>) -> Result<Node, String> {
    if let Some(icon) = &raw.icon {
        crate::check_icon(icon, &format!("{at}.icon"), reading.is_icon)?;
    }
    let name = tab_name(raw.name, &format!("{at}.name"))?;
    if let Some(name) = &name
        && !super::is_group_name(name)
    {
        return Err(format!(
            "`{at}.name`: {name:?} has to be letters, digits and `_` only, to be used in a key binding's condition"
        ));
    }
    let keep = raw.keep.unwrap_or(false);
    let hidden = raw.hidden.unwrap_or(false);
    let hide_empty = raw.hide_empty.unwrap_or(false);
    if tabs.is_empty() && !keep {
        return Err(format!(
            "`{at}.tabs` is empty: only a group with `keep = true` can start with none"
        ));
    }
    let mut shown = None;
    let mut built = Vec::with_capacity(tabs.len());
    for (ix, raw) in tabs.into_iter().enumerate() {
        let tab_at = format!("{at}.tabs[{ix}]");
        let (tab, is_shown) = group_tab(raw, &tab_at, reading)?;
        if is_shown {
            if shown.is_some() {
                let at = match &tab {
                    GroupTab::Pane(pane) => format!("{tab_at}.{}", pane.kind()),
                    GroupTab::Combined(_) => tab_at,
                };
                return Err(format!(
                    "`{at}.shown`: another tab of the group is shown already; a group shows one"
                ));
            }
            shown = Some(ix);
        }
        built.push(tab);
    }
    let tabs = built;
    let focus = raw.focus.unwrap_or(false);
    if focus && hidden {
        return Err(format!(
            "`{at}.focus`: a hidden group is not shown to take focus"
        ));
    }
    if focus && tabs.is_empty() {
        return Err(format!("`{at}.focus`: the group has no tab to take focus"));
    }
    if hidden && name.is_none() && raw.icon.is_none() {
        return Err(format!(
            "`{at}.hidden`: a hidden group needs a `name`, for a key to show it by, or an `icon`, for its button in the bar"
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
        icon: raw.icon,
        immutable: raw.immutable.unwrap_or(false),
        shown: shown.unwrap_or(0),
        focus,
    }))
}

/// A name a tab gives (`link`, `name`, an `attached-to` entry), which must not
/// be empty.
fn tab_name(raw: Option<String>, at: &str) -> Result<Option<String>, String> {
    match raw {
        Some(name) if name.trim().is_empty() => Err(format!("`{at}` is empty")),
        name => Ok(name),
    }
}

/// What a pane of `kind` is called, for a kind in no directory.
/// Which of the command line's paths `text`, the value at `at`, names, if it
/// names one: `"$args.N"`, counting from 0. Anything else starting with
/// `$args` is a mistake; any other text is a path written out.
fn arg_of(text: &str, at: &str) -> Result<Option<usize>, String> {
    let Some(rest) = text.strip_prefix("$args") else {
        return Ok(None);
    };
    rest.strip_prefix('.')
        .and_then(|number| number.parse::<usize>().ok())
        .map(Some)
        .ok_or_else(|| {
            format!(
                "`{at}` is {text:?}: one of the command line's paths is written \
                 \"$args.N\", N counting from 0"
            )
        })
}

/// Every `"$args.N"` names one of `args`, and one that fits: a `dir` or a
/// `default-dir` a folder (`"dir"`); a preview's `path` any.
fn check_args(root: &Node, args: &[ArgKind]) -> Result<(), String> {
    root.each_tab("root", &mut |tab, at| {
        let (key, arg, wants_dir) = match &tab.pane {
            Pane::Files {
                dir: PaneDir::Arg(arg),
                ..
            }
            | Pane::Terminal {
                dir: PaneDir::Arg(arg),
                ..
            } => (if arg.fixed { "dir" } else { "default-dir" }, arg.arg, true),
            Pane::Preview {
                path: Some(StartPath::Arg(arg)),
            } => ("path", *arg, false),
            _ => return Ok(()),
        };
        let Some(kind) = args.get(arg) else {
            return Err(format!(
                "`{at}.{key}` is \"$args.{arg}\", but `args` names {} path{}",
                args.len(),
                if args.len() == 1 { "" } else { "s" }
            ));
        };
        if wants_dir && *kind != ArgKind::Dir {
            return Err(format!(
                "`{at}.{key}` is \"$args.{arg}\", a {}, where a folder goes: \
                 `args[{arg}]` would be \"dir\"",
                kind.key()
            ));
        }
        Ok(())
    })
}

fn no_dir(kind: &str) -> Option<&'static str> {
    match kind {
        "log" => Some("a file log"),
        "chosen" => Some("a chosen pane"),
        "preview" => Some("a preview pane"),
        "places" => Some("a places pane"),
        _ => None,
    }
}

/// The tab at `at`, a pane or a combined tab, and whether it is the one its
/// group shows at first.
fn group_tab(mut raw: RawTab, at: &str, reading: Reading<'_>) -> Result<(GroupTab, bool), String> {
    let shown = raw.shown.take();
    let node = RawNode {
        size: None,
        split: raw.split.take(),
        children: raw.children.take(),
        tabs: raw.tabs.take(),
        name: raw.name.take(),
        keep: raw.keep.take(),
        hidden: raw.hidden.take(),
        hide_empty: raw.hide_empty.take(),
        icon: raw.icon.take(),
        immutable: raw.immutable.take(),
        focus: raw.focus.take(),
    };
    let combined = node.split.is_some() || node.children.is_some() || node.tabs.is_some();
    if !combined {
        for (key, given) in [("shown", shown.is_some()), ("name", node.name.is_some())] {
            if given {
                return Err(format!(
                    "`{at}.{key}`: a pane's `{key}` goes with its other keys, as in \
                     `files = {{ {key} = ... }}`"
                ));
            }
        }
        refuse_group_keys(&node, at)?;
        let (tab, shown) = tab(raw, at, reading.home)?;
        return Ok((GroupTab::Pane(tab), shown));
    }
    if let Some(kind) = given_panes(raw).first().map(|(kind, _)| *kind) {
        return Err(format!(
            "`{at}` has both `{kind}` and groups of its own: a tab is one or the other"
        ));
    }
    let node = self::node(node, at, reading)?;
    Ok((GroupTab::Combined(node), shown.unwrap_or(false)))
}

/// The panes a tab is given, each with the key it is under: one, unless the
/// tab is a mistake.
fn given_panes(raw: RawTab) -> Vec<(&'static str, RawPane)> {
    [
        ("files", raw.files),
        ("terminal", raw.terminal),
        ("log", raw.log),
        ("chosen", raw.chosen),
        ("preview", raw.preview),
        ("places", raw.places),
    ]
    .into_iter()
    .filter_map(|(kind, pane)| Some((kind, pane?)))
    .collect()
}

/// A pane, and whether its tab is the one its group shows at first.
fn tab(raw: RawTab, at: &str, home: Option<&Path>) -> Result<(Tab, bool), String> {
    let mut given = given_panes(raw);
    let (kind, raw) = match given.len() {
        1 => given.remove(0),
        0 => {
            return Err(format!(
                "`{at}` is empty: a tab is `files = {{ ... }}`, `terminal = {{ ... }}`, `log = {{}}`, `chosen = {{}}`, `preview = {{}}` or `places = {{}}`, or groups of its own: `split` and `children`, or `tabs`"
            ));
        }
        _ => {
            return Err(format!(
                "`{at}` has both `{}` and `{}`: a tab is one pane",
                given[0].0, given[1].0
            ));
        }
    };
    let at = format!("{at}.{kind}");
    let old_key = [
        ("sends-to", raw.sends_to.is_some()),
        ("send", raw.send.is_some()),
    ]
    .into_iter()
    .find_map(|(key, given)| given.then_some(key));
    if let Some(key) = old_key {
        return Err(format!(
            "`{at}.{key}` is no more: write `feeds = [{{ dir = [\"name\", ...] }}]`, \
             with `only = \"last-focused\"` in it for what `send = \"last-focused\"` did"
        ));
    }
    // A file log, a chosen pane, a preview or a places pane is in no
    // directory, and follows none.
    if let Some(what) = no_dir(kind) {
        let refused = [
            ("dir", raw.dir.is_some()),
            ("default-dir", raw.default_dir.is_some()),
            ("shell", raw.shell.is_some()),
            ("link", raw.link.is_some()),
        ]
        .into_iter()
        .find_map(|(key, given)| given.then_some(key));
        if let Some(key) = refused {
            return Err(format!(
                "`{at}.{key}`: {what} is in no directory and follows none"
            ));
        }
    }
    // `~` expanded. With neither, home unless termfiles starts on a folder.
    // Either can be one of the command line's paths; `dir` that is one can
    // have a `default-dir` beside it, for when it is not given.
    let dir_arg = raw
        .dir
        .as_deref()
        .map(|dir| arg_of(dir, &format!("{at}.dir")))
        .transpose()?
        .flatten();
    let default_arg = raw
        .default_dir
        .as_deref()
        .map(|dir| arg_of(dir, &format!("{at}.default-dir")))
        .transpose()?
        .flatten();
    let dir = match (raw.dir, raw.default_dir) {
        (Some(_), Some(fallback)) if dir_arg.is_some() && default_arg.is_none() => {
            PaneDir::Arg(ArgDir {
                arg: dir_arg.unwrap_or_default(),
                fixed: true,
                fallback: Some(expand_user_path(&fallback, home)),
            })
        }
        (Some(_), Some(_)) => {
            return Err(format!(
                "`{at}` has both `dir` and `default-dir`: `dir` it starts in always, \
                 `default-dir` unless termfiles is started on a folder (or, beside \
                 `dir = \"$args.N\"`, when that path is not given)"
            ));
        }
        (Some(dir), None) => match dir_arg {
            Some(arg) => PaneDir::Arg(ArgDir {
                arg,
                fixed: true,
                fallback: None,
            }),
            None => PaneDir::Fixed(expand_user_path(&dir, home)),
        },
        (None, Some(dir)) => match default_arg {
            Some(arg) => PaneDir::Arg(ArgDir {
                arg,
                fixed: false,
                fallback: None,
            }),
            None => PaneDir::Default(expand_user_path(&dir, home)),
        },
        (None, None) => PaneDir::Default(home_or_root(home)),
    };
    let start_path = match raw.path {
        Some(_) if kind != "preview" => {
            return Err(format!(
                "`{at}.path`: only a preview pane shows a path at the start"
            ));
        }
        Some(path) => Some(match arg_of(&path, &format!("{at}.path"))? {
            Some(arg) => StartPath::Arg(arg),
            None => StartPath::Given(expand_user_path(&path, home)),
        }),
        None => None,
    };
    let view_key = [
        ("view", raw.view.is_some()),
        ("show-hidden", raw.show_hidden.is_some()),
        ("sort", raw.sort.is_some()),
        ("columns", raw.columns.is_some()),
        ("preview-column", raw.preview_column.is_some()),
    ]
    .into_iter()
    .find_map(|(key, given)| given.then_some(key));
    if kind != "files"
        && let Some(key) = view_key
    {
        return Err(format!(
            "`{at}.{key}`: only a file pane shows a directory's rows"
        ));
    }
    let pane = match kind {
        "files" if raw.shell.is_some() => {
            return Err(format!("`{at}.shell`: a file pane runs no shell"));
        }
        "files" => Pane::Files {
            dir,
            view: FilesView {
                arrangement: raw.view.map(Arrangement::from),
                show_hidden: raw.show_hidden,
                sort_by: raw
                    .sort
                    .as_ref()
                    .and_then(|sort| sort.by)
                    .map(SortKey::from),
                sort_reverse: raw.sort.as_ref().and_then(|sort| sort.reverse),
                columns: raw.columns.as_deref().map(columns_of),
                preview: raw.preview_column,
            },
        },
        "log" => Pane::FileLog,
        "chosen" => Pane::Chosen,
        "preview" => Pane::Preview { path: start_path },
        "places" => Pane::Places,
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
    let attached_to_all = names(raw.attached_to_all, "attached-to-all")?;
    let mut feeds = Vec::new();
    for (ix, feed) in raw.feeds.into_iter().enumerate() {
        let at = format!("{at}.feeds[{ix}]");
        let (what, to) = match (feed.dir, feed.cursor) {
            (Some(to), None) => (Feed::Dir, to),
            (None, Some(to)) => (Feed::Cursor, to),
            _ => {
                return Err(format!(
                    "`{at}` feeds `dir` or `cursor`, and one of them: the panes it names"
                ));
            }
        };
        let kind = pane.kind();
        if !kind.feeds(what) {
            return Err(format!(
                "`{at}.{}`: {} has no `{}` to feed",
                what.key(),
                kind.named(),
                what.key()
            ));
        }
        if to.is_empty() {
            return Err(format!("`{at}.{}` names no pane", what.key()));
        }
        feeds.push(FeedTo {
            what,
            to: names(to, &format!("feeds[{ix}].{}", what.key()))?,
            last_focused: matches!(feed.only, Some(Only::LastFocused)),
        });
    }
    let tab = Tab {
        pane,
        link: tab_name(raw.link, &format!("{at}.link"))?,
        name: tab_name(raw.name, &format!("{at}.name"))?,
        attached_to,
        attached_to_all,
        feeds,
    };
    Ok((tab, raw.shown.unwrap_or(false)))
}
