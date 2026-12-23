//! What the panel tests share: setting the app up, a terminal in a window,
//! a workspace from a layout, a file pane on a directory of its own, and the
//! gestures and readings several of them make.

use super::*;
use termfiles_ui::pane_makers::PaneMakers;

/// Set the app up the way it starts: gpui-kit's globals (its chrome reads
/// them while it lays itself out, and the draw panics without them) and
/// the built-in keymap, so a simulated keystroke resolves as a real one;
/// and the app's core, with no archives unless a test installed one.
pub fn init_kit(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<termfiles_ui::work::Core>() {
            install_core(None, cx);
        }
        PaneMakers {
            watch_folders: false,
            ..termfiles::app::pane_makers()
        }
        .register(cx);
        gpui_kit::init(cx);
        gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        termfiles_ui::keymap::install(&[], cx).expect("no layout rows to fail");
    });
}

/// Install the app's core, mounting archives as `archives` says.
pub fn install_core(archives: Option<termfiles_core::archives::Archives>, cx: &mut App) {
    let core = termfiles_core::Core::new(archives);
    termfiles_ui::work::Core::new(std::sync::Arc::new(move |command| core.handle(command)))
        .install(cx);
}

/// Install the app's core, keeping the places edited in `file`, `configured`
/// until then, and list them.
pub fn install_places(file: PathBuf, configured: Vec<termfiles_ui::places::Place>, cx: &mut App) {
    let places =
        termfiles_core::places::PlacesFile::new(Some(file), configured, termfiles_ui::is_icon);
    termfiles_ui::places::install(cx, places.read().expect("a places file"));
    let core = termfiles_core::Core::new(None).with_places(places);
    termfiles_ui::work::Core::new(std::sync::Arc::new(move |command| core.handle(command)))
        .install(cx);
}

/// A terminal panel in its own window, showing `text`.
///
/// The child is `cat`, which waits quietly; the text is fed straight into
/// the emulator, since the read loop that would carry real output is not
/// started under the test scheduler.
pub fn terminal_showing<'a>(
    cx: &'a mut TestAppContext,
    text: &'static [u8],
) -> (Entity<TerminalPanel>, &'a mut VisualTestContext) {
    init_kit(cx);
    let (panel, cx) = cx.add_window_view(|window, cx| {
        let start = termfiles_protocol::shells::Start {
            args: vec!["-c".into(), "cat".into()],
            env: Vec::new(),
        };
        TerminalPanel::new(crate::test_programs::SH, &start, None, window, cx).expect("spawn sh")
    });
    cx.update(|_window, cx| {
        panel.update(cx, |panel, cx| {
            panel.pane.update(cx, |terminal, cx| {
                terminal.send(
                    termfiles_terminal_protocol::Command::Feed(text.to_vec()),
                    cx,
                )
            });
            cx.notify();
        });
    });
    cx.run_until_parked();
    (panel, cx)
}

/// The window point a fraction of the way into a cell of the first row.
pub fn cell_point(
    panel: &Entity<TerminalPanel>,
    col: f32,
    cx: &mut VisualTestContext,
) -> gpui::Point<gpui::Pixels> {
    cx.update(|_window, cx| {
        let panel = panel.read(cx);
        let area = panel.area.get().expect("the grid was laid out");
        gpui::Point::new(
            area.origin.x + panel.metrics.advance * col,
            area.origin.y + panel.metrics.line_height * 0.5,
        )
    })
}

/// Wait for `needle` on the panel's screen, pumping the child's output by
/// hand: the read loop is not running under the test scheduler.
///
/// The child is `cat` in a canonical-mode tty, so whatever reached it is
/// echoed back — an escape shows as `^[` — which is the evidence that a
/// report was really written to the child.
pub fn wait_for_screen(
    panel: &Entity<TerminalPanel>,
    needle: &str,
    cx: &mut VisualTestContext,
) -> Result<String, String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let text = cx.update(|_window, cx| {
            panel.update(cx, |panel, cx| {
                panel.pane.update(cx, |terminal, cx| {
                    terminal.read_now(cx);
                    let screen = terminal.screen();
                    let screen = screen.lock().expect("screen lock");
                    (0..screen.rows)
                        .map(|row| {
                            screen
                                .row(row)
                                .iter()
                                .map(|cell| cell.text_or_space())
                                .collect::<String>()
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })
            })
        });
        if text.contains(needle) {
            return Ok(text);
        }
        if std::time::Instant::now() >= deadline {
            return Err(text);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

pub fn selected_text(panel: &Entity<TerminalPanel>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_window, cx| panel.read(cx).pane.read(cx).selected_text())
}

/// How many tabs each group holds, in tree order.
///
/// The measure a drop is judged by: a merge grows one group's count, and a
/// split adds a group. Counting is insensitive to the pane kinds the tests
/// use, unlike naming a group's panel.
pub fn group_sizes(dock: &DockArea) -> Vec<usize> {
    let Some(tree) = dock.layout(DockPlacement::Center) else {
        return Vec::new();
    };
    let mut counts = Vec::new();
    tree.root().walk(&mut |node| {
        if let PaneRef::Tabs { panels, .. } = node.kind() {
            counts.push(panels.len());
        }
    });
    counts
}

/// Press on `from`, drag across to `to`, release there, all with the same
/// modifiers.
///
/// The moves are stepped because the drag starts on the second one: the
/// first only records that the pointer left the press. The modifiers ride
/// on every event, including the release — that is the one the drop reads.
pub fn drag_and_release(
    cx: &mut VisualTestContext,
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    modifiers: Modifiers,
) {
    cx.simulate_mouse_down(from, MouseButton::Left, modifiers);
    cx.run_until_parked();
    for step in 1..=6 {
        let t = step as f32 / 6.0;
        let at = gpui::Point::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        cx.simulate_mouse_move(at, Some(MouseButton::Left), modifiers);
        cx.run_until_parked();
    }
    cx.simulate_mouse_up(to, MouseButton::Left, modifiers);
    cx.run_until_parked();
}

/// A window root that just shows a dock — the smallest `Render` view that
/// can host one, so a test can drive the real `DockArea` in a real window.
pub struct DockHost {
    pub dock: Entity<DockArea>,
}

impl Render for DockHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.dock.clone()
    }
}

/// A workspace built from `text`, and the viewport it was built in.
/// A test layout's text with the programs it names by placeholder (`@cat@`,
/// `@sh@`) put in as the flake builds them (see [`crate::test_programs`]).
pub fn with_programs(text: &str) -> String {
    text.replace("@cat@", crate::test_programs::CAT)
        .replace("@sh@", crate::test_programs::SH)
}

/// The home `~` is read as: the user's, as the window reads it.
pub fn home() -> Option<&'static Path> {
    static HOME: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    HOME.get_or_init(termfiles_files_ui::home_dir).as_deref()
}

pub fn workspace_from<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
) -> (Entity<Workspace>, (f32, f32), &'a mut VisualTestContext) {
    let layout = termfiles_protocol::layout::Layout::parse(
        &with_programs(text),
        termfiles_ui::is_icon,
        home(),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    workspace_of(cx, layout)
}

/// The window built from `layout`, as [`workspace_from`] builds one from
/// text: for a layout changed before it is built.
pub fn workspace_of(
    cx: &mut TestAppContext,
    layout: termfiles_protocol::layout::Layout,
) -> (Entity<Workspace>, (f32, f32), &mut VisualTestContext) {
    workspace_given(cx, layout, Vec::new())
}

/// [`workspace_of`], with the command line having given `given`, which the
/// layout's `"$args.N"` name.
pub fn workspace_given(
    cx: &mut TestAppContext,
    layout: termfiles_protocol::layout::Layout,
    given: Vec<PathBuf>,
) -> (Entity<Workspace>, (f32, f32), &mut VisualTestContext) {
    termfiles_core::layout::check_args(&layout, &given).unwrap_or_else(|err| panic!("{err}"));
    init_kit(cx);
    let viewport = std::rc::Rc::new(std::cell::Cell::new((0.0, 0.0)));
    let (workspace, cx) = cx.add_window_view({
        let viewport = viewport.clone();
        move |window, cx| {
            let size = window.viewport_size();
            viewport.set((f32::from(size.width), f32::from(size.height)));
            Workspace::new(&layout.root, &given, window, cx)
        }
    });
    cx.run_until_parked();
    (workspace, viewport.get(), cx)
}

/// The first panel of each tab group, left to right.
pub fn group_panels(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<EntityId> {
    cx.update(|_window, cx| {
        let dock = workspace.read(cx).dock.read(cx);
        tab_groups(dock)
            .into_iter()
            .filter_map(|group| active_panel_of(dock, group))
            .filter_map(|panel| Some(dock.panel(panel)?.view().entity_id()))
            .collect()
    })
}

pub use crate::scratch::TempDir;

/// The workspace's file panes, in the order it lists its panels.
pub fn file_panels(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<Entity<FilesPanel>> {
    cx.update(|_window, cx| {
        workspace
            .read(cx)
            .all_panels(cx)
            .into_iter()
            .filter_map(|panel| match panel {
                termfiles_ui::panels::panel::Panel::Files(files) => Some(files),
                _ => None,
            })
            .collect()
    })
}

/// The workspace's terminals, in the order it lists its panels.
pub fn terminals(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<Entity<TerminalPanel>> {
    cx.update(|_window, cx| {
        workspace
            .read(cx)
            .all_panels(cx)
            .into_iter()
            .filter_map(|panel| match panel {
                termfiles_ui::panels::panel::Panel::Terminal(terminal) => Some(terminal),
                _ => None,
            })
            .collect()
    })
}

/// Let real time pass, and the test clock with it, until `done` holds:
/// for what another thread or process does (a watcher, a shell). Panics
/// after a few seconds, saying it never came to `what`.
pub fn wait_until(
    what: &str,
    cx: &mut VisualTestContext,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "never {what}");
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(50));
    }
}

/// The file pane showing `dir`; panics if there is none.
pub fn files_on(
    workspace: &Entity<Workspace>,
    dir: &Path,
    cx: &mut VisualTestContext,
) -> Entity<FilesPanel> {
    let panels = file_panels(workspace, cx);
    cx.update(|_window, cx| {
        panels
            .into_iter()
            .find(|files| files.read(cx).cwd(cx) == dir)
            .unwrap_or_else(|| panic!("no file pane on {}", dir.display()))
    })
}

/// The directory a file pane shows.
pub fn cwd_of(files: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> PathBuf {
    cx.update(|_, cx| files.read(cx).cwd(cx))
}

/// The names a file pane lists, in the order it shows them.
pub fn listed_names(files: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_window, cx| {
        let pane = files.read(cx).pane.read(cx).state();
        pane.rows()
            .iter()
            .map(|row| pane.entries()[row.entry].name.clone())
            .collect()
    })
}

/// A file pane on a fresh directory holding `names` (a name ending in
/// `/` a directory), focused.
pub fn files_in<'a>(
    cx: &'a mut TestAppContext,
    test: &str,
    names: &[&str],
) -> (Entity<FilesPanel>, TempDir, &'a mut VisualTestContext) {
    init_kit(cx);
    let dir = TempDir::new(&format!("search-{test}"));
    for name in names {
        match name.strip_suffix('/') {
            Some(sub) => std::fs::create_dir_all(dir.join(sub)).unwrap(),
            None => std::fs::write(dir.join(name), "").unwrap(),
        }
    }
    let start = dir.to_path_buf();
    let (panel, cx) = cx.add_window_view(move |window, cx| {
        let mut panel = FilesPanel::new(start, cx);
        panel.reload(cx);
        panel.focus.focus(window, cx);
        panel
    });
    cx.run_until_parked();
    (panel, dir, cx)
}

/// The names the pane shows, in the order shown, and whether its search
/// bar is open.
pub fn shown(panel: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> (Vec<String>, bool) {
    cx.update(|_window, cx| {
        let panel = panel.read(cx);
        let pane = panel.pane.read(cx).state();
        let names = pane
            .rows()
            .iter()
            .map(|row| pane.entries()[row.entry].name.clone())
            .collect();
        (names, panel.searching())
    })
}

/// `list` as owned names, to compare with what a pane shows.
pub fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| name.to_string()).collect()
}

/// A workspace put together by hand around `dock`, with nothing set up but
/// `floating` afloat over it, new panels starting where `primary_files` is,
/// and `escape` the Esc that cancels a drag or leaves editing (or a
/// subscription to nothing). For a test of one piece of the window, not of a layout.
pub fn bare_workspace(
    dock: Entity<DockArea>,
    primary_files: gpui::WeakEntity<FilesPanel>,
    floating: Vec<FloatingPanel>,
    escape: gpui::Subscription,
) -> Workspace {
    Workspace {
        prompt: None,
        saving: Saving::default(),
        notice: None,
        dock,
        primary_files,
        floating,
        dock_shared: DockShared::default(),
        drag: Default::default(),
        editing: None,
        attachments: Default::default(),
        feeds: Default::default(),
        cards_shown: None,
        pane_names: Default::default(),
        heard: None,
        clipboard: None,
        modals: Default::default(),
        held_archives: Default::default(),
        groups: Default::default(),
        picker: None,
        _escape: escape,
        missed: Default::default(),
        just_shown: false,
    }
}

/// The window drawn again, once whatever was pending has run: the shared
/// bounds, the bar and the edit controls catch up with the last change.
pub fn redraw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

/// Start editing the window, or stop, as the palette's command does.
pub fn toggle_editing(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.toggle_edit_mode(cx)));
    redraw(cx);
}

/// Click the edit control `what` of the group `node`.
pub fn click_control(what: &str, node: NodeId, cx: &mut VisualTestContext) {
    click_selector(format!("edit-{what} {node:?}"), cx);
}

/// Click the button `what` of the bar over the window being edited.
pub fn click_bar(what: &str, cx: &mut VisualTestContext) {
    click_selector(format!("edit-{what}"), cx);
}

/// Click the middle of what is drawn as `selector`, and draw again.
fn click_selector(selector: String, cx: &mut VisualTestContext) {
    let at = cx
        .debug_bounds(selector.clone().leak())
        .unwrap_or_else(|| panic!("{selector} drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    redraw(cx);
}

/// What the card over each pane says, a heading and then its lines, the
/// pane chosen first; none while none are shown.
pub fn cards(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<(EntityId, Vec<String>)> {
    redraw(cx);
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .pane_cards(cx)
            .into_iter()
            .map(|card| {
                let said = card.sections.into_iter().flat_map(|section| {
                    std::iter::once(section.heading)
                        .chain(section.lines)
                        .map(|line| line.to_string())
                });
                (card.pane, said.collect())
            })
            .collect()
    })
}

/// Whether a card is drawn over `pane`.
pub fn drawn(pane: EntityId, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(format!("pane-card {pane}").leak())
        .is_some()
}
