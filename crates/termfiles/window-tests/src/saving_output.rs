//! Saving what a command printed as a file: where is typed in the palette,
//! from the shell's directory, and what is there is never written over. While
//! the command runs, what it prints goes on being saved.

use std::fs;

use super::file_drops::{Scratch, notice};
use super::*;
use termfiles_ui::actions::terminal::{SaveLastOutput, SaveOutput, StopSavingOutput};
use termfiles_ui::settings::{NameTakenSettings, Settings, WhenTaken};

/// Two commands with an output each, the second still running.
const COMMANDS: &str = "\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07a\r\nb\r\n\x1b]133;D;0\x07\
     \x1b]133;A\x07$ \x1b]133;B\x07make\r\n\x1b]133;C\x07one\r\ntwo\r\n";

/// A window of a terminal in `dir`'s `a`, focused, showing `text`.
fn open<'a>(
    cx: &'a mut TestAppContext,
    dir: &Scratch,
    text: &str,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    termfiles_files_core::use_trash_on_this_thread(Some(dir.path("trash")));
    termfiles_ui::panels::terminal::READ_BY_HAND.set(true);
    let layout = format!(
        "version = 1\n[root]\ntabs = [{{ terminal = {{ shell = \"@cat@\", dir = \"{}\" }} }}]\n",
        dir.path("a").display()
    );
    let (workspace, _, cx) = workspace_from(cx, &layout);
    print(&workspace, text, cx);
    let panel = terminal(&workspace, cx);
    cx.update(|window, cx| panel.read(cx).focus.clone().focus(window, cx));
    cx.run_until_parked();
    (workspace, cx)
}

fn terminal(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<TerminalPanel> {
    cx.update(|_, cx| {
        let dock = workspace.read(cx).dock.read(cx);
        let panel = active_panel_of(dock, tab_groups(dock)[0]).expect("a tab");
        let view = dock.panel(panel).expect("its panel").view();
        view.downcast::<TerminalPanel>().expect("a terminal")
    })
}

/// Show `text` as though the command had printed it, and wait for as long as
/// it may take to be saved.
fn print(workspace: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) {
    let panel = terminal(workspace, cx);
    let fed = termfiles_terminal_protocol::Command::Feed(text.as_bytes().to_vec());
    cx.update(|_, cx| {
        let pane = panel.read(cx).pane.clone();
        pane.update(cx, |pane, cx| pane.send(fed, cx));
    });
    wait(cx);
}

fn wait(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(600));
    cx.run_until_parked();
}

/// Type `path` in place of the name offered, and confirm it.
fn save_to(path: &str, cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input(path);
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

#[gpui::test]
fn the_output_asked_on_is_saved_and_undone(cx: &mut TestAppContext) {
    let dir = Scratch::new("save-output");
    let (workspace, cx) = open(cx, &dir, COMMANDS);

    // The name offered, in the shell's directory.
    cx.dispatch_action(SaveOutput(2));
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let saved = dir.path("a/output.txt");
    assert_eq!(fs::read_to_string(&saved).unwrap(), "a\nb\n");
    let said = notice(&workspace, cx).expect("a notice");
    assert!(said.ends_with("a/output.txt"), "{said}");

    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.undo_last(cx)));
    cx.run_until_parked();
    assert!(!saved.exists(), "to the trash");
    assert!(dir.path("trash/files/output.txt").exists());
}

/// Of a command still running, what it prints goes on being saved until it
/// ends, and what it prints as the path is typed is not lost.
#[gpui::test]
fn an_output_is_saved_as_it_is_printed(cx: &mut TestAppContext) {
    let dir = Scratch::new("save-running");
    let (workspace, cx) = open(cx, &dir, COMMANDS);
    let read = || fs::read_to_string(dir.path("b/log")).unwrap();

    cx.dispatch_action(SaveLastOutput);
    print(&workspace, "as typed\r\n10%", cx);
    save_to("../b/log", cx);
    assert_eq!(read(), "one\ntwo\nas typed\n10%\n");
    let said = notice(&workspace, cx).expect("a notice");
    assert!(said.ends_with("until the command ends"), "{said}");

    print(&workspace, "\r100%\r\n", cx);
    assert_eq!(read(), "one\ntwo\nas typed\n100%\n");
    let lines: String = (0..200).map(|n| format!("line {n}\r\n")).collect();
    print(&workspace, &lines, cx);
    let so_far = "one\ntwo\nas typed\n100%\n".to_string() + &lines.replace("\r\n", "\n");
    assert_eq!(read(), so_far);

    print(
        &workspace,
        "last\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07other\r\n",
        cx,
    );
    assert_eq!(read(), so_far + "last\n");
    let said = notice(&workspace, cx).expect("a notice");
    assert!(said.starts_with("Saved the output to"), "{said}");
    let panel = terminal(&workspace, cx);
    assert!(!cx.update(|_, cx| panel.read(cx).is_saving()));
}

/// Stopped, or its pane closed, it has what was printed until then.
#[gpui::test]
fn saving_stops_when_asked_and_with_the_pane(cx: &mut TestAppContext) {
    let dir = Scratch::new("save-stop");
    let (workspace, cx) = open(cx, &dir, COMMANDS);
    let read = |name: &str| fs::read_to_string(dir.path(name)).unwrap();
    let panel = terminal(&workspace, cx);
    let feed = |text: &str, cx: &mut VisualTestContext| {
        let fed = termfiles_terminal_protocol::Command::Feed(text.as_bytes().to_vec());
        cx.update(|_, cx| {
            let pane = panel.read(cx).pane.clone();
            pane.update(cx, |pane, cx| pane.send(fed, cx));
        });
    };

    cx.dispatch_action(SaveLastOutput);
    save_to("first", cx);
    feed("three\r\n", cx);
    cx.dispatch_action(StopSavingOutput);
    cx.run_until_parked();
    assert_eq!(read("a/first"), "one\ntwo\nthree\n");
    let said = notice(&workspace, cx).expect("a notice");
    assert!(said.starts_with("Stopped saving"), "{said}");
    print(&workspace, "four\r\n", cx);
    assert_eq!(read("a/first"), "one\ntwo\nthree\n");

    cx.dispatch_action(SaveLastOutput);
    save_to("second", cx);
    feed("five\r\n", cx);
    let id = panel.entity_id();
    drop(panel);
    cx.dispatch_action(termfiles_ui::actions::workspace::ClosePanel(id.into()));
    wait(cx);
    assert_eq!(read("a/second"), "one\ntwo\nthree\nfour\nfive\n");
}

#[gpui::test]
fn what_is_there_is_not_written_over(cx: &mut TestAppContext) {
    let dir = Scratch::new("save-taken");
    cx.update(|cx| {
        let name_taken = NameTakenSettings {
            then: WhenTaken::Rename,
            ..Default::default()
        };
        let settings = Settings {
            name_taken,
            ..Default::default()
        };
        termfiles_ui::settings::install(cx, settings)
    });
    let (workspace, cx) = open(cx, &dir, COMMANDS);

    cx.dispatch_action(SaveLastOutput);
    save_to("note", cx);
    assert_eq!(fs::read_to_string(dir.path("a/note")).unwrap(), "hi");
    let files = || fs::read_dir(dir.path("a")).unwrap().count();
    assert_eq!(files(), 2, "under a name of its own");

    // Nor is a folder, or one made for a path typed wrong.
    for (path, why) in [("../b", "is a folder"), ("none/log", "no folder")] {
        cx.dispatch_action(SaveLastOutput);
        save_to(path, cx);
        let said = notice(&workspace, cx).expect("a notice");
        assert!(said.contains(why), "{said}");
    }
    assert!(dir.path("b/sub").exists());
    assert_eq!(files(), 2);
}

#[gpui::test]
fn with_no_output_it_says_so(cx: &mut TestAppContext) {
    let dir = Scratch::new("save-nothing");
    let (workspace, cx) = open(cx, &dir, "no marks\r\n");
    cx.dispatch_action(SaveLastOutput);
    cx.run_until_parked();
    let said = notice(&workspace, cx).expect("a notice");
    assert_eq!(said, "There is no command's output to save");
}
