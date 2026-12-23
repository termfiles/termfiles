//! Building the panels: a terminal running the user's shell or a program,
//! a file pane, a file log, and the wiring every one gets (closing with its child,
//! following focus, passing on its moves).

use std::path::{Path, PathBuf};

use gpui::{AppContext, Context, Entity, Window};

use termfiles_protocol::shells::Start;
use termfiles_protocol::work::Command;

use crate::work::Core;

use super::file_log::pane::FileLogPanel;
use super::files::FilesPanel;
use super::panel::{PaneKind, Panel};
use super::picker::chosen::ChosenPanel;
use super::places::PlacesPanel;
use super::preview::PreviewPanel;
use super::terminal::{TerminalArrived, TerminalExited, TerminalPanel, default_shell};
use crate::pane_makers::PaneMakers;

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
    pub fn spawn_terminal(
        cwd: &Path,
        shell: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalPanel> {
        let layout_shell = shell.map(str::to_owned);
        let shell = layout_shell.clone().unwrap_or_else(|| default_shell(cx));
        // A shell termfiles has a script for is started so that it runs it;
        // see `termfiles_core::shells`.
        let start = Core::get(cx).ask(|answer| Command::ShellStart(shell.clone(), answer));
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
    pub fn spawn_program(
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
        cx.subscribe(panel, |workspace, terminal, _: &TerminalExited, cx| {
            workspace.quit_if_ended_hidden(cx);
            workspace.in_window(cx, move |workspace, window, cx| {
                workspace.terminal_ended(&terminal, window, cx);
            });
        })
        .detach();
        cx.subscribe(panel, Self::on_terminal_moved).detach();
        // Got where it was asked: out of an archive, maybe, that can go now.
        cx.subscribe(panel, |workspace, _, _: &TerminalArrived, cx| {
            workspace.release_archives(cx);
        })
        .detach();
        Self::watch_close(panel, cx);
        let workspace = cx.weak_entity();
        panel.update(cx, |panel, _| panel.workspace = workspace);
        Self::watch_focus(&Panel::Terminal(panel.clone()), window, cx);
    }

    /// The program in `terminal` has ended: close it, or start it again in an
    /// immutable group, which keeps its tabs.
    fn terminal_ended(
        &mut self,
        terminal: &Entity<TerminalPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = gpui_kit::component::dock::PanelId::from(terminal.entity_id());
        if self.in_immutable(id, cx) {
            match terminal.update(cx, |terminal, cx| terminal.restart(window, cx)) {
                Ok(_) => return,
                Err(err) => log::error!("cannot start the shell again: {err:#}"),
            }
        }
        self.remove_panel(terminal.entity_id(), window, cx);
    }

    /// Build a pane of `kind` in `dir`: a terminal runs the user's shell.
    pub fn spawn(
        kind: PaneKind,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Panel {
        match kind {
            PaneKind::Terminal => Panel::Terminal(Self::spawn_terminal(&dir, None, window, cx)),
            PaneKind::Files => Panel::Files(Self::spawn_files(dir, window, cx)),
            PaneKind::FileLog => Panel::FileLog(Self::spawn_file_log(window, cx)),
            PaneKind::Chosen => Panel::Chosen(Self::spawn_chosen(window, cx)),
            PaneKind::Preview => Panel::Preview(Self::spawn_preview(window, cx)),
            PaneKind::Places => Panel::Places(Self::spawn_places(window, cx)),
        }
    }

    /// Build a pane showing the file log. It is in no directory, so it
    /// follows none and feeds nothing; gaining focus is still noted,
    /// for a save to say where focus was.
    pub fn spawn_file_log(window: &mut Window, cx: &mut Context<Self>) -> Entity<FileLogPanel> {
        let log = cx.new(FileLogPanel::new);
        Self::watch_close(&log, cx);
        let workspace = cx.weak_entity();
        log.update(cx, |log, _| log.workspace = workspace);
        Self::watch_focus(&Panel::FileLog(log.clone()), window, cx);
        log
    }

    /// Build a pane listing what a pick of many has added. Like a file
    /// log it is in no directory; it is redrawn as the workspace changes.
    pub fn spawn_chosen(window: &mut Window, cx: &mut Context<Self>) -> Entity<ChosenPanel> {
        let workspace = cx.entity();
        let chosen = cx.new(|cx| ChosenPanel::new(workspace, cx));
        Self::watch_close(&chosen, cx);
        Self::watch_focus(&Panel::Chosen(chosen.clone()), window, cx);
        chosen
    }

    /// Build a preview pane. Like a file log it is in no directory, and it
    /// shows nothing until a path reaches it (see [`super::preview`]).
    pub fn spawn_preview(window: &mut Window, cx: &mut Context<Self>) -> Entity<PreviewPanel> {
        let preview = cx.new(PreviewPanel::new);
        Self::watch_close(&preview, cx);
        let workspace = cx.weak_entity();
        preview.update(cx, |preview, _| preview.workspace = workspace);
        Self::watch_focus(&Panel::Preview(preview.clone()), window, cx);
        preview
    }

    /// Build a places pane. It is in no directory: it feeds the folder
    /// clicked in it (see [`super::places`]).
    pub fn spawn_places(window: &mut Window, cx: &mut Context<Self>) -> Entity<PlacesPanel> {
        let places = cx.new(PlacesPanel::new);
        Self::watch_close(&places, cx);
        let workspace = cx.weak_entity();
        places.update(cx, |places, _| places.workspace = workspace);
        Self::watch_focus(&Panel::Places(places.clone()), window, cx);
        places
    }

    /// Build a file pane showing `dir`, start reading it, and watch it for
    /// changes. Every file pane is subscribed here, so a linked one's moves
    /// reach its group.
    ///
    /// It is not watched when the pane makers say not to, as under test.
    pub fn spawn_files(
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<FilesPanel> {
        let watch = PaneMakers::get(cx).watch_folders;
        let files = cx.new(|cx| FilesPanel::new(dir, cx));
        files.update(cx, |files, cx| {
            files.reload(cx);
            if watch {
                files.start_watching(cx);
            }
        });
        cx.subscribe(&files, Self::on_files_moved).detach();
        cx.subscribe(&files, Self::on_cursor_moved).detach();
        Self::watch_close(&files, cx);
        let workspace = cx.weak_entity();
        files.update(cx, |files, _| files.workspace = workspace);
        Self::watch_focus(&Panel::Files(files.clone()), window, cx);
        files
    }

    /// Close what is attached to `panel` once it has closed, however that
    /// came about: it is heard as the panel's entity going, which every way
    /// of closing ends in.
    fn watch_close<T: 'static>(panel: &Entity<T>, cx: &mut Context<Self>) {
        let id = panel.entity_id();
        cx.observe_release(panel, move |workspace, _, cx| {
            workspace.feeds.closed(id);
            let attached = workspace.attachments.closed(id);
            if attached.is_empty() {
                return;
            }
            workspace.in_window(cx, move |workspace, window, cx| {
                for panel in attached {
                    workspace.remove_panel(panel, window, cx);
                }
            });
        })
        .detach();
    }

    /// Note when `panel` gains focus: for a save to say where focus was, and
    /// to decide which pane a feed reaching the last focused reaches. One in a
    /// directory feeds that on. It is watched in `window` alone, so again in
    /// each the panel is shown in (see [`super::hiding`]).
    pub fn watch_focus(panel: &Panel, window: &mut Window, cx: &mut Context<Self>) {
        let (id, focus, member) = (panel.id(), panel.focus(cx), panel.member());
        cx.on_focus_in(&focus, window, move |workspace, _window, cx| {
            workspace.note_focused(id, cx);
            let Some(member) = &member else {
                return;
            };
            if let Some(dir) = member.heading(cx) {
                workspace.feed_dir(id, &dir, cx);
            }
            workspace.feed_cursor_of(id, cx);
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
