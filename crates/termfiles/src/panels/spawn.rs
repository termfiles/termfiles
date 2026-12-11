//! Building the panels: a terminal running the user's shell or a program,
//! a file pane, a file log, and the wiring every one gets (closing with its child,
//! following the keyboard, passing on its moves).

use std::path::{Path, PathBuf};

use gpui::{AppContext, Context, Entity, FocusHandle, Window};

use crate::shells::Start;

use super::chosen_pane::ChosenPanel;
use super::files::FilesPanel;
use super::link::Member;
use super::log_pane::FileLogPanel;
use super::panel::{Panel, PanelKind};
use super::preview::PreviewPanel;
use super::terminal::{TerminalArrived, TerminalExited, TerminalPanel, default_shell};
use super::workspace::Workspace;

/// The shell a terminal runs when the program it was to run will not start.
const FALLBACK_SHELL: &str = "/bin/sh";

/// A terminal on [`FALLBACK_SHELL`] in `cwd`, in place of one that would
/// not start: `cx.new` has to make an entity either way.
fn fallback_terminal(
    cwd: &Path,
    window: &mut Window,
    cx: &mut Context<TerminalPanel>,
) -> TerminalPanel {
    TerminalPanel::new(FALLBACK_SHELL, &Start::default(), Some(cwd), window, cx)
        .expect("a shell must exist")
}

impl Workspace {
    /// Build a terminal panel running the user's shell, and start its read
    /// loop. A shell that will not start must not take the window with it, so
    /// [`FALLBACK_SHELL`] is tried next.
    ///
    /// Every terminal is subscribed here, so a panel whose child process ends is
    /// closed wherever it sits, docked or floating.
    pub(super) fn spawn_terminal(
        cwd: &Path,
        shell: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalPanel> {
        let layout_shell = shell.map(str::to_owned);
        let shell = layout_shell.clone().unwrap_or_else(|| default_shell(cx));
        // A shell termfiles has a script for is started so that it runs it;
        // see `crate::shells`.
        let start = crate::shells::start_for(&shell);
        let panel = cx.new(|cx| {
            let mut panel = TerminalPanel::new(&shell, &start, Some(cwd), window, cx)
                .unwrap_or_else(|err| {
                    log::error!(
                        "failed to start {shell}: {err:#}; falling back to {FALLBACK_SHELL}"
                    );
                    fallback_terminal(cwd, window, cx)
                });
            panel.layout_shell = layout_shell;
            panel
        });
        Self::wire_terminal(&panel, window, cx);
        panel
    }

    /// Build a terminal panel running `argv` (a program and its arguments)
    /// in `cwd`, in place of a shell: it closes when the program ends. For an
    /// application that runs in a terminal (see `super::open_with`).
    pub(super) fn spawn_program(
        argv: &[String],
        cwd: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Entity<TerminalPanel>, String> {
        let (program, args) = argv.split_first().ok_or("no command to run")?;
        // The usual failure, found before a panel is made for it.
        if !runnable(program) {
            return Err(format!("cannot run {program}: there is no such program"));
        }
        let start = Start {
            args: args.to_vec(),
            env: Vec::new(),
        };
        let made = std::cell::RefCell::new(None);
        let panel = cx.new(|cx| {
            match TerminalPanel::new(program, &start, Some(cwd), window, cx) {
                Ok(panel) => panel,
                Err(err) => {
                    *made.borrow_mut() = Some(format!("cannot run {program}: {err:#}"));
                    // An entity has to be made; this one is dropped at once.
                    fallback_terminal(cwd, window, cx)
                }
            }
        });
        if let Some(err) = made.into_inner() {
            return Err(err);
        }
        Self::wire_terminal(&panel, window, cx);
        Ok(panel)
    }

    /// Start a terminal panel's read loop, and subscribe to it: it is
    /// closed when its child ends, wherever it sits, docked or floating.
    fn wire_terminal(panel: &Entity<TerminalPanel>, window: &mut Window, cx: &mut Context<Self>) {
        panel.update(cx, |panel, cx| panel.start_pump(window, cx));
        cx.subscribe_in(
            panel,
            window,
            |workspace, terminal, _: &TerminalExited, window, cx| {
                // An immutable group keeps its tabs: the shell starts again.
                let id = gpui_kit::component::dock::PanelId::from(terminal.entity_id());
                if workspace.in_immutable(id, cx) {
                    let restarted =
                        terminal.update(cx, |terminal, cx| terminal.restart(window, cx));
                    if let Err(err) = restarted {
                        log::error!("cannot start the shell again: {err:#}");
                    } else {
                        return;
                    }
                }
                workspace.remove_panel(terminal.entity_id(), window, cx);
            },
        )
        .detach();
        cx.subscribe_in(panel, window, Self::on_terminal_moved)
            .detach();
        // Got where it was asked: out of an archive, maybe, that can go now.
        cx.subscribe_in(
            panel,
            window,
            |workspace, _terminal, _: &TerminalArrived, window, cx| {
                workspace.release_archives(window, cx);
            },
        )
        .detach();
        Self::watch_close(panel, window, cx);
        let workspace = cx.weak_entity();
        panel.update(cx, |panel, _| panel.workspace = workspace);
        let focus = panel.read(cx).focus.clone();
        Self::watch_focus(Member::from(panel), &focus, window, cx);
    }

    /// Build a pane of `kind` in `dir`: a terminal runs the user's shell.
    pub(super) fn spawn(
        kind: PanelKind,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Panel {
        match kind {
            PanelKind::Terminal => Panel::Terminal(Self::spawn_terminal(&dir, None, window, cx)),
            PanelKind::Files => Panel::Files(Self::spawn_files(dir, window, cx)),
            PanelKind::FileLog => Panel::FileLog(Self::spawn_file_log(window, cx)),
            PanelKind::Chosen => Panel::Chosen(Self::spawn_chosen(window, cx)),
            PanelKind::Preview => Panel::Preview(Self::spawn_preview(window, cx)),
        }
    }

    /// Build a pane showing the file log. It is in no directory, so it
    /// follows none and sends nothing; gaining the keyboard is still noted,
    /// for a save to say where the keyboard was.
    pub(super) fn spawn_file_log(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<FileLogPanel> {
        let log = cx.new(FileLogPanel::new);
        Self::watch_close(&log, window, cx);
        let workspace = cx.weak_entity();
        log.update(cx, |log, _| log.workspace = workspace);
        let id = log.entity_id();
        let focus = log.read(cx).focus.clone();
        cx.on_focus_in(&focus, window, move |workspace, _window, _cx| {
            workspace.sends.focused(id);
        })
        .detach();
        log
    }

    /// Build a pane listing what a pick of many has added. Like a file
    /// log it is in no directory; it is redrawn as the workspace changes.
    pub(super) fn spawn_chosen(window: &mut Window, cx: &mut Context<Self>) -> Entity<ChosenPanel> {
        let chosen = cx.new(ChosenPanel::new);
        Self::watch_close(&chosen, window, cx);
        let workspace = cx.entity();
        chosen.update(cx, |chosen, cx| {
            chosen.workspace = workspace.downgrade();
            chosen._workspace = Some(cx.observe(&workspace, |_, _, cx| cx.notify()));
        });
        let id = chosen.entity_id();
        let focus = chosen.read(cx).focus.clone();
        cx.on_focus_in(&focus, window, move |workspace, _window, _cx| {
            workspace.sends.focused(id);
        })
        .detach();
        chosen
    }

    /// Build a preview pane. Like a file log it is in no directory, and it
    /// shows nothing until a path reaches it (see [`super::preview`]).
    pub(super) fn spawn_preview(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<PreviewPanel> {
        let preview = cx.new(PreviewPanel::new);
        Self::watch_close(&preview, window, cx);
        let workspace = cx.weak_entity();
        preview.update(cx, |preview, _| preview.workspace = workspace);
        let id = preview.entity_id();
        let focus = preview.read(cx).focus.clone();
        cx.on_focus_in(&focus, window, move |workspace, _window, _cx| {
            workspace.sends.focused(id);
        })
        .detach();
        preview
    }

    /// Build a file pane showing `dir`, start reading it, and watch it for
    /// changes. Every file pane is subscribed here, so a linked one's moves
    /// reach its group.
    ///
    /// Under test the directory is not watched: the watcher's thread would
    /// wake the test scheduler from outside, which it refuses. A test that
    /// wants the watch starts it itself, with parking allowed.
    pub(super) fn spawn_files(
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<FilesPanel> {
        let files = cx.new(|cx| FilesPanel::new(dir, cx));
        files.update(cx, |files, cx| {
            files.reload(cx);
            if !cfg!(test) {
                files.start_watching(cx);
            }
        });
        cx.subscribe_in(&files, window, Self::on_files_moved)
            .detach();
        cx.subscribe_in(&files, window, Self::on_cursor_moved)
            .detach();
        Self::watch_close(&files, window, cx);
        let workspace = cx.weak_entity();
        files.update(cx, |files, _| files.workspace = workspace);
        let focus = files.read(cx).focus.clone();
        Self::watch_focus(Member::from(&files), &focus, window, cx);
        files
    }

    /// Close what is attached to `panel` once it has closed, however that
    /// came about: it is heard as the panel's entity going, which every way
    /// of closing ends in.
    fn watch_close<T: 'static>(panel: &Entity<T>, window: &Window, cx: &mut Context<Self>) {
        let id = panel.entity_id();
        cx.observe_release_in(panel, window, move |workspace, _, window, cx| {
            workspace.sends.closed(id);
            for panel in workspace.attachments.closed(id) {
                workspace.remove_panel(panel, window, cx);
            }
        })
        .detach();
    }

    /// Note when `member` gains the keyboard, which decides where the panes
    /// sending to the last focused send, and send its directory on.
    fn watch_focus(
        member: Member,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.on_focus_in(focus, window, move |workspace, _window, cx| {
            let id = member.id();
            workspace.sends.focused(id);
            if let Some(dir) = member.heading(cx) {
                workspace.send_on(id, &dir, cx);
            }
            workspace.preview_cursor_of(id, cx);
        })
        .detach();
    }
}

/// Whether `program` names something to run: a path to a file, or a name
/// found on `$PATH`.
fn runnable(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}
