//! Hiding the window and showing it again: its panes stay as they were, go on
//! meanwhile, and work in the window they are shown in.

use std::fs;

use super::compressing::{name_in, open_on};
use super::file_drops::{Scratch, focus_pane, listed, notice};
use super::*;
use gpui::WindowOptions;
use termfiles_ui::HideableWindow;
use termfiles_ui::panels::terminal::TerminalExited;

/// The window of a test, which can be hidden.
struct Hideable(HideableWindow);

impl Hideable {
    fn new(cx: &mut VisualTestContext) -> Self {
        let window = cx.windows()[0].downcast().expect("the workspace's window");
        let mut hideable = cx.cx.update(|cx| {
            HideableWindow::new(|_| WindowOptions::default(), move |_, _| Ok(window), cx)
        });
        cx.cx.update(|cx| hideable.open(cx)).expect("open already");
        Self(hideable)
    }

    fn say(&mut self, words: &str, cx: &TestAppContext) -> Result<String, String> {
        let words: Vec<String> = words.split(' ').map(str::to_string).collect();
        self.0.answer(&words, &mut cx.to_async())
    }

    fn hide(&mut self, cx: &mut VisualTestContext) {
        assert_eq!(self.say("hide", cx), Ok(String::new()));
        cx.run_until_parked();
        assert!(cx.windows().is_empty(), "hidden");
    }

    /// Show it; the new window, to go on in.
    fn show(&mut self, cx: &TestAppContext) -> VisualTestContext {
        assert_eq!(self.say("show", cx), Ok(String::new()));
        let window = self.0.window().expect("shown");
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.update(|window, _| window.activate_window());
        redraw(&mut cx);
        cx
    }
}

/// Two file panes, and a terminal that feeds its directory to the one of them
/// focused last.
const FED: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { tabs = [{ files = { dir = "/", name = "a", feeds = [{ dir = ["t"] }] } }] },
      { tabs = [{ files = { dir = "/tmp", name = "b", feeds = [{ dir = ["t"] }] } }] },
      { tabs = [{ terminal = { dir = "/usr", shell = "@cat@", name = "t", feeds = [{ dir = ["a", "b"], only = "last-focused" }] } }] },
    ]
"#;

fn moved(terminal: &Entity<TerminalPanel>, to: &str, cx: &mut TestAppContext) {
    cx.update(|cx| terminal.update(cx, |_, cx| cx.emit(TerminalMoved(to.into()))));
    cx.run_until_parked();
}

/// What had focus has it again; a pane focused in the new window is the last
/// focused; and a terminal that moved while hidden was followed.
#[gpui::test]
fn focus_and_feeds_go_on_in_the_new_window(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, FED);
    let mut window = Hideable::new(cx);
    let [a, b] = file_panels(&workspace, cx)[..].to_vec().try_into().unwrap();
    let terminal = terminals(&workspace, cx).remove(0);
    let id = terminal.entity_id().as_u64().to_string();
    cx.update(|window, _| window.activate_window());
    focus_pane(&workspace, Path::new("/tmp"), cx);

    window.hide(cx);
    moved(&terminal, "/var", cx);
    assert_eq!(window.say(&format!("shell-ready {id}"), cx), Ok("".into()));
    let cx = &mut window.show(cx);
    assert_eq!(cwd_of(&b, cx), PathBuf::from("/var"), "followed meanwhile");
    assert!(cx.update(|window, cx| b.read(cx).focus.is_focused(window)));

    focus_pane(&workspace, Path::new("/"), cx);
    assert_eq!(window.say(&format!("take-cd {id}"), cx), Ok("/".into()));
    moved(&terminal, "/usr", cx);
    assert_eq!(cwd_of(&a, cx), PathBuf::from("/usr"), "a is the last now");
    assert_eq!(cwd_of(&b, cx), PathBuf::from("/var"), "b stays");
}

/// Hidden and shown again and again, the window's keys reach it.
#[gpui::test]
fn keys_work_each_time_it_is_shown(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, FED);
    let mut window = Hideable::new(cx);
    let mut cx = VisualTestContext::from_window(cx.windows()[0], cx);
    for _ in 0..3 {
        assert_eq!(window.say("toggle", &cx), Ok("".into()));
        assert!(cx.windows().is_empty(), "hidden");
        cx = window.show(&cx);
        let open =
            |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).palette().is_some());
        cx.simulate_keystrokes("ctrl-shift-p");
        assert!(open(&mut cx));
        cx.simulate_keystrokes("escape");
        assert!(!open(&mut cx));
        let editing =
            |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).editing.is_some());
        toggle_editing(&workspace, &mut cx);
        assert!(editing(&mut cx));
        cx.simulate_keystrokes("escape");
        assert!(!editing(&mut cx), "Esc is heard in the new window");
    }
}

/// A terminal whose program ends while the window is hidden is gone once it is
/// shown, and focus is with another.
#[gpui::test]
fn a_terminal_that_ended_meanwhile_is_closed(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, FED);
    let mut window = Hideable::new(cx);
    let terminal = terminals(&workspace, cx).remove(0);
    cx.update(|window, cx| terminal.read(cx).focus.clone().focus(window, cx));
    window.hide(cx);
    cx.cx
        .update(|cx| terminal.update(cx, |_, cx| cx.emit(TerminalExited)));
    assert!(!cx.cx.update(|cx| workspace.read(cx).has_ended(cx)));

    let cx = &mut window.show(cx);
    assert!(terminals(&workspace, cx).is_empty());
    let panes = file_panels(&workspace, cx);
    assert!(cx.update(|window, cx| {
        panes
            .iter()
            .any(|pane| pane.read(cx).focus.is_focused(window))
    }));
}

/// With every program ended, and only what closes with them beside, nothing is
/// left to show.
#[gpui::test]
fn nothing_is_left_once_every_program_has_ended(cx: &mut TestAppContext) {
    // Read by hand, not by the terminal's loop: see `READ_BY_HAND`.
    termfiles_ui::panels::terminal::READ_BY_HAND.set(true);
    let layout = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/", attached-to-all = ["a", "b"] } }] },
          { tabs = [{ terminal = { shell = "@cat@", name = "a" } }, { terminal = { shell = "@cat@", name = "b" } }] },
        ]
    "#;
    let (workspace, _, cx) = workspace_from(cx, layout);
    cx.executor().allow_parking();
    let mut window = Hideable::new(cx);
    let shells = terminals(&workspace, cx);
    window.hide(cx);
    let ended = |cx: &mut VisualTestContext| {
        cx.cx.update(|cx| {
            for shell in &shells {
                shell.update(cx, |shell, cx| shell.read_by_hand(cx));
            }
            workspace.read(cx).has_ended(cx)
        })
    };
    let end = |shell: &Entity<TerminalPanel>, cx: &mut VisualTestContext| {
        cx.cx.update(|cx| {
            let pane = shell.read(cx).pane.clone();
            // Ctrl-D: the end of what `cat` reads.
            let end = termfiles_terminal_protocol::Command::TypeText("\u{4}".into());
            pane.update(cx, |pane, cx| pane.send(end, cx));
        });
        wait_until("ended", cx, |cx| {
            cx.cx.update(|cx| {
                shell.update(cx, |shell, cx| shell.read_by_hand(cx));
                !shell.read(cx).pane.read(cx).is_running()
            })
        });
    };
    end(&shells[0], cx);
    assert!(!ended(cx), "one runs on");
    end(&shells[1], cx);
    assert!(ended(cx));
    termfiles_ui::panels::terminal::READ_BY_HAND.set(false);
}

/// Hiding sets a name being typed, as focus leaving it does, and leaves a
/// dialog open, and a search as it was typed.
#[gpui::test]
fn what_is_typed_is_not_lost(cx: &mut TestAppContext) {
    let dir = Scratch::new("hidden");
    fs::write(dir.path("b/bravo"), "").unwrap();
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let mut window = Hideable::new(cx);
    cx.update(|window, _| window.activate_window());

    focus_pane(&workspace, &dir.path("a"), cx);
    cx.simulate_keystrokes("down f2 ctrl-a");
    cx.simulate_input("renamed");
    window.hide(cx);
    let cx = &mut window.show(cx);
    assert!(dir.path("a/renamed").exists(), "renamed");

    focus_pane(&workspace, &dir.path("b"), cx);
    cx.simulate_keystrokes("r");
    window.hide(cx);
    let cx = &mut window.show(cx);
    assert_eq!(listed(&workspace, &dir.path("b"), cx), ["bravo"]);
    cx.simulate_keystrokes("x");
    assert!(
        listed(&workspace, &dir.path("b"), cx).is_empty(),
        "typed on"
    );
    cx.simulate_keystrokes("escape");
    assert_eq!(listed(&workspace, &dir.path("b"), cx).len(), 2);

    let dialog = open_on(&workspace, &dir.path("a"), "renamed", cx);
    window.hide(cx);
    let cx = &mut window.show(cx);
    let before = name_in(&dialog, cx);
    cx.simulate_input("x");
    assert_ne!(name_in(&dialog, cx), before, "typed into the dialog");
    cx.simulate_keystrokes("escape");
    assert!(!cx.update(|_, cx| workspace.read(cx).modals.is_open()));
}

/// So does a terminal's search, which goes on being typed.
#[gpui::test]
fn a_terminals_search_stays_open(cx: &mut TestAppContext) {
    termfiles_ui::panels::terminal::READ_BY_HAND.set(true);
    let (workspace, _, cx) = workspace_from(cx, FED);
    let terminal = terminals(&workspace, cx).remove(0);
    let mut window = Hideable::new(cx);
    let fed = termfiles_terminal_protocol::Command::Feed(b"one\r\non\r\n".to_vec());
    cx.update(|window, cx| {
        window.activate_window();
        let pane = terminal.read(cx).pane.clone();
        pane.update(cx, |pane, cx| pane.send(fed, cx));
        terminal.read(cx).focus.clone().focus(window, cx);
    });
    cx.simulate_keystrokes("ctrl-shift-r");
    cx.simulate_input("on");
    window.hide(cx);
    let cx = &mut window.show(cx);
    let count = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| terminal.read(cx).pane.read(cx).matches().unwrap().count)
    };
    assert_eq!(count(cx), 2);
    cx.simulate_input("e");
    assert_eq!(count(cx), 1);
    termfiles_ui::panels::terminal::READ_BY_HAND.set(false);
}

/// What is said while the window is hidden can be read once it is shown.
#[gpui::test]
fn a_notice_waits_to_be_seen(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, FED);
    let mut window = Hideable::new(cx);
    window.hide(cx);
    cx.cx.update(|cx| {
        workspace.update(cx, |workspace, cx| {
            let _ = workspace.show_notice(Ok("copied".into()), cx);
        })
    });
    let long = std::time::Duration::from_secs(60);
    cx.executor().advance_clock(long);
    cx.run_until_parked();
    let cx = &mut window.show(cx);
    assert_eq!(notice(&workspace, cx).as_deref(), Some("copied"));
    cx.executor().advance_clock(long);
    cx.run_until_parked();
    assert_eq!(notice(&workspace, cx), None);
}

/// Hidden from the start, nothing is opened or run until it is shown; from
/// then on it is a window like any.
#[gpui::test]
fn one_hidden_from_the_start_opens_when_first_shown(cx: &mut TestAppContext) {
    init_kit(cx);
    let layout = termfiles_protocol::layout::Layout::parse(
        &with_programs(FED),
        termfiles_ui::is_icon,
        home(),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let mut window = Hideable(cx.update(|cx| {
        HideableWindow::new(
            |_| WindowOptions::default(),
            move |options, cx| {
                cx.open_window(options, |window, cx| {
                    cx.new(|cx| Workspace::new(&layout.root, &[], window, cx))
                })
            },
            cx,
        )
    }));
    assert_eq!(window.say("hide", cx), Ok("".into()));
    assert!(window.say("action workspace::NewTerminal", cx).is_err());
    assert!(window.say("save-layout", cx).is_err());
    assert!(cx.windows().is_empty(), "nothing opened yet");

    let mut cx = window.show(cx);
    let workspace = cx.update(|window, _| window.root::<Workspace>().flatten().unwrap());
    let shells = terminals(&workspace, &mut cx);
    assert_eq!(shells.len(), 1);
    window.hide(&mut cx);
    let mut cx = window.show(&cx);
    assert_eq!(terminals(&workspace, &mut cx), shells, "the same shell");
}

/// Without a window, what needs one says so; what does not still works.
#[gpui::test]
fn messages_while_hidden(cx: &mut TestAppContext) {
    let (_workspace, _, cx) = workspace_from(cx, FED);
    let mut window = Hideable::new(cx);
    window.hide(cx);
    assert_eq!(window.say("hide", cx), Ok("".into()), "hidden already");
    let refused = window.say("action workspace::NewTerminal", cx).unwrap_err();
    assert!(refused.contains("hidden"), "{refused}");
    let refused = window.say("shwo", cx).unwrap_err();
    assert!(refused.contains("unknown message"), "{refused}");
    let cx = &mut window.show(cx);
    assert_eq!(window.say("show", cx), Ok("".into()), "shown already");
    assert_eq!(cx.windows().len(), 1);
}

/// A window that a program waits on for files stays.
#[gpui::test]
fn a_window_choosing_files_is_not_hidden(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, FED);
    let mut window = Hideable::new(cx);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.start_picking(Default::default(), window, cx)
        })
    });
    cx.run_until_parked();
    let refused = window.say("toggle", cx).unwrap_err();
    assert!(refused.contains("choosing files"), "{refused}");
    assert_eq!(cx.windows().len(), 1);
}
