//! A layout back to text: the `[root]` of what is on screen, written into
//! the file it came from in place of the old one.

use std::path::Path;

use super::*;
use crate::IsIcon;

/// `base` with its `[root]` replaced by `root`, and everything else — the
/// version, `app-id`, `[window]`, comments — left as it was written.
///
/// The result is read back before it is handed out, an icon checked by
/// `is_icon`, so a save can never write a file that would refuse to start.
/// A directory under `home` is written from `~`.
pub fn replace_root(
    base: &str,
    root: &Node,
    is_icon: IsIcon,
    home: Option<&Path>,
) -> Result<String, String> {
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
    text.push_str(&root_fields(root, home));
    Layout::parse(&text, is_icon, home)?;
    Ok(text)
}

/// The root's own keys, one per line, as `[root]` holds them.
fn root_fields(root: &Node, home: Option<&Path>) -> String {
    match root {
        Node::Tabs(group) => group_fields(group, "", home)
            .into_iter()
            .map(|field| format!("{field}\n"))
            .collect(),
        Node::Split { axis, children } => {
            format!(
                "split = {}\nchildren = {}\n",
                axis_value(*axis),
                children_value(children, "", home)
            )
        }
    }
}

/// A split's children, one per line, nested splits indented under them.
fn children_value(
    children: &[(Option<Length>, Node)],
    indent: &str,
    home: Option<&Path>,
) -> String {
    let inner = format!("{indent}  ");
    let mut text = String::from("[\n");
    for (size, node) in children {
        let mut fields = Vec::new();
        if let Some(size) = size {
            fields.push(format!("size = {}", length_value(*size)));
        }
        fields.extend(node_fields(node, &inner, home));
        text.push_str(&format!("{inner}{{ {} }},\n", fields.join(", ")));
    }
    text.push_str(indent);
    text.push(']');
    text
}

/// The keys of a node inside another, what it holds indented under `indent`.
fn node_fields(node: &Node, indent: &str, home: Option<&Path>) -> Vec<String> {
    match node {
        Node::Tabs(group) => group_fields(group, indent, home),
        Node::Split { axis, children } => vec![
            format!("split = {}", axis_value(*axis)),
            format!("children = {}", children_value(children, indent, home)),
        ],
    }
}

/// A tab group's keys: its name and whether it is kept, and the rest, when
/// it has any, then its tabs.
fn group_fields(group: &Group, indent: &str, home: Option<&Path>) -> Vec<String> {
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
    if let Some(icon) = &group.icon {
        fields.push(format!("icon = {}", string_value(icon)));
    }
    if group.immutable {
        fields.push("immutable = true".to_string());
    }
    if group.focus {
        fields.push("focus = true".to_string());
    }
    // The first tab is shown unless another is marked shown.
    let shown = (group.shown != 0).then_some(group.shown);
    fields.push(format!(
        "tabs = {}",
        tabs_value(&group.tabs, shown, indent, home)
    ));
    fields
}

/// The tabs, the one at `shown` saying it is the one shown: on one line, unless
/// one of them is a combined tab.
fn tabs_value(
    tabs: &[GroupTab],
    shown: Option<usize>,
    indent: &str,
    home: Option<&Path>,
) -> String {
    let inner = format!("{indent}  ");
    let values: Vec<String> = { tabs.iter().enumerate() }
        .map(|(ix, tab)| {
            let shown = shown == Some(ix);
            match tab {
                GroupTab::Pane(tab) => pane_value(tab, shown, home),
                GroupTab::Combined(node) => {
                    let mut fields = Vec::new();
                    if shown {
                        fields.push("shown = true".to_string());
                    }
                    fields.extend(node_fields(node, &inner, home));
                    format!("{{ {} }}", fields.join(", "))
                }
            }
        })
        .collect();
    if tabs.iter().all(|tab| tab.pane().is_some()) {
        return format!("[{}]", values.join(", "));
    }
    let lines: String = { values.iter() }
        .map(|value| format!("{inner}{value},\n"))
        .collect();
    format!("[\n{lines}{indent}]")
}

/// A pane as a tab, saying whether it is the one `shown`.
fn pane_value(tab: &Tab, shown: bool, home: Option<&Path>) -> String {
    let mut fields = Vec::new();
    match &tab.pane {
        Pane::Files { dir, view } => {
            fields.push(dir_field(dir, home));
            fields.extend(view_fields(view));
        }
        Pane::Terminal { dir, shell } => {
            fields.push(dir_field(dir, home));
            if let Some(shell) = shell {
                fields.push(format!("shell = {}", string_value(shell)));
            }
        }
        Pane::Preview { path: Some(start) } => fields.push(format!(
            "path = {}",
            match start {
                StartPath::Arg(arg) => arg_value(*arg),
                StartPath::Given(path) => dir_value(path, home),
            }
        )),
        Pane::FileLog | Pane::Chosen | Pane::Preview { path: None } | Pane::Places => {}
    }
    if let Some(link) = &tab.link {
        fields.push(format!("link = {}", string_value(link)));
    }
    if let Some(name) = &tab.name {
        fields.push(format!("name = {}", string_value(name)));
    }
    let names_value = |names: &[String]| {
        let names: Vec<String> = names.iter().map(|name| string_value(name)).collect();
        format!("[{}]", names.join(", "))
    };
    for (key, names) in [
        ("attached-to", &tab.attached_to),
        ("attached-to-all", &tab.attached_to_all),
    ] {
        if !names.is_empty() {
            fields.push(format!("{key} = {}", names_value(names)));
        }
    }
    let feeds: Vec<String> = tab
        .feeds
        .iter()
        .filter(|feed| !feed.to.is_empty())
        .map(|feed| {
            let only = if feed.last_focused {
                ", only = \"last-focused\""
            } else {
                ""
            };
            format!(
                "{{ {} = {}{only} }}",
                feed.what.key(),
                names_value(&feed.to)
            )
        })
        .collect();
    if !feeds.is_empty() {
        fields.push(format!("feeds = [{}]", feeds.join(", ")));
    }
    if shown {
        fields.push("shown = true".to_string());
    }
    if fields.is_empty() {
        format!("{{ {} = {{}} }}", tab.kind())
    } else {
        format!("{{ {} = {{ {} }} }}", tab.kind(), fields.join(", "))
    }
}

/// A file pane's keys for how it shows its rows, those it says.
fn view_fields(view: &FilesView) -> Vec<String> {
    let mut fields = Vec::new();
    if let Some(arrangement) = view.arrangement {
        fields.push(format!("view = {}", string_value(arrangement.name())));
    }
    if let Some(show) = view.show_hidden {
        fields.push(format!("show-hidden = {show}"));
    }
    let by = view
        .sort_by
        .map(|key| format!("by = {}", string_value(key.name())));
    let reverse = view
        .sort_reverse
        .map(|reverse| format!("reverse = {reverse}"));
    let sort: Vec<String> = by.into_iter().chain(reverse).collect();
    if !sort.is_empty() {
        fields.push(format!("sort = {{ {} }}", sort.join(", ")));
    }
    if let Some(columns) = view.columns {
        let names: Vec<String> = columns.names().into_iter().map(string_value).collect();
        fields.push(format!("columns = [{}]", names.join(", ")));
    }
    if let Some(preview) = view.preview {
        fields.push(format!("preview-column = {preview}"));
    }
    fields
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

/// Where a pane starts, under the key it was given with: `dir`, or
/// `default-dir`.
fn dir_field(dir: &PaneDir, home: Option<&Path>) -> String {
    let key = if dir.is_fixed() { "dir" } else { "default-dir" };
    match dir {
        // The command line's path, as written: a template still.
        PaneDir::Arg(arg) => {
            let mut field = format!("{key} = {}", arg_value(arg.arg));
            if let Some(fallback) = &arg.fallback {
                field.push_str(&format!(", default-dir = {}", dir_value(fallback, home)));
            }
            field
        }
        PaneDir::Fixed(path) | PaneDir::Default(path) => {
            format!("{key} = {}", dir_value(path, home))
        }
    }
}

/// The command line's path `arg`, as a layout names it: `"$args.N"`.
fn arg_value(arg: usize) -> String {
    string_value(&format!("$args.{arg}"))
}

/// A directory as a layout spells it: under the home directory with `~`, so
/// the file still works for another user or a moved home.
fn dir_value(dir: &Path, home: Option<&Path>) -> String {
    string_value(&termfiles_files_protocol::home_relative(dir, home))
}

fn string_value(text: &str) -> String {
    toml_edit::Value::from(text).to_string().trim().to_string()
}
