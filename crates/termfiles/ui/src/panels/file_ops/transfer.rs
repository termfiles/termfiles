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
    /// first if `[confirm]` says to.
    pub fn transfer_files(
        &mut self,
        paths: Vec<PathBuf>,
        into: PathBuf,
        how: Transfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let confirm = &crate::settings::get(cx).confirm;
        let ask = match how {
            Transfer::Copy => confirm.copy,
            Transfer::Move => confirm.moves,
        };
        // A drop back where the files are does nothing, and is not asked
        // about.
        let nothing = paths
            .iter()
            .all(|path| *path == into || (how == Transfer::Move && path.parent() == Some(&into)));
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
        self.ask_confirm(prompt, row, window, cx, move |this, window, cx| {
            this.run_transfer(paths, into, how, window, cx)
        });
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
            workspace.run_file_op(logged, changed, None, cx, move |core| {
                let room = make_room(core, work.iter().map(|(_, settled)| settled))?;
                let pairs: Vec<(PathBuf, PathBuf)> = work
                    .into_iter()
                    .map(|(from, settled)| (from, settled.to))
                    .collect();
                core.ask(|answer| Command::Transfer {
                    pairs: pairs.clone(),
                    how,
                    answer,
                })?;
                // A copy's copies go; a move moves back. Then what was put
                // in the trash to make room comes back.
                let undo = match how {
                    Transfer::Copy => Undo::default().then(UndoStep::Trash(
                        pairs.into_iter().map(|(_, to)| to).collect(),
                    )),
                    Transfer::Move => Undo::default().then(UndoStep::MoveBack(
                        pairs.into_iter().map(|(from, to)| (to, from)).collect(),
                    )),
                };
                Ok(Done::default().with_undo(undo.then(UndoStep::Restore(room))))
            });
        };
        self.settle_names(wanted, verb, window, cx, Box::new(then));
    }
}
