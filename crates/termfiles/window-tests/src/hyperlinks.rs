//! The links in a terminal's text: pointed out while Ctrl is held, opened by
//! Ctrl+click and from the menu, dragged with Ctrl held, and left alone by
//! every other click.

use super::*;
use crate::cancelled_drags::drag_escape_release;
use crate::file_drops::{Scratch, notice};
use crate::preview::{shown as previewed, the_preview};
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
        Self::in_layout(
            cx,
            "version = 1\n[root]\ntabs = [{ terminal = { shell = \"@cat@\" } }]\n",
            text,
        )
    }

    /// The same in the first pane of `layout`, a terminal.
    fn in_layout<'a>(
        cx: &'a mut TestAppContext,
        layout: &str,
        text: &str,
    ) -> (Self, &'a mut VisualTestContext) {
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
        let (workspace, _, cx) = workspace_from(cx, layout);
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
    // Off a link, a drag selects with Ctrl held too, over one as well.
    drag_and_release(cx, beside, from, Modifiers::secondary_key());
    let selected = selected_text(&opening.panel, cx).expect("a selection");
    assert_eq!(selected.trim_end(), "a.org");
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

/// A link to a folder moves the terminal it is in, and the panes linked with
/// it, as a `cd` typed there would; nothing is opened.
#[gpui::test]
fn a_folder_link_moves_its_terminal(cx: &mut TestAppContext) {
    let dir = Scratch::new("folder-link");
    let layout = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ terminal = { dir = "/", shell = "@sh@", link = "x" } }] },
          { tabs = [{ files = { dir = "/", link = "x" } }] },
        ]
    "#;
    let (opening, cx) = Opening::in_layout(cx, layout, "");
    cx.executor().allow_parking();
    let files = file_panels(&opening.workspace, cx).remove(0);
    let to = dir.path("b/sub");
    opening.show(&format!("\x1b[2J\x1b[Hfile://{}", to.display()), cx);
    let at = opening.at(3.5, cx);
    let take = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| opening.panel.update(cx, |panel, _| panel.take_cd()))
    };

    // Not a shell termfiles can move, as far as it has said.
    cx.simulate_click(at, Modifiers::secondary_key());
    cx.run_until_parked();
    let said = notice(&opening.workspace, cx).expect("a notice");
    assert!(said.ends_with("does not run termfiles' script"), "{said}");

    cx.update(|_, cx| opening.panel.update(cx, |panel, cx| panel.shell_ready(cx)));
    assert_eq!(take(cx), None, "what was refused does not wait");
    cx.simulate_click(at, Modifiers::secondary_key());
    cx.run_until_parked();
    assert_eq!(take(cx).as_ref(), Some(&to));

    // This shell has no script to go there by: typed, as the script
    // would, on a line without the key it was sent.
    let cd = termfiles_terminal_protocol::Command::TypeText(format!("\ncd '{}'\n", to.display()));
    cx.update(|_, cx| {
        let pane = opening.panel.read(cx).pane.clone();
        pane.update(cx, |pane, cx| pane.send(cd, cx));
    });
    wait_until("followed", cx, |cx| {
        cx.update(|_, cx| opening.panel.update(cx, |panel, cx| panel.read_by_hand(cx)));
        cx.run_until_parked();
        cwd_of(&files, cx) == to
    });
    assert_eq!(opening.opened(), []);
}

/// While a program runs, the move waits for the prompt, and says so.
#[gpui::test]
fn a_folder_link_waits_for_the_program_running(cx: &mut TestAppContext) {
    let dir = Scratch::new("folder-link-waits");
    let to = dir.path("b/sub");
    let (opening, cx) = Opening::new(cx, &format!("file://{}", to.display()));
    cx.update(|_, cx| opening.panel.update(cx, |panel, cx| panel.shell_ready(cx)));
    let at = opening.at(3.5, cx);
    cx.simulate_click(at, Modifiers::secondary_key());
    cx.run_until_parked();
    let said = notice(&opening.workspace, cx).expect("a notice");
    assert!(said.ends_with("once the prompt is back"), "{said}");
    let waiting = cx.update(|_, cx| opening.panel.read(cx).pending_cd());
    assert_eq!(waiting, Some(to));
    assert_eq!(opening.opened(), []);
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

/// The terminal a link is dragged from, another, a file pane on `b` and a
/// preview, side by side.
fn beside_others(dir: &Scratch) -> String {
    format!(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          {{ tabs = [{{ terminal = {{ shell = "@cat@" }} }}] }},
          {{ tabs = [{{ terminal = {{ shell = "@cat@" }} }}] }},
          {{ tabs = [{{ files = {{ dir = "{}" }} }}] }},
          {{ tabs = [{{ preview = {{}} }}] }},
        ]
        "#,
        dir.path("b").display()
    )
}

impl Opening {
    /// The middle of the `nth` group's pane.
    fn group(&self, nth: usize, cx: &mut VisualTestContext) -> gpui::Point<gpui::Pixels> {
        cx.update(|_window, cx| {
            let workspace = self.workspace.read(cx);
            let group = tab_groups(workspace.dock.read(cx))[nth];
            workspace.dock_shared.bounds(group).expect("drawn").center()
        })
    }

    /// The second terminal of [`beside_others`].
    fn other(&self, cx: &mut VisualTestContext) -> Entity<TerminalPanel> {
        cx.update(|_window, cx| {
            let dock = self.workspace.read(cx).dock.read(cx);
            let panel = active_panel_of(dock, tab_groups(dock)[1]).expect("a tab");
            let view = dock.panel(panel).expect("its panel").view();
            view.downcast::<TerminalPanel>().expect("a terminal")
        })
    }
}

/// A link dropped on a terminal is typed there, quoted, and not run; nor is
/// anything selected where it came from, or opened.
#[gpui::test]
fn a_link_dragged_to_a_terminal_is_typed_there(cx: &mut TestAppContext) {
    let dir = Scratch::new("link-typed");
    let text = "http://a.org/?b=$(id)&c";
    let (opening, cx) = Opening::in_layout(cx, &beside_others(&dir), text);
    let (from, to) = (opening.at(2.5, cx), opening.group(1, cx));
    drag_and_release(cx, from, to, Modifiers::secondary_key());
    let other = opening.other(cx);
    wait_for_screen(&other, "'http://a.org", cx)
        .unwrap_or_else(|screen| panic!("the link was not typed:\n{screen}"));
    assert_eq!(selected_text(&opening.panel, cx), None);
    assert!(
        cx.update(|window, cx| other.read(cx).focus.is_focused(window)),
        "it takes focus, for the rest of the command"
    );
    assert_eq!(opening.opened(), []);

    // A file is typed by its path, as one dragged from a file pane.
    opening.show("\x1b[2J\x1b[Hfile:///tmp/a%20b", cx);
    drag_and_release(cx, from, to, Modifiers::secondary_key());
    wait_for_screen(&other, "'/tmp/a b'", cx)
        .unwrap_or_else(|screen| panic!("the path was not typed:\n{screen}"));

    // One that holds a key, which could run something, is not dragged.
    opening.show("\x1b[2J\x1b[Hfile:///tmp/a%0Aid", cx);
    drag_and_release(cx, from, to, Modifiers::secondary_key());
    let said = notice(&opening.workspace, cx).expect("a notice");
    assert!(said.contains("control character"), "{said}");
}

/// The terminal it comes from takes it too, away from where it was picked up:
/// within a slip of the hand, it was a click.
#[gpui::test]
fn a_link_dropped_where_it_came_from_is_typed_or_opened(cx: &mut TestAppContext) {
    let (opening, cx) = Opening::new(cx, "see http://a.org/x\r\n");
    let from = opening.at(6.5, cx);
    let slip = from + gpui::Point::new(px(3.0), px(0.0));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::secondary_key());
    cx.simulate_mouse_move(slip, Some(MouseButton::Left), Modifiers::secondary_key());
    cx.simulate_mouse_up(slip, MouseButton::Left, Modifiers::secondary_key());
    cx.run_until_parked();
    assert_eq!(opening.opened(), [address("http://a.org/x")]);

    // Not the same place, which would be a double click.
    let (from, to) = (opening.at(12.5, cx), opening.at(30.5, cx));
    drag_and_release(cx, from, to, Modifiers::secondary_key());
    wait_for_screen(&opening.panel, "\nhttp://a.org/x", cx)
        .unwrap_or_else(|screen| panic!("the link was not typed:\n{screen}"));
    assert_eq!(opening.opened().len(), 1);
}

#[gpui::test]
fn a_preview_shows_a_file_link_and_takes_no_other(cx: &mut TestAppContext) {
    let dir = Scratch::new("link-previewed");
    let note = dir.path("a/note");
    let text = format!("file://{}", note.display());
    let (opening, cx) = Opening::in_layout(cx, &beside_others(&dir), "http://a.org");
    let (from, to) = (opening.at(2.5, cx), opening.group(3, cx));
    let preview = the_preview(&opening.workspace, cx);

    drag_and_release(cx, from, to, Modifiers::secondary_key());
    assert_eq!(previewed(&preview, cx), (None, None));

    opening.show(&format!("\x1b[2J\x1b[H{text}"), cx);
    drag_and_release(cx, from, to, Modifiers::secondary_key());
    let (path, content) = previewed(&preview, cx);
    assert_eq!(path, Some(note));
    assert!(content.is_some());
}

/// A file pane goes to what a link names, and neither moves nor copies it,
/// even over a folder's row and with no key held: a program printed the link.
#[gpui::test]
fn a_file_pane_goes_to_a_link_dropped_on_it(cx: &mut TestAppContext) {
    let dir = Scratch::new("link-gone-to");
    let (opening, cx) = Opening::in_layout(cx, &beside_others(&dir), "http://a.org");
    let (from, beside) = (opening.at(2.5, cx), opening.group(2, cx));
    let files = files_on(&opening.workspace, &dir.path("b"), cx);

    // It takes no address.
    drag_and_release(cx, from, beside, Modifiers::secondary_key());
    assert_eq!(cwd_of(&files, cx), dir.path("b"));

    // A file is shown in its folder, under the cursor.
    let link = format!("\x1b[2J\x1b[Hfile://{}", dir.path("a/note").display());
    opening.show(&link, cx);
    let row = format!("file-row {}", dir.path("b/sub").display());
    let row = cx.debug_bounds(row.leak()).expect("a row").center();
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::secondary_key());
    cx.run_until_parked();
    cx.simulate_mouse_move(row, Some(MouseButton::Left), Modifiers::secondary_key());
    cx.simulate_mouse_move(row, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(row, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(cwd_of(&files, cx), dir.path("a"));
    let cursor = cx.update(|_, cx| files.read(cx).cursor_path(cx));
    assert_eq!(cursor, Some(dir.path("a/note")));
    assert!(dir.path("a/note").exists(), "it was not moved");
    assert!(!dir.path("b/sub/note").exists(), "nor copied");

    // A folder is gone into.
    let link = format!("\x1b[2J\x1b[Hfile://{}", dir.path("b/sub").display());
    opening.show(&link, cx);
    drag_and_release(cx, from, beside, Modifiers::secondary_key());
    assert_eq!(cwd_of(&files, cx), dir.path("b/sub"));

    // One with nothing there is said so.
    let link = format!("\x1b[2J\x1b[Hfile://{}", dir.path("gone").display());
    opening.show(&link, cx);
    drag_and_release(cx, from, beside, Modifiers::secondary_key());
    assert_eq!(cwd_of(&files, cx), dir.path("b/sub"));
    let said = notice(&opening.workspace, cx).expect("a notice");
    assert!(said.starts_with("there is no file or folder at"), "{said}");
}

#[gpui::test]
fn esc_lets_go_of_a_dragged_link(cx: &mut TestAppContext) {
    let dir = Scratch::new("link-escape");
    let (opening, cx) = Opening::in_layout(cx, &beside_others(&dir), "http://a.org");
    let from = opening.at(2.5, cx);
    let there = opening.group(1, cx);
    drag_escape_release(cx, from, there, Modifiers::secondary_key());
    // Released on the link itself, it opens nothing either. (From another
    // place, as a second press in one is a double click.)
    let (from, along) = (opening.at(5.5, cx), opening.at(10.5, cx));
    drag_escape_release(cx, from, along, Modifiers::secondary_key());
    assert_eq!(opening.opened(), []);
    assert_eq!(selected_text(&opening.panel, cx), None);
    // What is typed next is all there is.
    let other = opening.other(cx);
    cx.update(|_window, cx| {
        let typed = termfiles_terminal_protocol::Command::Paste("after".into());
        let pane = other.read(cx).pane.clone();
        pane.update(cx, |pane, cx| pane.send(typed, cx));
    });
    let screen = wait_for_screen(&other, "after", cx).expect("what was typed");
    assert_eq!(screen.trim(), "after");
}

/// A link that does not open is not dragged either, and says why.
#[gpui::test]
fn a_link_to_another_machine_is_not_dragged(cx: &mut TestAppContext) {
    let (opening, cx) = Opening::new(cx, "file://elsewhere.invalid/a");
    let (from, to) = (opening.at(2.5, cx), opening.at(12.5, cx));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::secondary_key());
    cx.run_until_parked();
    for _ in 0..2 {
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::secondary_key());
        cx.run_until_parked();
    }
    assert!(!cx.update(|_, cx| cx.has_active_drag()));
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::secondary_key());
    cx.run_until_parked();
    let said = notice(&opening.workspace, cx).expect("a notice");
    assert!(said.ends_with("it is on another machine"), "{said}");
    assert_eq!(selected_text(&opening.panel, cx), None);
}

/// While a program has the mouse, Ctrl+drag is its own, and Shift takes it
/// back, as it does a click.
#[gpui::test]
fn a_link_is_dragged_with_shift_too_while_a_child_tracks_the_mouse(cx: &mut TestAppContext) {
    let (opening, cx) = Opening::new(cx, "\x1b[?1002h\x1b[?1006hhttp://a.org\r\n");
    let (from, to) = (opening.at(2.5, cx), opening.at(20.5, cx));
    let dragged = |modifiers, cx: &mut VisualTestContext| {
        cx.simulate_mouse_down(from, MouseButton::Left, modifiers);
        cx.run_until_parked();
        cx.simulate_mouse_move(to, Some(MouseButton::Left), modifiers);
        let dragged = cx.update(|_, cx| cx.has_active_drag());
        cx.simulate_mouse_up(to, MouseButton::Left, modifiers);
        cx.run_until_parked();
        dragged
    };
    assert!(!dragged(Modifiers::secondary_key(), cx));
    let both = Modifiers {
        shift: true,
        ..Modifiers::secondary_key()
    };
    assert!(dragged(both, cx));
}
