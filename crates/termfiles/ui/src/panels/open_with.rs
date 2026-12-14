//! Opening a file: with the application the desktop has for it, or with one
//! chosen in the palette (Open With…), from those the desktop has (see
//! `termfiles_core::apps`).
//!
//! An application that runs in a terminal runs in a terminal pane of
//! termfiles' own, whichever way it is come to: handed to `xdg-open`, it
//! would start with no terminal, and with nothing to read keys from, spin on
//! an empty input for as long as it was left.
//!
//! In Open With…, the applications for the file's type come first, the
//! desktop's default marked and leading, then every other application that opens a file. The
//! applications are drawn with their icons (see `termfiles_core::icons`). The
//! list is found off the UI thread (it reads every `.desktop` entry, looks up
//! their icons, and asks `xdg-mime`), so the palette opens once it is ready.

use std::path::{Path, PathBuf};

use gpui::{Context, EntityId, Window};

use termfiles_protocol::OPENER;
use termfiles_protocol::apps::{Choices, DesktopApp};
use termfiles_protocol::work::{Answer, Command, Target};

use crate::palette::{Palette, RowIcon};
use crate::work::Core;

use super::panel::Panel;
use super::prompts::Pick;
use super::terminal::TerminalPanel;
use super::workspace::Workspace;

/// The applications the palette is offering for a file, in its order.
pub struct AppPick {
    path: PathBuf,
    /// The file pane asked from, beside which a terminal application's
    /// pane opens.
    from: EntityId,
    apps: Vec<DesktopApp>,
}

impl Workspace {
    /// Find the applications for the file at `path`, shown in pane `from`,
    /// and offer them.
    pub fn ask_open_with(
        &mut self,
        path: PathBuf,
        from: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = cx.background_executor().spawn({
            let (core, path) = (Core::get(cx), path.clone());
            async move { core.ask(|answer| Command::AppsFor(path, answer)) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let choices = found.await;
            let _ = this.update_in(cx, |workspace, window, cx| {
                workspace.offer_apps(path, from, choices, window, cx);
            });
        })
        .detach();
    }

    /// Offer `choices` for the file at `path`, shown in pane `from`, in the
    /// palette. An application that runs in a terminal is marked as one.
    pub fn offer_apps(
        &mut self,
        path: PathBuf,
        from: EntityId,
        choices: Choices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = |app: &DesktopApp| {
            if app.terminal {
                format!("{} (terminal)", app.name)
            } else {
                app.name.clone()
            }
        };
        let mut rows = Vec::new();
        for (at, app) in choices.for_type.iter().enumerate() {
            let title = if at == 0 && choices.has_default {
                format!("{} (default)", name(app))
            } else {
                name(app)
            };
            rows.push((title, app.icon.clone().map(RowIcon::Image)));
        }
        rows.extend(choices.others.iter().map(|app| {
            let icon = app.icon.clone().map(RowIcon::Image);
            (format!("Other: {}", name(app)), icon)
        }));
        if rows.is_empty() {
            let _ = self.show_notice(Err("no application to open it with".into()), cx);
            return;
        }
        let apps = choices.for_type.into_iter().chain(choices.others).collect();
        self.open_palette(
            Palette::pick_with_icons("Open with which application?", rows, window, cx),
            Some(Pick::App(AppPick { path, from, apps })),
            cx,
        );
    }

    /// Open the file with the application of the row chosen (see
    /// [`Self::open_in_app`]).
    pub fn open_with_picked(
        &mut self,
        pick: AppPick,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(app) = pick.apps.get(row) {
            self.open_in_app(app, &pick.path, pick.from, window, cx);
        }
    }

    /// Open the file at `path`, shown in pane `from`, with `app`: on its
    /// own, or for one that runs in a terminal, in a terminal pane opened
    /// right of the file pane, in the file's directory, which takes
    /// focus and closes when the application ends. Why it could not
    /// shows as a notice.
    fn open_in_app(
        &mut self,
        app: &DesktopApp,
        path: &Path,
        from: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let argv = app
            .command_for(path)
            .map_err(|err| format!("cannot open {name}: {err}"));
        let started = match argv {
            Ok(argv) if app.terminal => {
                let dir = if path.is_dir() {
                    path
                } else {
                    path.parent().unwrap_or(path)
                };
                Self::spawn_program(&argv, dir, window, cx).map(|panel| {
                    let handle = Panel::Terminal(panel.clone()).handle();
                    self.open_beside(handle, from, window, cx);
                    let focus = panel.read(cx).focus.clone();
                    focus.focus(window, cx);
                })
            }
            Ok(argv) => Core::get(cx).ask(|answer| Command::Launch { argv, name, answer }),
            Err(err) => Err(err),
        };
        if let Err(err) = started {
            let _ = self.show_notice(Err(err), cx);
        }
    }

    /// Open the file at `path`, shown in pane `from`, as Enter or a double
    /// click does: with the opener (`[files] opener`), or, where that is the
    /// desktop's own and the desktop's default for the file runs in a
    /// terminal, with that application in a terminal pane (see the module).
    /// Asking for the default runs `xdg-mime`, so it is asked off the UI
    /// thread, and the file opens once it has answered.
    pub fn open_file(
        &mut self,
        path: PathBuf,
        from: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Choosing files, a file is chosen, not opened.
        if self.picker.is_some() {
            return self.picked_file(path, from, window, cx);
        }
        self.open_by_default(path, from, window, cx);
    }

    /// Open the link to `address` in the terminal `from`: a directory on
    /// this machine by moving that terminal there, a file as a file pane
    /// opens it, anything else by handing the address to the opener. Why it
    /// could not shows as a notice.
    pub fn open_hyperlink(
        &mut self,
        address: String,
        from: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match Core::get(cx).ask(|answer| Command::HyperlinkTarget(address, answer)) {
            Ok(Target::File(path)) => self.open_linked_file(path, from, window, cx),
            Ok(target) => {
                let opener = crate::settings::get(cx).files.opener.clone();
                self.hand_to_opener(&opener, target, cx);
            }
            Err(err) => {
                let _ = self.show_notice(Err(err), cx);
            }
        }
    }

    /// Open `path`, which a link in the terminal `from` names. It is looked
    /// at off the UI thread: whatever printed the link chose it, and it may
    /// be on a disk that is slow to answer.
    fn open_linked_file(
        &mut self,
        path: PathBuf,
        from: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = cx.background_executor().spawn({
            let (core, path) = (Core::get(cx), path.clone());
            async move { core.ask(|answer| Command::EntryOf(path, answer)) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let is_dir = found.await.kind.is_dir();
            let _ = this.update_in(cx, |workspace, window, cx| {
                if !is_dir {
                    return workspace.open_by_default(path, from, window, cx);
                }
                // Closed meanwhile, it goes nowhere.
                let Some(terminal) = workspace
                    .panel_view(from, cx)
                    .and_then(|view| view.downcast::<TerminalPanel>().ok())
                else {
                    return;
                };
                let going = terminal.update(cx, |terminal, cx| terminal.go_to(&path, cx));
                if let Some(said) = going.transpose() {
                    let _ = workspace.show_notice(said, cx);
                }
            });
        })
        .detach();
    }

    fn open_by_default(
        &mut self,
        path: PathBuf,
        from: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opener = crate::settings::get(cx).files.opener.clone();
        if opener != OPENER {
            // Another opener chooses the application, a terminal one too.
            return self.hand_to_opener(&opener, Target::File(path), cx);
        }
        let found = cx.background_executor().spawn({
            let (core, path) = (Core::get(cx), path.clone());
            async move { core.ask(|answer| Command::DefaultApp(path, answer)) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let default = found.await;
            let _ = this.update_in(cx, |workspace, window, cx| {
                match in_terminal_pane(default) {
                    Some(app) => workspace.open_in_app(&app, &path, from, window, cx),
                    None => workspace.hand_to_opener(OPENER, Target::File(path), cx),
                }
            });
        })
        .detach();
    }

    /// Hand `target` to the opener `command`. Why it could not
    /// open it shows as a notice: at once if it would not start, or when it
    /// ends saying so.
    fn hand_to_opener(&mut self, command: &str, target: Target, cx: &mut Context<Self>) {
        let (done, heard) = Answer::new();
        let started = Core::get(cx).ask(|answer| Command::Open {
            command: command.to_string(),
            target,
            done,
            answer,
        });
        match started {
            Err(err) => {
                let _ = self.show_notice(Err(err), cx);
            }
            Ok(()) => cx
                .spawn(async move |this, cx| {
                    if let Ok(Err(err)) = heard.recv_async().await {
                        let _ = this.update(cx, |workspace, cx| {
                            let _ = workspace.show_notice(Err(err), cx);
                        });
                    }
                })
                .detach(),
        }
    }
}

/// The application to open a file with in a terminal pane, given the
/// desktop's default for it: the default, if it runs in a terminal; `None`
/// for the opener to open the file.
fn in_terminal_pane(default: Option<DesktopApp>) -> Option<DesktopApp> {
    default.filter(|app| app.terminal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_default_that_runs_in_a_terminal_opens_in_a_pane() {
        let editor = DesktopApp::new("helix.desktop", "Helix", "hx %F", &["text/plain"]);
        let in_terminal = editor.clone().in_terminal();
        assert_eq!(
            in_terminal_pane(Some(in_terminal.clone())),
            Some(in_terminal)
        );
        assert_eq!(in_terminal_pane(Some(editor)), None, "it has a window");
        assert_eq!(in_terminal_pane(None), None, "the opener's to find");
    }
}
