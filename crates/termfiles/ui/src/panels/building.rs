//! Building the workspace from a layout: every panel it names, in the
//! dock's own tree, and what the layout says between them (links,
//! attachments, feeds, the groups it names or keeps), put together once
//! every pane is built, since a pane can name one after it.

use std::path::{Path, PathBuf};

use gpui::{App, AppContext as _, Context, Entity, EntityId, Window, px};
use gpui_kit::component::dock::{DockLayout, panel_handle};

use crate::layout;

use super::attach::{Attachments, When};
use super::dock::chrome::dock_area;
use super::dock::combined::CombinedPanel;
use super::dock::groups::PlannedGroup;
use super::dock::shared::DockShared;
use super::dock::tab_bar;
use super::feeds::{Feeds, Reach};
use super::files::FilesPanel;
use super::link::{Member, join};
use super::panel::Panel;
use super::workspace::Workspace;
use termfiles_files_ui::home_dir;

/// What building a layout collects on the way: the first file pane, in
/// reading order (new panels start in its directory), and the panes the
/// layout links, by link name, to be joined once all are built.
#[derive(Default)]
pub struct Built {
    pub files: Option<Entity<FilesPanel>>,
    pub links: Vec<(String, Member)>,
    /// Each named pane, and each pane's `attached-to`, by name: put
    /// together once every pane is built, since a pane can name one after it.
    pub names: Vec<(String, EntityId)>,
    pub attached: Vec<(EntityId, String, When)>,
    /// The command line's paths, which a layout's `"$args.N"` names.
    pub given: Vec<PathBuf>,
    /// What the renderer of each combined tab's dock shares with the
    /// workspace, as that of the window's own does.
    pub dock_shared: DockShared,
    /// Each pane's `feeds`, the panes by name.
    pub feeds: Vec<(EntityId, layout::FeedTo)>,
    /// The groups the layout named or keeps, each by a panel in it: the
    /// dock numbers its groups itself, so a group is found by its panel
    /// once the dock has been built.
    pub groups: Vec<(EntityId, PlannedGroup)>,
    /// The tab focus starts on: the one shown by the group with
    /// `focus`, if one has it.
    pub focus: Option<EntityId>,
}

impl Workspace {
    /// Build one layout node, and every panel in it, as the dock's own tree.
    ///
    /// `extent` is the node's width and height in pixels, which a split's
    /// percentages are shares of.
    pub fn build(
        node: &layout::Node,
        extent: (f32, f32),
        built: &mut Built,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DockLayout {
        match node {
            layout::Node::Tabs(group) => Self::build_group(group, extent, built, window, cx),
            layout::Node::Split { axis, children } => {
                Self::build_split(axis, children, extent, built, window, cx)
            }
        }
    }

    /// A tab group, each of its tabs spawned and noted in `built`, `extent`
    /// being its width and height.
    fn build_group(
        group: &layout::Group,
        extent: (f32, f32),
        built: &mut Built,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DockLayout {
        let layout::Group {
            tabs,
            name,
            keep,
            hidden,
            hide_empty,
            icon,
            immutable,
            shown,
            focus,
        } = group;
        let mut dock_group = DockLayout::tabs();
        // A kept group that starts with no tabs holds an empty panel, as it
        // does whenever it has no tabs left.
        let mut first = None;
        if tabs.is_empty() {
            let empty = Self::spawn_empty(name.as_deref(), cx);
            first = Some(empty.entity_id());
            dock_group = dock_group.panel_view(panel_handle(empty), cx);
        }
        for (ix, tab) in tabs.iter().enumerate() {
            let panel = match tab {
                layout::GroupTab::Pane(tab) => {
                    let panel = Self::spawn_tab(&tab.pane, built, window, cx);
                    note_tab(tab, &panel, built);
                    panel
                }
                layout::GroupTab::Combined(node) => {
                    let bar = tab_bar::height_with(tabs.len(), &crate::settings::get(cx).theme);
                    let under_bar = (extent.0, (extent.1 - bar).max(0.0));
                    Panel::Combined(Self::build_combined(node, under_bar, built, window, cx))
                }
            };
            let id = panel.id();
            first.get_or_insert(id);
            if *focus && ix == *shown {
                built.focus = Some(id);
            }
            // `panel_view` + `panel_handle`, not `panel`: the dock needs the
            // skin's own presentation handle to draw a panel's title.
            dock_group = dock_group.panel_view(panel.handle(), cx);
        }
        if !tabs.is_empty() {
            dock_group = dock_group.active_index(*shown);
        }
        if (name.is_some() || *keep || icon.is_some() || *immutable)
            && let Some(first) = first
        {
            let planned = PlannedGroup {
                name: name.clone(),
                keep: *keep,
                hidden: *hidden,
                hide_empty: *hide_empty,
                icon: icon.clone(),
                immutable: *immutable,
            };
            built.groups.push((first, planned));
        }
        dock_group
    }

    /// A combined tab holding `node`, `extent` being its width and height.
    fn build_combined(
        node: &layout::Node,
        extent: (f32, f32),
        built: &mut Built,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<CombinedPanel> {
        let tree = Self::build(node, extent, built, window, cx);
        let dock = dock_area("combined", &built.dock_shared, window, cx);
        dock.update(cx, |dock, cx| dock.set_center(tree, window, cx));
        let viewport = window.viewport_size();
        cx.new(|cx| CombinedPanel::new(dock, extent, viewport, cx))
    }

    /// The panel of one tab's `pane`; the first file pane is noted in
    /// `built`, for new panes to start in its directory.
    fn spawn_tab(
        pane: &layout::Pane,
        built: &mut Built,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Panel {
        // How the layout gave the directory is kept, for a saved layout to
        // give it the same way: `dir`, `default-dir`, or `"$args.N"`.
        match pane {
            layout::Pane::Files { dir, view } => {
                // A directory in an archive is opened once the archive is
                // mounted, from where the archive is.
                let at = dir.start(&built.given, home_dir().as_deref());
                let start = start_dir(&at, cx);
                let files = Self::spawn_files(start.clone(), window, cx);
                let view = view.over(crate::settings::get(cx).files.view);
                files.update(cx, |files, cx| {
                    files.layout_dir = dir.clone();
                    files.set_view_options(view, cx);
                    if start != at {
                        files.go_to(at, window, cx);
                    }
                });
                built.files.get_or_insert_with(|| files.clone());
                Panel::Files(files)
            }
            layout::Pane::Terminal { dir, shell } => {
                // In an archive, where the archive is: it is not mounted yet,
                // and a shell cannot wait for it.
                let start = start_dir(&dir.start(&built.given, home_dir().as_deref()), cx);
                let terminal = Self::spawn_terminal(&start, shell.as_deref(), window, cx);
                terminal.update(cx, |terminal, _| terminal.layout_dir = dir.clone());
                Panel::Terminal(terminal)
            }
            layout::Pane::FileLog => Panel::FileLog(Self::spawn_file_log(window, cx)),
            layout::Pane::Chosen => Panel::Chosen(Self::spawn_chosen(window, cx)),
            layout::Pane::Places => Panel::Places(Self::spawn_places(window, cx)),
            layout::Pane::Preview { path } => {
                let preview = Self::spawn_preview(window, cx);
                preview.update(cx, |preview, cx| {
                    preview.start.clone_from(path);
                    if let Some(shown) = path.as_ref().and_then(|start| start.resolve(&built.given))
                    {
                        preview.show(shown, cx);
                    }
                });
                Panel::Preview(preview)
            }
        }
    }

    /// A split along `axis` of `children`, `extent` being its width and
    /// height. Children without a size share what the sized ones leave, so
    /// a nested split's percentages are of its own share, not the window's.
    fn build_split(
        axis: &layout::Axis,
        children: &[(Option<layout::Length>, layout::Node)],
        extent: (f32, f32),
        built: &mut Built,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DockLayout {
        let (along, across) = match axis {
            layout::Axis::Horizontal => (extent.0, extent.1),
            layout::Axis::Vertical => (extent.1, extent.0),
        };
        let sizes: Vec<Option<f32>> = children
            .iter()
            .map(|(size, _)| size.map(|size| size.resolve(along)))
            .collect();
        let taken: f32 = sizes.iter().flatten().sum();
        let free = sizes.iter().filter(|size| size.is_none()).count();
        let share = if free == 0 {
            0.0
        } else {
            (along - taken).max(0.0) / free as f32
        };

        let mut split = match axis {
            layout::Axis::Horizontal => DockLayout::h_split(),
            layout::Axis::Vertical => DockLayout::v_split(),
        };
        for ((_, child), size) in children.iter().zip(sizes) {
            let length = size.unwrap_or(share);
            let child_extent = match axis {
                layout::Axis::Horizontal => (length, across),
                layout::Axis::Vertical => (across, length),
            };
            let child = Self::build(child, child_extent, built, window, cx);
            split = split.child(child, size.map(px));
        }
        split
    }
}

/// Note what `tab` says of its `panel` in `built`: its link and name, and
/// the panes it closes with and feeds, matched by name once
/// every pane is built.
fn note_tab(tab: &layout::Tab, panel: &Panel, built: &mut Built) {
    let id = panel.id();
    if let (Some(name), Some(member)) = (&tab.link, panel.member()) {
        built.links.push((name.clone(), member));
    }
    if let Some(name) = &tab.name {
        built.names.push((name.clone(), id));
    }
    for (when, names) in [
        (When::Any, &tab.attached_to),
        (When::All, &tab.attached_to_all),
    ] {
        let attached = names.iter().map(|to| (id, to.clone(), when));
        built.attached.extend(attached);
    }
    for feed in &tab.feeds {
        built.feeds.push((id, feed.clone()));
    }
}

/// The attachments a layout asked for: each pane's `attached-to` and
/// `attached-to-all` names, as the panes given those names. The layout has made sure each name is one
/// pane's.
pub fn attachments_by_name(
    names: &[(String, EntityId)],
    attached: &[(EntityId, String, When)],
) -> Attachments {
    let mut attachments = Attachments::default();
    for (panel, to, when) in attached {
        if let Some((_, to)) = names.iter().find(|(name, _)| name == to) {
            attachments.set(*panel, *to, Some(*when));
        }
    }
    attachments
}

/// The feeds a layout asked for: each pane's `feeds`, the names as the panes
/// given them. The layout has made sure each name is one pane's.
pub fn feeds_by_name(names: &[(String, EntityId)], feeds: &[(EntityId, layout::FeedTo)]) -> Feeds {
    let mut by_name = Feeds::default();
    for (from, feed) in feeds {
        let to = feed
            .to
            .iter()
            .filter_map(|to| names.iter().find(|(name, _)| name == to))
            .map(|(_, id)| *id)
            .collect();
        let reach = if feed.last_focused {
            Reach::LastFocused
        } else {
            Reach::All
        };
        by_name.add(*from, feed.what, to, reach);
    }
    by_name
}

/// Link the panes a layout gave the same link name, each name a group of its
/// own. The layout has made sure no name is on one pane alone.
pub fn link_by_name(mut named: Vec<(String, Member)>, cx: &mut App) {
    while let Some((name, first)) = named.first().cloned() {
        let (group, rest): (Vec<_>, Vec<_>) =
            named.into_iter().partition(|(each, _)| *each == name);
        named = rest;
        for (_, member) in group.into_iter().skip(1) {
            join(first.clone(), member, cx);
        }
    }
}

/// Where a pane a layout puts at `dir` starts: there, or for a directory in
/// an archive (saved from its mount), the nearest directory above it, where
/// the archive is.
fn start_dir(dir: &Path, cx: &App) -> PathBuf {
    let core = crate::work::Core::get(cx);
    let through =
        |answer| termfiles_protocol::work::Command::ThroughArchive(dir.to_path_buf(), answer);
    if dir.is_dir() || core.ask(through).is_none() {
        return dir.to_path_buf();
    }
    core.ask(|answer| termfiles_protocol::work::Command::NearestDir(dir.to_path_buf(), answer))
        .unwrap_or_else(|| dir.to_path_buf())
}
