//! Going to a drive, which mounts it first where it is not mounted, and
//! ejecting one (`places::Eject`). The core has udisks do both, off the UI
//! thread, while a notice says what is being waited for: a password may be
//! asked, and what was written to a slow drive may take minutes to be on it.

use std::path::Path;

use gpui::{App, AsyncApp, Context, WeakEntity, Window};
use termfiles_protocol::drives::{EjectError, Ejected};
use termfiles_protocol::work::Command;

use crate::places::Drive;

use super::super::hiding::update_shown;
use super::super::panel::Panel;
use super::super::workspace::Workspace;
use super::PlacesPanel;
use super::row::{Row, name_of};

impl PlacesPanel {
    /// Go to `row`: feed its folder, once it is mounted.
    pub fn open(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        match (row.path(), row.drive(cx)) {
            (Some(path), _) => self.choose(path.clone(), window, cx),
            (None, Some(drive)) => self.mount(&drive, cx),
            (None, None) => {}
        }
    }

    /// Mount `drive`, and go to it.
    fn mount(&mut self, drive: &Drive, cx: &mut Context<Self>) {
        let Some(id) = self.begin(drive) else {
            return;
        };
        let name = name_of(drive);
        let core = crate::work::Core::get(cx);
        let asked = id.clone();
        let mounting = cx
            .background_executor()
            .spawn(async move { core.ask(|answer| Command::MountDrive(asked, answer)) });
        let workspace = self.workspace.clone();
        cx.spawn(async move |panel, cx| {
            let waiting = format!("Mounting {name}…");
            wait(&workspace, &waiting, cx);
            let mounted = mounting.await;
            done_waiting(&workspace, &waiting, cx);
            let _ = update_shown(&panel, cx, |panel, window, cx| {
                panel.working.remove(&id);
                match mounted {
                    Ok(at) => panel.choose(at, window, cx),
                    Err(why) => panel.say(format!("{name} is not mounted: {why}"), window, cx),
                }
            })
            .await;
        })
        .detach();
    }

    /// Eject the drive that `row` is, or is on, and say when it can be
    /// unplugged, or what keeps it from being.
    pub fn eject(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let drive = row.drive(cx).filter(|drive| drive.id.is_some());
        let Some(drive) = drive else {
            let why = format!("{} is not a drive that can be ejected", row.name());
            return self.say(why, window, cx);
        };
        let Some(id) = self.begin(&drive) else {
            return;
        };
        let name = name_of(&drive);
        let core = crate::work::Core::get(cx);
        let asked = id.clone();
        let ejecting = cx
            .background_executor()
            .spawn(async move { core.ask(|answer| Command::EjectDrive(asked, answer)) });
        let workspace = self.workspace.clone();
        cx.spawn(async move |panel, cx| {
            let waiting = format!("Ejecting {name}: do not unplug it yet…");
            wait(&workspace, &waiting, cx);
            let ejected = ejecting.await;
            done_waiting(&workspace, &waiting, cx);
            let _ = panel.update(cx, |panel, _| panel.working.remove(&id));
            let _ = workspace.update(cx, |workspace, cx| {
                let outcome = match ejected {
                    Ok(Ejected::Safe) => Ok(format!("{name} can be unplugged")),
                    Ok(Ejected::PartStillMounted(at)) => Ok(format!(
                        "{name} is unmounted. Do not unplug it yet: {} is on the same drive",
                        listed(at.iter().map(|at| at.display().to_string()))
                    )),
                    Err(EjectError::Failed(why)) => Err(format!("{name} is not ejected: {why}")),
                    Err(EjectError::InUse(programs)) => {
                        let panes = { drive.at.as_deref() }
                            .map(|at| workspace.terminals_in(at, cx))
                            .unwrap_or_default();
                        Err(format!("{name} is in use by {}", users(panes, programs)))
                    }
                };
                let _ = workspace.show_notice(outcome, cx);
            });
        })
        .detach();
    }

    /// Note that something is done to `drive`, and give what udisks calls
    /// it; `None` where something is already, or udisks does not know it.
    fn begin(&mut self, drive: &Drive) -> Option<String> {
        let id = drive.id.clone()?;
        self.working.insert(id.clone()).then_some(id)
    }
}

impl Workspace {
    /// The terminals in a folder at or under `at`, as a list of panes names
    /// them. Their shells keep a drive from being unmounted; a file pane does
    /// not.
    fn terminals_in(&self, at: &Path, cx: &App) -> Vec<String> {
        self.all_panels(cx)
            .iter()
            .filter(|panel| matches!(panel, Panel::Terminal(_)))
            .filter(|panel| panel.dir(cx).is_some_and(|dir| dir.starts_with(at)))
            .map(|panel| panel.description(cx))
            .collect()
    }
}

/// What keeps a drive in use: the terminals here, or else the user's
/// programs.
fn users(terminals: Vec<String>, programs: Vec<String>) -> String {
    let users = if terminals.is_empty() {
        programs
    } else {
        terminals
    };
    if users.is_empty() {
        return "another program".into();
    }
    listed(users.into_iter())
}

fn listed(names: impl Iterator<Item = String>) -> String {
    names.collect::<Vec<_>>().join(", ")
}

fn wait(workspace: &WeakEntity<Workspace>, what: &str, cx: &mut AsyncApp) {
    let _ = workspace.update(cx, |workspace, cx| {
        workspace.show_waiting(what.to_string(), cx);
    });
}

fn done_waiting(workspace: &WeakEntity<Workspace>, what: &str, cx: &mut AsyncApp) {
    let _ = workspace.update(cx, |workspace, cx| workspace.end_waiting(what, cx));
}

#[cfg(test)]
mod tests {
    use super::users;

    #[test]
    fn the_terminals_here_are_named_before_programs() {
        let names = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
        assert_eq!(
            users(names(&["Terminal in /a"]), names(&["fish"])),
            "Terminal in /a"
        );
        assert_eq!(users(names(&[]), names(&["mpv", "nvim"])), "mpv, nvim");
        assert_eq!(users(names(&[]), names(&[])), "another program");
    }
}
