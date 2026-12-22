//! Saving the arrangement on screen as a layout.

use std::path::PathBuf;

use gpui::{App, Axis, Context, EntityId, Window};
use gpui_kit::component::dock::{
    DockArea, DockPlacement, PaneNode, PaneRef, PanelId, PanelInfo, PanelState,
};

use termfiles_protocol::work::Command;

use crate::layout;
use crate::work::Core;

use super::attach::{Attachments, When};
use super::dock::groups::Groups;
use super::dock::shared::DockShared;
use super::feeds::{Feeds, Reach};
use super::link::Link;
use super::panel::Panel;
use super::workspace::Workspace;
use termfiles_files_ui::home_dir;

/// What saving the layout needs.
#[derive(Default)]
pub struct Saving {
    /// The layout this window started from; "Save Layout" writes over it.
    /// `None` when the workspace was not built from a file (the tests).
    pub source: Option<layout::Source>,
    /// Where "Save Layout As" puts a named layout.
    pub layouts_dir: Option<PathBuf>,
}

/// A pane's link, while it has another member to follow, by its number:
/// [`name_tabs`] turns these into the names a layout keeps.
fn link_id(link: Option<&Link>, me: EntityId) -> Option<String> {
    let link = link?;
    link.is_live(me).then(|| link.id.to_string())
}

/// Give the tabs in `root` the names a layout keeps, in place of the ids
/// [`layout_tab`] put there.
///
/// Links are named 1, 2, ... in reading order, so a save does not depend on
/// how many this run has made, and one left on a single pane is dropped:
/// its others are floating, which a layout leaves out. The same goes for
/// attachments and feeds: a pane is named only if another is attached to it
/// or feeds it, the names numbered the same way, and one to a floating
/// pane is dropped. A pane its layout gave a name (`given`, by id) keeps it,
/// for the keys that name it; the numbers skip those names.
fn name_tabs(root: &mut layout::Node, given: impl Fn(&str) -> Option<String>) {
    // In reading order: each link id with how many panes have it, and each
    // pane's id.
    let mut links: Vec<(String, usize)> = Vec::new();
    let mut panes: Vec<String> = Vec::new();
    root.each_tab_mut(&mut |tab| {
        if let Some(id) = &tab.link {
            match links.iter_mut().find(|(each, _)| each == id) {
                Some((_, count)) => *count += 1,
                None => links.push((id.clone(), 1)),
            }
        }
        panes.extend(tab.name.clone());
    });
    let mut targets: Vec<String> = Vec::new();
    root.each_tab_mut(&mut |tab| {
        tab.attached_to.retain(|to| panes.contains(to));
        tab.attached_to_all.retain(|to| panes.contains(to));
        for feed in &mut tab.feeds {
            feed.to.retain(|to| panes.contains(to));
        }
        tab.feeds.retain(|feed| !feed.to.is_empty());
        let fed = tab.feeds.iter().flat_map(|feed| &feed.to);
        let attached = tab.attached_to.iter().chain(&tab.attached_to_all);
        for to in attached.chain(fed) {
            if !targets.contains(to) {
                targets.push(to.clone());
            }
        }
    });
    // Numbered by where the targets sit, not by who named them first.
    let targets: Vec<&String> = panes.iter().filter(|pane| targets.contains(pane)).collect();
    let numbered = |ids: Vec<&String>| -> Vec<(String, String)> {
        ids.into_iter()
            .enumerate()
            .map(|(ix, id)| (id.clone(), (ix + 1).to_string()))
            .collect()
    };
    let link_names = numbered(
        links
            .iter()
            .filter(|(_, count)| *count > 1)
            .map(|(id, _)| id)
            .collect(),
    );
    let mut pane_names: Vec<(String, String)> = panes
        .iter()
        .filter_map(|id| Some((id.clone(), given(id)?)))
        .collect();
    let mut number = 0;
    for id in targets {
        if pane_names.iter().any(|(each, _)| each == id) {
            continue;
        }
        let name = loop {
            number += 1;
            let name = number.to_string();
            if !pane_names.iter().any(|(_, each)| *each == name) {
                break name;
            }
        };
        pane_names.push((id.clone(), name));
    }
    let rename = |names: &[(String, String)], id: &str| {
        names
            .iter()
            .find(|(each, _)| each == id)
            .map(|(_, name)| name.clone())
    };
    root.each_tab_mut(&mut |tab| {
        tab.link = tab.link.take().and_then(|id| rename(&link_names, &id));
        tab.name = tab.name.take().and_then(|id| rename(&pane_names, &id));
        for names in [&mut tab.attached_to, &mut tab.attached_to_all] {
            *names = { names.iter() }
                .filter_map(|id| rename(&pane_names, id))
                .collect();
        }
        for feed in &mut tab.feeds {
            feed.to = feed
                .to
                .iter()
                .filter_map(|id| rename(&pane_names, id))
                .collect();
        }
        tab.feeds.retain(|feed| !feed.to.is_empty());
    });
}

/// Leave `focus` out where focus would start anyway: on the group
/// whose shown tab is the first terminal in view, or else the first file
/// pane (see `Workspace::start_focus`), so a save says it only when it differs.
fn drop_default_focus(root: &mut layout::Node) {
    /// The groups in view: of a shown combined tab, those in it.
    fn groups<'a>(node: &'a mut layout::Node, found: &mut Vec<&'a mut layout::Group>) {
        match node {
            layout::Node::Tabs(group) if group.hidden => {}
            layout::Node::Tabs(group) => {
                let shown = group.shown;
                let combined = matches!(group.tabs.get(shown), Some(layout::GroupTab::Combined(_)));
                if !combined {
                    found.push(group);
                } else if let layout::GroupTab::Combined(node) = &mut group.tabs[shown] {
                    groups(node, found);
                }
            }
            layout::Node::Split { children, .. } => {
                for (_, child) in children {
                    groups(child, found);
                }
            }
        }
    }
    let mut found = Vec::new();
    groups(root, &mut found);
    let shows = |group: &layout::Group, terminal: bool| {
        group
            .tabs
            .get(group.shown)
            .and_then(layout::GroupTab::pane)
            .is_some_and(|tab| match tab.pane {
                layout::Pane::Terminal { .. } => terminal,
                layout::Pane::Files { .. } => !terminal,
                // Focus never starts on a file log of itself.
                layout::Pane::FileLog
                | layout::Pane::Chosen
                | layout::Pane::Preview { .. }
                | layout::Pane::Places => false,
            })
    };
    let default = found
        .iter()
        .position(|group| shows(group, true))
        .or_else(|| found.iter().position(|group| shows(group, false)));
    if let Some(default) = default {
        found[default].focus = false;
    }
}

/// A layout tab for a docked panel, if it is one of this app's panels. Its
/// link, its name, what it is attached to and feeds are given as ids, which
/// [`name_tabs`] turns into names once the whole layout is known.
fn layout_tab(panel: &Panel, relations: &Relations, cx: &App) -> Option<layout::Tab> {
    let id = panel.id();
    let pane = panel.layout_pane(cx)?;
    let link = link_id(panel.link(cx).as_ref(), id);
    let attached = |when| {
        { relations.attachments.attached_to(id, when) }
            .map(|to| to.as_u64().to_string())
            .collect()
    };
    Some(layout::Tab {
        pane,
        link,
        name: Some(id.as_u64().to_string()),
        attached_to: attached(When::Any),
        attached_to_all: attached(When::All),
        feeds: relations
            .feeds
            .of(id)
            .map(|feed| layout::FeedTo {
                what: feed.what,
                to: feed.to.iter().map(|to| to.as_u64().to_string()).collect(),
                last_focused: feed.reach == Reach::LastFocused,
            })
            .collect(),
    })
}

/// What saving needs to know of how panes go with each other, beyond what
/// each pane holds itself.
struct Relations<'a> {
    attachments: &'a Attachments,
    feeds: &'a Feeds,
    groups: &'a Groups,
    /// Where groups have been drawn, for telling a dock that has not been.
    drawn: &'a DockShared,
    /// The docked pane that had focus last, whose group a save
    /// gives `focus`.
    focused: Option<PanelId>,
}

/// What is in `dock` as a layout node (see [`layout_node`]), `planned` being
/// the size it was laid out for, if it has not been drawn yet.
fn dock_node(
    dock: &DockArea,
    planned: Option<(f32, f32)>,
    relations: &Relations,
    cx: &App,
) -> Option<layout::Node> {
    let root = dock.layout(DockPlacement::Center)?.root();
    layout_node(dock, root, &dock.dump(cx).center, planned, relations, cx)
}

/// The dock's center as a layout node: `node` from its tree and `state`, the
/// same node from its dump, which is where the sizes on screen are. Panes the
/// layout cannot describe are left out, and a split left with one child is
/// that child.
///
/// A split's sizes are saved as percentages, so the layout fits a window of
/// another size; the last child takes what is left, so rounding can never
/// make them add up to more than the split. Before the dock is drawn, as that
/// of a combined tab never shown, its sizes are those its layout asked for, of
/// the size `planned`, and a child that asked for none has none.
fn layout_node(
    dock: &DockArea,
    node: &PaneNode,
    state: &PanelState,
    planned: Option<(f32, f32)>,
    relations: &Relations,
    cx: &App,
) -> Option<layout::Node> {
    match node.kind() {
        PaneRef::Tabs { panels, active_ix } => {
            let mut tabs = Vec::new();
            let mut shown = 0;
            let mut focus = false;
            for (ix, panel) in panels.iter().enumerate() {
                let tab = match dock.panel(*panel).and_then(|view| Panel::of(view.view())) {
                    Some(Panel::Combined(combined)) => {
                        let combined = combined.read(cx);
                        let inner = combined.dock.read(cx);
                        let root = inner
                            .layout(DockPlacement::Center)
                            .map(|tree| tree.root().id());
                        let drawn = root.is_some_and(|root| relations.drawn.bounds(root).is_some());
                        let planned = (!drawn).then_some(combined.planned);
                        dock_node(inner, planned, relations, cx).map(layout::GroupTab::Combined)
                    }
                    Some(pane) => layout_tab(&pane, relations, cx).map(layout::GroupTab::Pane),
                    None => None,
                };
                let Some(tab) = tab else {
                    continue;
                };
                if ix == active_ix {
                    shown = tabs.len();
                }
                focus |= relations.focused == Some(*panel);
                tabs.push(tab);
            }
            // A group the layout named or keeps is written with its name and `keep` again; a kept one
            // is saved even with no tabs, as it is on screen.
            let info = relations.groups.at(node.id());
            let keep = info.is_some_and(|group| group.keep);
            (keep || !tabs.is_empty()).then(|| {
                layout::Node::Tabs(layout::Group {
                    tabs,
                    name: info.and_then(|group| group.name.as_ref().map(ToString::to_string)),
                    keep,
                    hidden: info.is_some_and(|group| group.hidden),
                    hide_empty: info.is_some_and(|group| group.hide_empty),
                    icon: info.and_then(|group| group.icon.as_ref().map(ToString::to_string)),
                    immutable: info.is_some_and(|group| group.immutable),
                    shown,
                    // A hidden group is not shown to take focus.
                    focus: focus && !info.is_some_and(|group| group.hidden),
                })
            })
        }
        PaneRef::Split { axis, children, .. } => {
            let measured: Vec<f32> = match &state.info {
                PanelInfo::Stack { sizes, .. } => {
                    sizes.iter().map(|size| f32::from(*size)).collect()
                }
                _ => Vec::new(),
            };
            let measured: Vec<Option<f32>> = (0..children.len())
                .map(|ix| measured.get(ix).copied().filter(|size| *size > 0.0))
                .collect();
            let along = planned.map(|(width, height)| match axis {
                Axis::Horizontal => width,
                Axis::Vertical => height,
            });
            // What a child without a size gets of the size planned.
            let open = measured.iter().filter(|size| size.is_none()).count().max(1);
            let taken: f32 = measured.iter().flatten().sum();
            let share = along.map(|along| (along - taken).max(0.0) / open as f32);
            let mut kept: Vec<(Option<f32>, layout::Node)> = Vec::new();
            for (ix, child) in children.iter().enumerate() {
                let planned = planned.map(|(width, height)| {
                    let length = measured[ix].or(share).unwrap_or_default();
                    match axis {
                        Axis::Horizontal => (length, height),
                        Axis::Vertical => (width, length),
                    }
                });
                let Some(child) = { state.children.get(ix) }
                    .and_then(|state| layout_node(dock, child, state, planned, relations, cx))
                else {
                    continue;
                };
                kept.push((measured[ix], child));
            }
            if kept.len() <= 1 {
                return kept.pop().map(|(_, child)| child);
            }
            let measured_all = kept.iter().all(|(size, _)| size.is_some());
            let whole = along.unwrap_or_else(|| kept.iter().filter_map(|(size, _)| *size).sum());
            let last = kept.len() - 1;
            let children = kept
                .into_iter()
                .enumerate()
                .map(|(ix, (size, child))| {
                    let said = if measured_all {
                        ix < last
                    } else {
                        along.is_some()
                    };
                    let share = size.filter(|_| said).map(|size| {
                        let percent = (size / whole * 1000.0).round() / 10.0;
                        layout::Length::Percent(percent.max(0.1))
                    });
                    (share, child)
                })
                .collect();
            Some(layout::Node::Split {
                axis: match axis {
                    Axis::Horizontal => layout::Axis::Horizontal,
                    Axis::Vertical => layout::Axis::Vertical,
                },
                children,
            })
        }
    }
}

impl Workspace {
    /// Where this window's layout came from, and where named layouts go, so
    /// it can be saved.
    pub fn with_saving(mut self, source: layout::Source, layouts_dir: Option<PathBuf>) -> Self {
        self.saving.source = Some(source);
        self.saving.layouts_dir = layouts_dir;
        self
    }

    /// The arrangement in the dock now, as a layout's root, with how its
    /// panes go with each other.
    /// Floating panels are not part of it: a layout has no place for them.
    pub fn layout_root(&self, cx: &App) -> Option<layout::Node> {
        let mut root = dock_node(
            self.dock.read(cx),
            None,
            &Relations {
                attachments: &self.attachments,
                feeds: &self.feeds,
                groups: &self.groups,
                drawn: &self.dock_shared,
                focused: self
                    .feeds
                    .most_recent(|panel| {
                        { self.group_of(PanelId::from(panel), cx) }
                            .is_some_and(|node| self.is_tab_in_view(node, cx))
                    })
                    .map(PanelId::from),
            },
            cx,
        )?;
        drop_default_focus(&mut root);
        name_tabs(&mut root, |id| {
            let id = EntityId::from(id.parse::<u64>().ok()?);
            Some(self.pane_names.name_of(id)?.to_string())
        });
        Some(root)
    }

    /// "Save Layout": over the layout this window started from.
    ///
    /// Every save shows how it went, and hands that back too, for a
    /// `termfiles msg` that asked for it.
    pub fn save_layout(&mut self, cx: &mut Context<Self>) -> Result<String, String> {
        let path = self
            .saving
            .source
            .as_ref()
            .and_then(|source| source.path.clone());
        match path {
            Some(path) => self.save_to(path, cx),
            None => self.show_notice(Err("nowhere to save: no config directory".into()), cx),
        }
    }

    /// "Save Layout As": ask for a name, offering the layouts there are.
    pub fn ask_layout_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let existing = self
            .saving
            .layouts_dir
            .as_deref()
            .and_then(|dir| {
                let dir = dir.to_path_buf();
                Core::get(cx)
                    .ask(|answer| Command::ListLayouts(dir, answer))
                    .ok()
            })
            .unwrap_or_default();
        let rows = Box::new(move |typed: &str| layout_name_rows(&existing, typed));
        let prompt = "Name the layout to save";
        self.ask_text_among(prompt, "", rows, window, cx, |this, name, _, cx| {
            if let Some(name) = name {
                let _ = this.save_layout_as(&name, cx);
            }
        });
    }

    pub fn save_layout_as(&mut self, name: &str, cx: &mut Context<Self>) -> Result<String, String> {
        let path = self
            .saving
            .layouts_dir
            .as_deref()
            .ok_or_else(|| "nowhere to save: no config directory".to_string())
            .and_then(|dir| {
                Core::get(cx).ask(|answer| Command::LayoutPath {
                    dir: dir.to_path_buf(),
                    name: name.to_string(),
                    answer,
                })
            });
        match path {
            Ok(path) => self.save_to(path, cx),
            Err(err) => self.show_notice(Err(err), cx),
        }
    }

    /// Write the arrangement on screen to `path`, keeping everything else
    /// the layout file says. The file there now is what is kept, if it
    /// reads, so edits made to it since the window opened are not lost;
    /// otherwise the layout the window started from.
    ///
    /// After a save, "Save Layout" writes to the same file.
    fn save_to(&mut self, path: PathBuf, cx: &mut Context<Self>) -> Result<String, String> {
        let result = (|| {
            let root = self
                .layout_root(cx)
                .ok_or("there is nothing in the window to save")?;
            let started = self
                .saving
                .source
                .as_ref()
                .map(|source| source.text.as_str());
            let home = home_dir();
            let core = Core::get(cx);
            let on_disk = core.ask(|answer| Command::ReadText(path.clone(), answer));
            let text = on_disk
                .as_deref()
                .and_then(|base| {
                    layout::replace_root(base, &root, crate::panels::is_icon, home.as_deref()).ok()
                })
                .map(Ok)
                .unwrap_or_else(|| {
                    layout::replace_root(
                        started.unwrap_or(layout::BUILTIN),
                        &root,
                        crate::panels::is_icon,
                        home.as_deref(),
                    )
                })?;
            core.ask(|answer| Command::WriteLayout {
                path: path.clone(),
                text: text.clone(),
                answer,
            })?;
            Ok::<_, String>(text)
        })();
        match result {
            Ok(text) => {
                let saved = format!("Saved the layout to {}", path.display());
                self.saving.source = Some(layout::Source {
                    path: Some(path),
                    text,
                });
                self.show_notice(Ok(saved), cx)
            }
            Err(err) => self.show_notice(Err(format!("Could not save the layout: {err}")), cx),
        }
    }
}

/// What saving a layout offers while `typed` is its name: to save under it,
/// if it is a new one, and to replace each of the `existing` that has it in
/// its name, the one typed exactly first.
fn layout_name_rows(existing: &[String], typed: &str) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    if !typed.is_empty() && !existing.iter().any(|name| name == typed) {
        rows.push((format!("Save as “{typed}”"), typed.to_string()));
    }
    let exact = existing.iter().filter(|name| *name == typed);
    let others = existing
        .iter()
        .filter(|name| *name != typed && name.contains(typed));
    rows.extend(
        exact
            .chain(others)
            .map(|name| (format!("Replace “{name}”"), name.clone())),
    );
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names of the tabs in `root`, and what each is attached to, in
    /// reading order.
    fn names(root: &mut layout::Node) -> Vec<(Option<String>, Vec<String>)> {
        let mut found = Vec::new();
        root.each_tab_mut(&mut |tab| found.push((tab.name.clone(), tab.attached_to.clone())));
        found
    }

    /// A name the layout gave is kept; the others attached to are numbered
    /// in reading order, past the names kept; one attached to by none, and
    /// given none, has none.
    #[test]
    fn a_given_name_is_kept_and_the_numbers_skip_it() {
        let text = r#"
            version = 1
            [root]
            split = "horizontal"
            children = [
              { tabs = [{ files = { dir = "/", name = "p", attached-to = ["q"] } }] },
              { tabs = [{ files = { dir = "/", name = "q", attached-to = ["r"] } }] },
              { tabs = [{ files = { dir = "/", name = "r" } }] },
            ]
        "#;
        let mut root = layout::Layout::parse(text, crate::panels::is_icon, None)
            .expect("a layout")
            .root;
        name_tabs(&mut root, |id| (id == "r").then(|| "1".to_string()));
        let list = |name: &str| vec![name.to_string()];
        assert_eq!(
            names(&mut root),
            [
                (None, list("2")),
                (Some("2".to_string()), list("1")),
                (Some("1".to_string()), vec![]),
            ]
        );
    }
}
