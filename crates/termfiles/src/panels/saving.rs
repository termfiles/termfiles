//! Saving the arrangement on screen as a layout.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    AnyView, App, Axis, Context, EntityId, IntoElement, SharedString, Task, Window, div, px, rgb,
};
use gpui_kit::component::dock::{
    DockArea, DockPlacement, PaneNode, PaneRef, PanelInfo, PanelState,
};

use termfiles_files::home_dir;

use crate::layout;
use crate::palette::Palette;
use crate::settings::Settings;

use super::attach::Attachments;
use super::files::FilesPanel;
use super::link::Link;
use super::sends::Sends;
use super::terminal::TerminalPanel;
use super::workspace::{GroupInfo, Workspace};

/// What saving the layout needs, and what it last said.
#[derive(Default)]
pub(super) struct Saving {
    /// The layout this window started from; "Save Layout" writes over it.
    /// `None` when the workspace was not built from a file (the tests).
    pub(super) source: Option<layout::Source>,
    /// Where "Save Layout As" puts a named layout.
    pub(super) layouts_dir: Option<PathBuf>,
    /// The last save's outcome, shown for a few seconds.
    pub(super) notice: Option<Notice>,
}

pub(super) struct Notice {
    pub(super) text: SharedString,
    error: bool,
    /// Takes the notice down; dropped with it, so a newer one is not taken
    /// down early by an older one's timer.
    _dismiss: Task<()>,
}

/// How long a save's outcome stays on screen.
const NOTICE_SECONDS: u64 = 4;

/// A pane's link, while it has another member to follow, by its number:
/// [`name_tabs`] turns these into the names a layout keeps.
fn link_id(link: Option<&Link>, me: EntityId) -> Option<String> {
    let link = link?;
    link.is_live(me).then(|| link.id.to_string())
}

/// Every tab in `node`, in reading order.
fn each_tab(node: &mut layout::Node, each: &mut impl FnMut(&mut layout::Tab)) {
    match node {
        layout::Node::Tabs(group) => group.tabs.iter_mut().for_each(&mut *each),
        layout::Node::Split { children, .. } => {
            for (_, child) in children {
                each_tab(child, each);
            }
        }
    }
}

/// Give the tabs in `root` the names a layout keeps, in place of the ids
/// [`layout_tab`] put there.
///
/// Links are named 1, 2, ... in reading order, so a save does not depend on
/// how many this run has made, and one left on a single pane is dropped:
/// its others are floating, which a layout leaves out. The same goes for
/// attachments and sends: a pane is named only if another is attached to it
/// or sends to it, the names numbered the same way, and one to a floating
/// pane is dropped.
fn name_tabs(root: &mut layout::Node) {
    // In reading order: each link id with how many panes have it, and each
    // pane's id.
    let mut links: Vec<(String, usize)> = Vec::new();
    let mut panes: Vec<String> = Vec::new();
    each_tab(root, &mut |tab| {
        if let Some(id) = &tab.link {
            match links.iter_mut().find(|(each, _)| each == id) {
                Some((_, count)) => *count += 1,
                None => links.push((id.clone(), 1)),
            }
        }
        panes.extend(tab.name.clone());
    });
    let mut targets: Vec<String> = Vec::new();
    each_tab(root, &mut |tab| {
        tab.attached_to.retain(|to| panes.contains(to));
        tab.sends_to.retain(|to| panes.contains(to));
        for to in tab.attached_to.iter().chain(&tab.sends_to) {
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
    let pane_names = numbered(targets);
    let rename = |names: &[(String, String)], id: &str| {
        names
            .iter()
            .find(|(each, _)| each == id)
            .map(|(_, name)| name.clone())
    };
    each_tab(root, &mut |tab| {
        tab.link = tab.link.take().and_then(|id| rename(&link_names, &id));
        tab.name = tab.name.take().and_then(|id| rename(&pane_names, &id));
        tab.attached_to = tab
            .attached_to
            .iter()
            .filter_map(|id| rename(&pane_names, id))
            .collect();
        tab.sends_to = tab
            .sends_to
            .iter()
            .filter_map(|id| rename(&pane_names, id))
            .collect();
        if tab.sends_to.is_empty() {
            tab.send = layout::Send::All;
        }
    });
}

/// A layout tab for a docked panel, if it is one of this app's panels. Its
/// link, its name, what it is attached to and sends to are given as ids, which
/// [`name_tabs`] turns into names once the whole layout is known.
fn layout_tab(view: AnyView, relations: &Relations, cx: &App) -> Option<layout::Tab> {
    let id = view.entity_id();
    let (pane, link) = match view.downcast::<TerminalPanel>() {
        Ok(terminal) => {
            let terminal = terminal.read(cx);
            let dir = terminal
                .pane
                .read(cx)
                .cwd()
                .or_else(|| terminal.start_dir.clone())
                .or_else(home_dir)?;
            let pane = layout::Pane::Terminal {
                dir,
                shell: terminal.layout_shell.clone(),
            };
            (pane, link_id(terminal.link.as_ref(), id))
        }
        Err(view) => {
            let files = view.downcast::<FilesPanel>().ok()?;
            let files = files.read(cx);
            let pane = layout::Pane::Files { dir: files.cwd(cx) };
            (pane, link_id(files.link.as_ref(), id))
        }
    };
    Some(layout::Tab {
        pane,
        link,
        name: Some(id.as_u64().to_string()),
        attached_to: relations
            .attachments
            .attached_to(id)
            .map(|to| to.as_u64().to_string())
            .collect(),
        sends_to: relations
            .sends
            .targets(id)
            .map(|to| to.as_u64().to_string())
            .collect(),
        send: if relations.sends.is_last_focused_only(id) {
            layout::Send::LastFocused
        } else {
            layout::Send::All
        },
    })
}

/// What saving needs to know of how panes go with each other, beyond what
/// each pane holds itself.
struct Relations<'a> {
    attachments: &'a Attachments,
    sends: &'a Sends,
    groups: &'a [GroupInfo],
}

/// The dock's center as a layout node: `node` from its tree and `state`, the
/// same node from its dump, which is where the sizes on screen are. Panes the
/// layout cannot describe are left out, and a split left with one child is
/// that child.
///
/// A split's sizes are saved as percentages, so the layout fits a window of
/// another size; the last child takes what is left, so rounding can never
/// make them add up to more than the split.
fn layout_node(
    dock: &DockArea,
    node: &PaneNode,
    state: &PanelState,
    relations: &Relations,
    cx: &App,
) -> Option<layout::Node> {
    match node.kind() {
        PaneRef::Tabs { panels, .. } => {
            let tabs: Vec<_> = panels
                .iter()
                .filter_map(|panel| layout_tab(dock.panel(*panel)?.view(), relations, cx))
                .collect();
            // A group the layout named or keeps says so again; a kept one
            // is saved even with no tabs, as it is on screen.
            let info = relations
                .groups
                .iter()
                .find(|group| group.node == node.id());
            let keep = info.is_some_and(|group| group.keep);
            (keep || !tabs.is_empty()).then(|| {
                layout::Node::Tabs(layout::Group {
                    tabs,
                    name: info.and_then(|group| group.name.as_ref().map(ToString::to_string)),
                    keep,
                    // Hidden for being empty is not saved: it starts empty, and
                    // so hidden, anyway.
                    hidden: info.is_some_and(|group| group.hidden && !group.auto_hidden),
                    hide_empty: info.is_some_and(|group| group.hide_empty),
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
            let mut kept: Vec<(Option<f32>, layout::Node)> = Vec::new();
            for (ix, child) in children.iter().enumerate() {
                let Some(child) = state
                    .children
                    .get(ix)
                    .and_then(|state| layout_node(dock, child, state, relations, cx))
                else {
                    continue;
                };
                kept.push((measured.get(ix).copied().filter(|size| *size > 0.0), child));
            }
            if kept.len() <= 1 {
                return kept.pop().map(|(_, child)| child);
            }
            let total: f32 = kept.iter().filter_map(|(size, _)| *size).sum();
            let measured_all = kept.iter().all(|(size, _)| size.is_some());
            let last = kept.len() - 1;
            let children = kept
                .into_iter()
                .enumerate()
                .map(|(ix, (size, child))| {
                    let share = size.filter(|_| measured_all && ix < last).map(|size| {
                        let percent = (size / total * 1000.0).round() / 10.0;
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
    pub(super) fn layout_root(&self, cx: &App) -> Option<layout::Node> {
        let dock = self.dock.read(cx);
        let tree = dock.layout(DockPlacement::Center)?;
        let mut root = layout_node(
            dock,
            tree.root(),
            &dock.dump(cx).center,
            &Relations {
                attachments: &self.attachments,
                sends: &self.sends,
                groups: &self.groups,
            },
            cx,
        )?;
        name_tabs(&mut root);
        Some(root)
    }

    /// "Save Layout": over the layout this window started from.
    ///
    /// Every save shows how it went, and hands that back too, for a
    /// `termfiles msg` that asked for it.
    pub(super) fn save_layout(&mut self, cx: &mut Context<Self>) -> Result<String, String> {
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
    pub(super) fn ask_layout_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let existing = self
            .saving
            .layouts_dir
            .as_deref()
            .and_then(|dir| layout::list(dir).ok())
            .unwrap_or_default();
        let this = cx.entity().downgrade();
        let redraw = move |cx: &mut App| {
            let _ = this.update(cx, |_, cx| cx.notify());
        };
        self.palette = Some(Palette::ask_layout_name(existing, redraw, window, cx));
        cx.notify();
    }

    pub(super) fn save_layout_as(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let path = self
            .saving
            .layouts_dir
            .as_deref()
            .ok_or_else(|| "nowhere to save: no config directory".to_string())
            .and_then(|dir| layout::path_for_name(dir, name));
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
            let on_disk = std::fs::read_to_string(&path).ok();
            let text = on_disk
                .as_deref()
                .and_then(|base| layout::replace_root(base, &root).ok())
                .map(Ok)
                .unwrap_or_else(|| {
                    layout::replace_root(started.unwrap_or(layout::BUILTIN), &root)
                })?;
            layout::write(&path, &text)?;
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

    /// Show how a save went, for a few seconds, and hand it back.
    fn show_notice(
        &mut self,
        outcome: Result<String, String>,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let (text, error) = match outcome.clone() {
            Ok(text) => (text, false),
            Err(text) => {
                log::warn!("{text}");
                (text, true)
            }
        };
        let dismiss = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(NOTICE_SECONDS))
                .await;
            let _ = this.update(cx, |workspace, cx| {
                workspace.saving.notice = None;
                cx.notify();
            });
        });
        self.saving.notice = Some(Notice {
            text: text.into(),
            error,
            _dismiss: dismiss,
        });
        cx.notify();
        outcome
    }

    pub(super) fn render_notice(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let notice = self.saving.notice.as_ref()?;
        let theme = &Settings::get(cx).theme;
        Some(
            div()
                .absolute()
                .bottom(px(16.0))
                .right(px(16.0))
                .max_w(px(560.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(rgb(if notice.error {
                    theme.files_error
                } else {
                    theme.pane_border
                }))
                .bg(rgb(theme.pane_background))
                .text_color(rgb(theme.foreground))
                .child(notice.text.clone()),
        )
    }
}
