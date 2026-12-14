//! The links in a terminal's text: pointed out while Ctrl is held, opened by
//! Ctrl+click and from the menu, and left alone by every other click.

use super::*;
use crate::file_drops::notice;
use std::sync::{Arc, Mutex};
use termfiles_protocol::work::{Command, Target};

/// A workspace of one terminal showing `text`, where what is to be opened is
/// noted instead: nothing is started.
struct Opening {
    opened: Arc<Mutex<Vec<Target>>>,
    panel: Entity<TerminalPanel>,
    workspace: Entity<Workspace>,
}

impl Opening {
    fn new<'a>(cx: &'a mut TestAppContext, text: &str) -> (Self, &'a mut VisualTestContext) {
        termfiles_ui::panels::terminal::READ_BY_HAND.set(true);
        let opened = Arc::new(Mutex::new(Vec::new()));
        let core = termfiles_core::Core::new(None);
        let noted = opened.clone();
        let core = termfiles_ui::work::Core::new(Arc::new(move |command| match command {
            Command::Open { target, answer, .. } => {
                noted.lock().unwrap().push(target);
                answer.give(Ok(()));
            }
            other => core.handle(other),
        }));
        cx.update(|cx| core.install(cx));
        let (workspace, _, cx) = workspace_from(
            cx,
            "version = 1\n[root]\ntabs = [{ terminal = { shell = \"@cat@\" } }]\n",
        );
        let panel = cx.update(|_window, cx| {
            // Not the desktop's, whose default for a file would be asked for.
            let mut settings = termfiles_ui::settings::get(cx).clone();
            settings.files.opener = "opener".into();
            termfiles_ui::settings::install(cx, settings);
            let dock = workspace.read(cx).dock.read(cx);
            let panel = active_panel_of(dock, tab_groups(dock)[0]).expect("a tab");
            let view = dock.panel(panel).expect("its panel").view();
            view.downcast::<TerminalPanel>().expect("a terminal")
        });
        let opening = Self {
            opened,
            panel,
            workspace,
        };
        opening.show(text, cx);
        (opening, cx)
    }

    /// Show `text` as though the child had written it.
    fn show(&self, text: &str, cx: &mut VisualTestContext) {
        let fed = termfiles_terminal_protocol::Command::Feed(text.as_bytes().to_vec());
        cx.update(|_window, cx| {
            let pane = self.panel.read(cx).pane.clone();
            pane.update(cx, |pane, cx| pane.send(fed, cx));
        });
        cx.run_until_parked();
    }

    fn at(&self, col: f32, cx: &mut VisualTestContext) -> gpui::Point<gpui::Pixels> {
        cell_point(&self.panel, col, cx)
    }

    /// The address a click would open now.
    fn shown(&self, cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_window, cx| {
            let shown = &self.panel.read(cx).hyperlinks.shown;
            shown.as_ref().map(|link| link.address.clone())
        })
    }

    /// What has been opened so far.
    fn opened(&self) -> Vec<Target> {
        self.opened.lock().unwrap().clone()
    }
}

fn copied(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn address(address: &str) -> Target {
    Target::Address(address.into())
}

#[gpui::test]
fn ctrl_points_out_the_link_under_the_pointer(cx: &mut TestAppContext) {
    let (opening, cx) = Opening::new(cx, "see http://a.org/b now");
    let on = opening.at(6.5, cx);
    let off = opening.at(1.5, cx);

    cx.simulate_mouse_move(on, None, Modifiers::none());
    assert_eq!(opening.shown(cx), None, "not without Ctrl");
    // The terminal has to have focus to hear of a key held without a move.
    cx.simulate_click(on, Modifiers::none());
    cx.simulate_modifiers_change(Modifiers::secondary_key());
    assert_eq!(opening.shown(cx).as_deref(), Some("http://a.org/b"));
    cx.simulate_mouse_move(off, None, Modifiers::secondary_key());
    assert_eq!(opening.shown(cx), None);
    cx.simulate_mouse_move(on, None, Modifiers::secondary_key());
    assert_eq!(opening.shown(cx).as_deref(), Some("http://a.org/b"));
    // What is written over it meanwhile takes it away.
    opening.show("\x1b[2J", cx);
    assert_eq!(opening.shown(cx), None);
    opening.show("\x1b[Hsee http://c.org", cx);
    assert_eq!(opening.shown(cx).as_deref(), Some("http://c.org"));
    cx.simulate_modifiers_change(Modifiers::none());
    assert_eq!(opening.shown(cx), None);
}

#[gpui::test]
fn ctrl_click_opens_a_link(cx: &mut TestAppContext) {
    let (opening, cx) = Opening::new(cx, "see http://a.org/?b=$(id)&c now");
    let at = opening.at(6.5, cx);
    cx.simulate_click(at, Modifiers::secondary_key());
    cx.run_until_parked();
    assert_eq!(opening.opened(), [address("http://a.org/?b=$(id)&c")]);
    assert_eq!(selected_text(&opening.panel, cx), None);
}

#[gpui::test]
fn a_plain_click_and_a_drag_open_nothing(cx: &mut TestAppContext) {
    let (opening, cx) = Opening::new(cx, "http://a.org");
    let from = opening.at(7.1, cx);
    let to = opening.at(11.9, cx);
    let beside = opening.at(14.5, cx);
    cx.simulate_click(from, Modifiers::none());
    cx.simulate_click(beside, Modifiers::secondary_key());
    drag_and_release(cx, from, to, Modifiers::none());
    assert_eq!(selected_text(&opening.panel, cx).as_deref(), Some("a.org"));
    // A drag selects with Ctrl held too. (The click between keeps the two
    // presses in one place from being a double click.)
    cx.simulate_click(beside, Modifiers::none());
    drag_and_release(cx, from, to, Modifiers::secondary_key());
    assert_eq!(selected_text(&opening.panel, cx).as_deref(), Some("a.org"));
    assert_eq!(opening.opened(), []);
}

/// Where the text is not the address, the address is shown while the link
/// is pointed out, and is what opens.
#[gpui::test]
fn a_marked_link_shows_where_it_goes(cx: &mut TestAppContext) {
    let (opening, cx) = Opening::new(
        cx,
        "\x1b]8;;https://evil.org/\x07http://good.org\x1b]8;;\x07 http://a.org",
    );
    let marked = opening.at(3.5, cx);
    let written = opening.at(18.5, cx);
    cx.simulate_mouse_move(written, None, Modifiers::secondary_key());
    cx.run_until_parked();
    assert!(cx.debug_bounds("hyperlink-address").is_none());
    cx.simulate_mouse_move(marked, None, Modifiers::secondary_key());
    cx.run_until_parked();
    assert!(cx.debug_bounds("hyperlink-address").is_some());
    cx.simulate_click(marked, Modifiers::secondary_key());
    cx.run_until_parked();
    assert_eq!(opening.opened(), [address("https://evil.org/")]);
}

#[gpui::test]
fn a_link_of_a_kind_not_opened_is_not_pointed_out(cx: &mut TestAppContext) {
    let (opening, cx) = Opening::new(cx, "\x1b]8;;ssh://-oProxyCommand=x/\x07here\x1b]8;;\x07");
    let at = opening.at(1.5, cx);
    cx.simulate_mouse_move(at, None, Modifiers::secondary_key());
    assert_eq!(opening.shown(cx), None);
    cx.simulate_click(at, Modifiers::secondary_key());
    cx.run_until_parked();
    // It can be copied, the first thing the menu offers for it.
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(copied(cx).as_deref(), Some("ssh://-oProxyCommand=x/"));
    assert_eq!(opening.opened(), []);
}

/// A `file:` link opens as its file does from a file pane, given by its
/// path; one on another machine says so.
#[gpui::test]
fn a_file_link_opens_its_file(cx: &mut TestAppContext) {
    let (opening, cx) = Opening::new(cx, "file:///tmp/a%20b");
    let at = opening.at(3.5, cx);
    cx.simulate_click(at, Modifiers::secondary_key());
    cx.run_until_parked();
    assert_eq!(opening.opened(), [Target::File("/tmp/a b".into())]);

    opening.show("\x1b[2J\x1b[Hfile://elsewhere.invalid/a", cx);
    cx.simulate_click(at, Modifiers::secondary_key());
    cx.run_until_parked();
    let said = notice(&opening.workspace, cx).expect("a notice");
    assert!(said.ends_with("it is on another machine"), "{said}");
}

/// A program tracking the mouse gets a Ctrl+click, and Shift takes it back,
/// as it does a selection.
#[gpui::test]
fn a_child_that_tracks_the_mouse_gets_ctrl_click_and_shift_takes_it_back(cx: &mut TestAppContext) {
    let (opening, cx) = Opening::new(cx, "\x1b[?1000h\x1b[?1006hhttp://a.org\r\n");
    let at = opening.at(2.5, cx);
    cx.simulate_mouse_move(at, None, Modifiers::secondary_key());
    assert_eq!(opening.shown(cx), None);
    cx.simulate_click(at, Modifiers::secondary_key());
    cx.run_until_parked();
    wait_for_screen(&opening.panel, "^[[<16;3;1M^[[<16;3;1m", cx)
        .unwrap_or_else(|screen| panic!("the click never reached the child:\n{screen}"));
    assert_eq!(opening.opened(), []);

    let both = Modifiers {
        shift: true,
        ..Modifiers::secondary_key()
    };
    cx.simulate_mouse_move(at, None, both);
    assert_eq!(opening.shown(cx).as_deref(), Some("http://a.org"));
    cx.simulate_click(at, both);
    cx.run_until_parked();
    assert_eq!(opening.opened(), [address("http://a.org")]);
}

/// A right click on a link offers it at the menu's top: opening it, then
/// copying it.
#[gpui::test]
fn the_menu_opens_and_copies_the_link_right_clicked(cx: &mut TestAppContext) {
    let (opening, cx) = Opening::new(cx, "\x1b]8;;http://a.org/x\x07here\x1b]8;;\x07 and nothing");
    let at = opening.at(1.5, cx);
    for keys in ["down enter", "down down enter"] {
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    }
    assert_eq!(opening.opened(), [address("http://a.org/x")]);
    assert_eq!(copied(cx).as_deref(), Some("http://a.org/x"));
}
