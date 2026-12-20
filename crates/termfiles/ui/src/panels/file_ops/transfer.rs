//! Moving or copying files into a directory, by a paste or a drop.

use super::*;

impl Workspace {
    /// Move or copy `paths`, dropped on a file pane, into the directory `into`:
    /// copied with Ctrl held at the drop, moved otherwise.
    pub fn drop_files(
        &mut self,
        paths: Vec<PathBuf>,
        into: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let how = if window.modifiers().control {
            Transfer::Copy
        } else {
            Transfer::Move
        };
        self.transfer_files(paths, into, how, window, cx);
    }

    /// Move or copy `paths` into `into`, as a paste or a drop does, asking
    /// first if `[confirm]` says to. What is in an archive that cannot be
    /// written to is copied instead of moved, and that is said.
    pub fn transfer_files(
        &mut self,
        paths: Vec<PathBuf>,
        into: PathBuf,
        mut how: Transfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A drop back where the files are does nothing, and is not asked
        // about.
        let nothing = paths
            .iter()
            .all(|path| *path == into || (how == Transfer::Move && path.parent() == Some(&into)));
        if how == Transfer::Move
            && !nothing
            && let Some(archive) = paths.iter().find_map(|path| read_only_archive(path, cx))
        {
            how = Transfer::Copy;
            let name = archive.file_name().unwrap_or_default().to_string_lossy();
            let said = format!("{name} cannot be changed: copying, not moving");
            let _ = self.show_notice(Ok(said), cx);
        }
        let confirm = &crate::settings::get(cx).confirm;
        let ask = match how {
            Transfer::Copy => confirm.copy,
            Transfer::Move => confirm.moves,
        };
        if !ask || nothing {
            return self.run_transfer(paths, into, how, window, cx);
        }
        let (prompt, verb) = match how {
            Transfer::Copy => ("Copy here?", "Copy"),
            Transfer::Move => ("Move here?", "Move"),
        };
        let row = format!(
            "{verb} {} into {}",
            called(&paths),
            home_relative(&FilesPanel::shown(&into, cx))
        );
        let hold = self.hold_transfer(&paths, &into, window, cx);
        self.ask_confirm(prompt, row, window, cx, move |this, window, cx| {
            this.run_transfer(paths, into, how, window, cx);
            drop(hold);
        });
    }

    /// Keep the archives a transfer is from and to open while it is asked
    /// about and runs.
    fn hold_transfer(
        &mut self,
        paths: &[PathBuf],
        into: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Hold> {
        let held = paths.iter().cloned().chain([into.to_path_buf()]);
        self.hold_archives(held.collect(), window, cx)
    }

    /// Move or copy `paths` into `into`, the names taken there dealt with
    /// as `[name-taken]` says. The directories it changes are `into`, and
    /// for a move those the files came from.
    pub fn run_transfer(
        &mut self,
        paths: Vec<PathBuf>,
        into: PathBuf,
        how: Transfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pairs = match destinations(&paths, &into, how) {
            Ok(pairs) if pairs.is_empty() => return,
            Ok(pairs) => pairs,
            Err(err) => {
                let _ = self.show_notice(Err(err), cx);
                return;
            }
        };
        let wanted = pairs
            .iter()
            .map(|(from, to)| Wanted {
                sources: vec![from.clone()],
                ..Wanted::new(to.clone(), from.is_dir())
            })
            .collect();
        let verb = match how {
            Transfer::Move => "moved",
            Transfer::Copy => "copied",
        };
        let hold = self.hold_transfer(&paths, &into, window, cx);
        let then = move |workspace: &mut Self,
                         outcome: Outcome,
                         _: &mut Window,
                         cx: &mut Context<Self>| {
            let Some(settled) = outcome else { return };
            let work: Vec<(PathBuf, Settled)> = pairs
                .into_iter()
                .zip(settled)
                .filter_map(|((from, _), settled)| Some((from, settled?)))
                .collect();
            if work.is_empty() {
                return;
            }
            let mut changed = vec![into];
            if how == Transfer::Move {
                changed.extend(parents(&paths));
                // A cut pastes once: what it moved is no longer where it was.
                if workspace
                    .clipboard
                    .as_ref()
                    .is_some_and(|clip| clip.cut && clip.paths == paths)
                {
                    workspace.clipboard = None;
                }
            }
            let verb = match how {
                Transfer::Move => "Moved",
                Transfer::Copy => "Copied",
            };
            let logged = transferred(verb, &work, cx);
            let pairs = work
                .iter()
                .map(|(from, settled)| (from.clone(), settled.to.clone()))
                .collect();
            let op = FileOp::new(logged, Change::Transfer { pairs, how }, changed)
                .replacing(work.iter().map(|(_, settled)| settled))
                .holding(hold);
            workspace.run_file_op(op, cx);
        };
        self.settle_names(wanted, verb, window, cx, Box::new(then));
    }
}

/// The archive `path` is in, if it is open and nothing in it can be changed.
fn read_only_archive(path: &Path, cx: &App) -> Option<PathBuf> {
    let mount = Core::get(cx).ask(|answer| Command::MountHolding(path.to_path_buf(), answer))?;
    mount.read_only.then_some(mount.archive)
}
