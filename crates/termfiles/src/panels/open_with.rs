//! Open With…: choosing the application a file opens with, from those the
//! desktop has (see [`crate::apps`]), in the palette.
//!
//! The applications for the file's type come first, the desktop's default
//! marked and leading, then every other application that opens a file. The
//! applications are drawn with their icons (see [`crate::icons`]). The
//! list is found off the UI thread (it reads every `.desktop` entry, looks up
//! their icons, and asks `xdg-mime`), so the palette opens once it is ready.

use std::path::PathBuf;

use gpui::{Context, EntityId, Window};

use crate::apps::{Choices, DesktopApp, Sources, choices_for};
use crate::opener::launch;
use crate::palette::Palette;

use super::panel::Panel;
use super::prompts::Pick;
use super::workspace::Workspace;

/// The applications the palette is offering for a file, in its order.
pub(super) struct AppPick {
    path: PathBuf,
    /// The file pane asked from, beside which a terminal application's
    /// pane opens.
    from: EntityId,
    apps: Vec<DesktopApp>,
}

impl Workspace {
    /// Find the applications for the file at `path`, shown in pane `from`,
    /// and offer them.
    pub(super) fn ask_open_with(
        &mut self,
        path: PathBuf,
        from: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = cx.background_executor().spawn({
            let path = path.clone();
            async move { choices_for(&path, &Sources::from_env()) }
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
    /// palette. An application that runs in a terminal says so.
    pub(super) fn offer_apps(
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
            rows.push((title, app.icon.clone()));
        }
        rows.extend(
            choices
                .others
                .iter()
                .map(|app| (format!("Other: {}", name(app)), app.icon.clone())),
        );
        if rows.is_empty() {
            let _ = self.show_notice(Err("no application to open it with".into()), cx);
            return;
        }
        let apps = choices.for_type.into_iter().chain(choices.others).collect();
        self.palette = Some(Palette::pick_with_icons(
            "Open with which application?",
            rows,
            window,
            cx,
        ));
        self.pick = Some(Pick::App(AppPick { path, from, apps }));
        cx.notify();
    }

    /// Open the file with the application of the row chosen: on its own,
    /// or for one that runs in a terminal, in a terminal pane opened right of
    /// the file pane, in the file's directory, which takes the keyboard and
    /// closes when the application ends.
    pub(super) fn open_with_picked(
        &mut self,
        pick: AppPick,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(app) = pick.apps.get(row) else {
            return;
        };
        let name = pick.path.file_name().map_or_else(
            || pick.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let argv = app
            .command_for(&pick.path)
            .map_err(|err| format!("cannot open {name}: {err}"));
        let started = match argv {
            Ok(argv) if app.terminal => {
                let dir = if pick.path.is_dir() {
                    pick.path.clone()
                } else {
                    pick.path
                        .parent()
                        .map_or_else(|| pick.path.clone(), PathBuf::from)
                };
                Self::spawn_program(&argv, &dir, window, cx).map(|panel| {
                    let handle = Panel::Terminal(panel.clone()).handle();
                    self.open_beside(handle, pick.from, window, cx);
                    let focus = panel.read(cx).focus.clone();
                    focus.focus(window, cx);
                })
            }
            Ok(argv) => launch(&argv, &name),
            Err(err) => Err(err),
        };
        if let Err(err) = started {
            let _ = self.show_notice(Err(err), cx);
        }
    }
}
