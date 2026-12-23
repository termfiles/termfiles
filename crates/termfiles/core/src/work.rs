//! The app's core as the UI asks it: each [`Command`] answered by the work
//! it names. It holds what is mounted, and the file log, behind locks, since a blocking
//! command is handed over from another thread than the UI's.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use termfiles_protocol::archives::{Mount, MountError};
use termfiles_protocol::work::Command;

use termfiles_chosen_core::Added;
use termfiles_file_log_core::FileLog;
use termfiles_files_core as files;
use termfiles_files_protocol::Entry;
use termfiles_protocol::drives::EjectError;
use termfiles_protocol::places::{Edit, Listed};
use termfiles_protocol::undo::Undo;

use crate::archives::{self, Archives};
use crate::drives::{Udisks, space_at};
use crate::outputs::Outputs;
use crate::picking::{self, PickRequest};
use crate::places::PlacesFile;
use crate::{apps, change, compress, extract, ipc, layout, opener, shells, undo};

/// The app's core.
pub struct Core {
    /// What is mounted; `None` with nowhere to mount (no runtime directory).
    archives: Mutex<Option<Archives>>,
    /// What a pick of many has added to be chosen.
    chosen: Mutex<Added>,
    /// What this termfiles has done to files.
    log: Mutex<FileLog<Undo>>,
    /// The files outputs are being saved to.
    outputs: Mutex<Outputs>,
    /// Where the folders of a places pane are kept as they are edited.
    places: Mutex<PlacesFile>,
}

impl Core {
    /// A core mounting archives as `archives` says, if at all.
    pub fn new(archives: Option<Archives>) -> Self {
        Self {
            archives: Mutex::new(archives),
            log: Mutex::default(),
            outputs: Mutex::default(),
            chosen: Mutex::default(),
            places: Mutex::default(),
        }
    }

    /// The same, keeping the folders of a places pane in `places`. Without
    /// it they cannot be edited.
    pub fn with_places(self, places: PlacesFile) -> Self {
        Self {
            places: Mutex::new(places),
            ..self
        }
    }

    /// Run `f` on what is mounted, if anything can be.
    fn archives<T>(&self, f: impl FnOnce(&mut Archives) -> T) -> Option<T> {
        let mut archives = self.archives.lock().unwrap_or_else(PoisonError::into_inner);
        archives.as_mut().map(f)
    }

    /// Unmount what termfiles processes that have exited left mounted. It
    /// blocks: run it off the UI thread.
    pub fn clean_up_after_others(&self) {
        let Some(mounter) = self.archives(|archives| archives.mounter()) else {
            return;
        };
        if let Some(base) = Archives::base() {
            archives::clean_up_after_others(&base, &*mounter);
        }
    }

    /// Unmount every mount, innermost first, writing back what was changed:
    /// at quit. One still in use (a shell in it, say) is detached, to be
    /// unmounted and written back once that has exited too.
    pub fn unmount_all(&self) {
        let Some((mounter, all)) =
            self.archives(|archives| (archives.mounter(), archives.take_all()))
        else {
            return;
        };
        for mount in all {
            if let Err(err) = archives::unmount(&*mounter, &mount, false) {
                log::warn!("{}: {err}; detaching it", mount.archive.display());
                let _ = archives::unmount(&*mounter, &mount, true);
            }
        }
    }

    /// The folders in `dir`, by name, a path through a mounted archive read
    /// where it is mounted.
    fn folders(&self, mut dir: PathBuf, hidden: bool) -> Result<Vec<Entry>, String> {
        // An archive in another is in the mount of that one.
        while !dir.is_dir()
            && let Some((archive, rest)) = archives::through_archive(&dir)
            && let Some(at) = self
                .archives(|archives| archives.mount_of(&archive).map(|mount| mount.at.clone()))
                .flatten()
        {
            dir = at.join(rest);
        }
        let mut entries = files::read_listing(&dir)?;
        entries.retain(|entry| entry.kind.is_dir() && (hidden || !entry.name.starts_with('.')));
        Ok(entries)
    }

    /// What a pick of many has added.
    fn chosen(&self) -> MutexGuard<'_, Added> {
        self.chosen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The files outputs are being saved to.
    fn outputs(&self) -> MutexGuard<'_, Outputs> {
        self.outputs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The file log.
    fn log(&self) -> MutexGuard<'_, FileLog<Undo>> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Do what `command` asks, and answer it.
    pub fn handle(&self, command: Command) {
        match command {
            Command::ArchivesSetUp(answer) => answer.give(self.archives(|_| ()).is_some()),
            Command::MountOf(archive, answer) => answer.give(
                self.archives(|archives| archives.mount_of(&archive).cloned())
                    .flatten(),
            ),
            Command::MountHolding(path, answer) => answer.give(
                self.archives(|archives| archives.mount_holding(&path).cloned())
                    .flatten(),
            ),
            Command::MountAt(dir, answer) => answer.give(
                self.archives(|archives| archives.mount_at(&dir).cloned())
                    .flatten(),
            ),
            Command::MeantBy { from, to, answer } => answer.give(
                self.archives(|archives| archives.meant_by(&from, &to))
                    .flatten(),
            ),
            Command::Shown(path, answer) => {
                let shown = self.archives(|archives| archives.shown(&path));
                answer.give(shown.unwrap_or(path));
            }
            Command::UnusedMounts {
                dirs,
                mounting,
                answer,
            } => answer.give(
                self.archives(|archives| archives.unused(&dirs, &mounting))
                    .unwrap_or_default(),
            ),
            Command::ForgetMount(at) => {
                self.archives(|archives| archives.remove(&at));
            }
            Command::Mount {
                archive,
                remember,
                answer,
            } => answer.give(self.mount(&archive, remember)),
            Command::Unmount {
                mount,
                discard,
                answer,
            } => answer.give(self.unmount(mount, discard)),
            Command::Fingerprint(at, answer) => answer.give(archives::fingerprint(&at)),
            Command::IsArchive(path, answer) => answer.give(archives::is_archive(&path)),
            Command::HoldsArchive(path, answer) => answer.give(archives::holds_archive(&path)),
            Command::ThroughArchive(path, answer) => {
                answer.give(archives::through_archive(&path));
            }
            Command::Folders {
                dir,
                hidden,
                answer,
            } => answer.give(self.folders(dir, hidden)),
            Command::NearestDir(path, answer) => answer.give(archives::nearest_dir(&path)),
            Command::Change {
                change,
                replacing,
                answer,
            } => answer.give(change::run(change, &replacing)),
            Command::OpenOutput {
                path,
                settled,
                answer,
            } => answer.give(self.outputs().open(&path, settled)),
            Command::WriteOutput {
                file,
                lines,
                answer,
            } => {
                let write = self.outputs().writer(file);
                answer.give(write(&lines));
            }
            Command::CloseOutput(file) => self.outputs().close(file),
            Command::AddChosen(paths) => self.chosen().add(paths),
            Command::ChosenWith(paths, answer) => answer.give(self.chosen().with(paths)),
            Command::RemoveChosen(path) => self.chosen().remove(&path),
            Command::ClearChosen => self.chosen().clear(),
            Command::EditPlaces(edit, answer) => answer.give(self.edit_places(edit)),
            Command::Space(folder, answer) => answer.give(space_at(&folder)),
            Command::MountDrive(id, answer) => {
                let udisks = Udisks::new().map_err(|err| no_udisks(&err));
                answer.give(udisks.and_then(|udisks| udisks.mount(&id)));
            }
            Command::EjectDrive(id, answer) => {
                let udisks = Udisks::new().map_err(|err| EjectError::Failed(no_udisks(&err)));
                answer.give(udisks.and_then(|udisks| udisks.eject(&id)));
            }
            Command::Record {
                logged,
                failed,
                undo,
                kind,
            } => self.log().record(logged, failed, undo, kind),
            Command::MarkUndone(seq) => self.log().mark_undone(seq),
            Command::LogEntries(answer) => answer.give(self.log().newest_first()),
            Command::LogState(answer) => answer.give(self.log().state()),
            Command::CheckUndo(steps, answer) => answer.give(undo::check(&steps)),
            Command::CompressContents {
                paths,
                smart,
                answer,
            } => answer.give(compress::contents(&paths, smart)),
            Command::Unpack {
                archive,
                password,
                answer,
            } => answer.give(extract::unpack(&archive, password.as_deref())),
            Command::ThrowAway(unpacked) => extract::throw_away(&unpacked),
            Command::AppsFor(path, answer) => {
                answer.give(apps::choices_for(&path, &apps::Sources::from_env()));
            }
            Command::DefaultApp(path, answer) => {
                answer.give(apps::default_for(&path, &apps::Sources::from_env()));
            }
            Command::HyperlinkTarget(address, answer) => answer.give(opener::target_of(&address)),
            Command::EntryOf(path, answer) => answer.give(files::entry_for(path)),
            Command::Launch { argv, name, answer } => answer.give(opener::launch(&argv, &name)),
            Command::Open {
                command,
                target,
                done,
                answer,
            } => answer.give(opener::open_with(&command, &target, move |outcome| {
                done.give(outcome);
            })),
            Command::ShellStart(program, answer) => answer.give(shells::start_for(&program)),
            Command::TypedPaths {
                program,
                paths,
                answer,
            } => answer.give(shells::typed_paths(&program, &paths)),
            Command::CdMarker(terminal, answer) => answer.give(
                ipc::socket_dir()
                    .map(|dir| dir.join(format!("{}-{terminal}.cd", std::process::id()))),
            ),
            Command::Mark(marker, answer) => answer.give(std::fs::write(marker, "").is_ok()),
            Command::Unmark(marker) => {
                let _ = std::fs::remove_file(marker);
            }
            Command::NameToSave(path, answer) => answer.give(picking::offered_name(&PickRequest {
                path,
                ..PickRequest::default()
            })),
            Command::WriteChoice {
                output,
                paths,
                answer,
            } => answer.give(
                picking::write_choice(output.as_deref(), &paths)
                    .map_err(|err| format!("cannot write what was chosen: {err}")),
            ),
            Command::ReadText(path, answer) => answer.give(std::fs::read_to_string(path).ok()),
            Command::WriteLayout { path, text, answer } => {
                answer.give(layout::write(&path, &text));
            }
            Command::ListLayouts(dir, answer) => answer.give(layout::list(&dir)),
            Command::LayoutPath { dir, name, answer } => {
                answer.give(layout::path_for_name(&dir, &name));
            }
        }
    }

    /// Edit the folders of a places pane. One in an archive is refused: it
    /// is there only while the archive is mounted.
    fn edit_places(&self, edit: Edit) -> Result<Listed, String> {
        if let Edit::Add { paths, .. } = &edit
            && let Some(inside) = paths.iter().find(|path| {
                self.archives(|archives| archives.mount_holding(path).is_some()) == Some(true)
            })
        {
            let name = inside.file_name().unwrap_or(inside.as_os_str());
            return Err(format!(
                "{} is in an archive, so it cannot be kept in Places",
                name.to_string_lossy()
            ));
        }
        let places = self.places.lock().unwrap_or_else(PoisonError::into_inner);
        places.edit(edit)
    }

    /// Mount `archive`, noting what it holds with `remember` unless it is
    /// read-only, and keep the mount.
    fn mount(&self, archive: &std::path::Path, remember: bool) -> Result<Mount, MountError> {
        let (mut plan, mounter) = self
            .archives(|archives| (archives.plan(archive), archives.mounter()))
            .ok_or(MountError::NotInstalled)?;
        archives::mount(&*mounter, &plan)?;
        if remember && !plan.read_only {
            plan.contents = Some(archives::fingerprint(&plan.at));
        }
        self.archives(|archives| archives.add(plan.clone()));
        Ok(plan)
    }

    /// Unmount `mount`, keeping it again if it will not go.
    fn unmount(&self, mount: Mount, discard: bool) -> Result<(bool, Option<String>), String> {
        let mounter = self
            .archives(|archives| archives.mounter())
            .ok_or("archives are not set up")?;
        let done = if discard {
            archives::discard_changes(&*mounter, &mount).map(|why| (true, why))
        } else {
            archives::unmount(&*mounter, &mount, false).map(|written| (written, None))
        };
        if done.is_err() {
            self.archives(|archives| archives.add(mount));
        }
        done
    }
}

/// Why udisks cannot be asked anything.
fn no_udisks(err: &zbus::Error) -> String {
    format!("cannot reach udisks: {err}")
}
