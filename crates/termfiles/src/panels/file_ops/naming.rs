//! Renaming a file, and making a file or a folder: asking the name, then
//! settling it.

use super::*;

/// What the palette is asking a name for.
pub(in crate::panels) enum NameFor {
    /// A new name for the file at `path`, in pane `pane`.
    Rename { panel: EntityId, path: PathBuf },
    /// A file or directory to make in `dir`, shown in pane `pane`.
    Create { panel: EntityId, dir: PathBuf },
}

impl Workspace {
    /// Ask a new name for the file at `path`, shown in `pane`.
    pub(in crate::panels) fn ask_rename(
        &mut self,
        panel: EntityId,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.ask_name(
            "New name",
            "Rename to",
            &name,
            NameFor::Rename { panel, path },
            window,
            cx,
        );
    }

    /// Ask the name of a file to make in `dir` (a directory, ending in `/`),
    /// shown in `pane`.
    pub(in crate::panels) fn ask_create(
        &mut self,
        panel: EntityId,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_name(
            "Name to make (end it with / for a folder)",
            "Make",
            "",
            NameFor::Create { panel, dir },
            window,
            cx,
        );
    }

    fn ask_name(
        &mut self,
        prompt: &'static str,
        label: &'static str,
        initial: &str,
        what: NameFor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let redraw = move |cx: &mut gpui::App| {
            let _ = this.update(cx, |_, cx| cx.notify());
        };
        self.palette = Some(Palette::ask_text(
            prompt, label, initial, redraw, window, cx,
        ));
        self.pick = Some(Pick::Name(what));
        cx.notify();
    }

    /// The name typed for `what`. A rename asks first if `[confirm]` says
    /// to; making a file does not, its name being asked already.
    pub(in crate::panels) fn named(
        &mut self,
        what: NameFor,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match what {
            NameFor::Rename { panel, path } => {
                let old = called(std::slice::from_ref(&path));
                if Settings::get(cx).confirm.rename && old != name {
                    let row = format!("Rename {old} to {name}");
                    let what = ConfirmFor::Rename { panel, path, name };
                    return self.ask_confirm("Rename?", row, what, window, cx);
                }
                self.run_rename(panel, path, name, window, cx);
            }
            NameFor::Create { panel, dir } => self.run_create(panel, dir, name, window, cx),
        }
    }

    /// Rename `path` to `name`, or the name `[name-taken]` gives for a
    /// taken one.
    pub(super) fn run_rename(
        &mut self,
        panel: EntityId,
        path: PathBuf,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = parents(std::slice::from_ref(&path));
        let to = path.parent().map(|parent| parent.join(&name));
        let a_name = termfiles_files::is_name(&name);
        if to.as_ref() == Some(&path) {
            // The name it has: nothing to do.
            return;
        }
        let Some(to) = to.filter(|_| a_name) else {
            // Nothing to settle: the rename says what is wrong.
            let logged = Logged::new(format!("Renamed {} to {name}", shown(&path, cx)));
            return self.run_file_op(logged, changed, Some(panel), cx, move || {
                rename(&path, &name).map(|to| Done::made(Some(to)))
            });
        };
        let wanted = Wanted {
            sources: vec![path.clone()],
            ..Wanted::new(to, path.is_dir())
        };
        let then = move |workspace: &mut Self,
                         outcome: Outcome,
                         _: &mut Window,
                         cx: &mut Context<Self>| {
            let Some(settled) = only(outcome) else {
                return;
            };
            let mut what = format!(
                "Renamed {} to {}",
                shown(&path, cx),
                settled.to.file_name().unwrap_or_default().to_string_lossy()
            );
            if settled.replace {
                what.push_str(", the one there to the trash");
            }
            workspace.run_file_op(Logged::new(what), changed, Some(panel), cx, move || {
                let room = make_room([&settled])?;
                let name = settled.to.file_name().unwrap_or_default().to_string_lossy();
                let to = rename(&path, &name)?;
                let undo = Undo::default()
                    .then(UndoStep::MoveBack(vec![(to.clone(), path)]))
                    .then(UndoStep::Restore(room));
                Ok(Done::made(Some(to)).with_undo(undo))
            });
        };
        self.settle_names(vec![wanted], "renamed", window, cx, Box::new(then));
    }

    /// Make `name` in `dir` (see [`create`]), or what `[name-taken]` gives
    /// for a taken one: the last name in it, numbered.
    fn run_create(
        &mut self,
        panel: EntityId,
        dir: PathBuf,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = vec![dir.clone()];
        let as_dir = name.ends_with('/');
        let path = name.trim_end_matches('/');
        if !termfiles_files::is_makeable(path) {
            // `create` says what is wrong.
            let logged = Logged::new(format!("Made {name} in {}", shown(&dir, cx)));
            return self.run_file_op(logged, changed, Some(panel), cx, move || {
                create(&dir, &name).map(|made| Done::made(Some(made)))
            });
        }
        let wanted = Wanted::new(dir.join(path), as_dir);
        let then = move |workspace: &mut Self,
                         outcome: Outcome,
                         _: &mut Window,
                         cx: &mut Context<Self>| {
            let Some(settled) = only(outcome) else {
                return;
            };
            let Ok(path) = settled.to.strip_prefix(&dir).map(Path::to_path_buf) else {
                return;
            };
            let mut name = path.to_string_lossy().into_owned();
            if as_dir {
                name.push('/');
            }
            let mut what = format!(
                "Made {}{}",
                shown(&settled.to, cx),
                if as_dir { "/" } else { "" }
            );
            if settled.replace {
                what.push_str(", the one there to the trash");
            }
            workspace.run_file_op(Logged::new(what), changed, Some(panel), cx, move || {
                let room = make_room([&settled])?;
                let made = create(&dir, &name)?;
                // What the name names goes; folders made on the way to it
                // stay.
                let undo = Undo::default()
                    .then(UndoStep::Trash(vec![settled.to.clone()]))
                    .then(UndoStep::Restore(room));
                Ok(Done::made(Some(made)).with_undo(undo))
            });
        };
        self.settle_names(vec![wanted], "made", window, cx, Box::new(then));
    }
}
