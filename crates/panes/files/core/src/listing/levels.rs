//! The folders shown beside the one listed, while the pane shows columns: those
//! it is in, and the one under the cursor (see `Levels` in the protocol).
//!
//! What has been read of one is kept for as long as it is shown, and handed over
//! when the pane moves between them, so a column stays as it is while the
//! cursor goes from one to the next.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use termfiles_files_protocol::{Arrangement, Entry, Level, Levels, Listing, ViewOptions};

use super::Files;
use super::filter::rows_in_order;

/// The folders read, or being read, to be shown beside the one listed.
pub(super) type Beside = HashMap<PathBuf, Folder>;

#[derive(Default)]
pub(super) struct Folder {
    listing: Listing,
    /// The number of the read last started of it, if one was.
    reading: Option<u64>,
    /// What is shown of it, and by which options, once worked out from the
    /// listing above.
    level: Option<(ViewOptions, Arc<Level>)>,
}

impl Folder {
    fn new(listing: Listing) -> Self {
        Self {
            listing,
            ..Self::default()
        }
    }

    /// `dir`, which this is, shown as `view` says, with the entry at `on` picked
    /// out and among the rows even if its name is hidden.
    fn level(&mut self, dir: &Path, on: Option<&Path>, view: ViewOptions) -> Arc<Level> {
        if let Some((by, level)) = &self.level
            && *by == view
            && level.on_path() == on
        {
            return level.clone();
        }
        let entries = self.listing.entries();
        let on = on.and_then(|on| entries.iter().position(|entry| entry.path == on));
        let level = Arc::new(Level {
            dir: dir.to_path_buf(),
            rows: rows_in_order(entries, view, on),
            on,
            listing: self.listing.clone(),
        });
        self.level = Some((view, level.clone()));
        level
    }
}

/// The folders `cwd` is in, from the top, each with the path in it that leads
/// there. A folder in an archive's mount is in the archive's folder: `shown` is
/// its path through the archive.
fn above(cwd: &Path, shown: Option<&Path>) -> Vec<(PathBuf, PathBuf)> {
    // Where the mount is, and the archive it is of: what is left of the two
    // paths without the end they share.
    let mount = shown.map(|shown| {
        let (mut mount, mut archive) = (cwd, shown);
        while let (Some(name), Some(inside), Some(outside)) =
            (mount.file_name(), mount.parent(), archive.parent())
            && archive.file_name() == Some(name)
        {
            (mount, archive) = (inside, outside);
        }
        (mount, archive)
    });
    let mut folders = Vec::new();
    let mut on = cwd;
    loop {
        if let Some((mount, archive)) = mount
            && on == mount
        {
            on = archive;
        }
        let Some(dir) = on.parent() else {
            break;
        };
        folders.push((dir.to_path_buf(), on.to_path_buf()));
        on = dir;
    }
    folders.reverse();
    folders
}

impl Files {
    /// Work out the folders beside the one listed, starting to read those not
    /// read yet, and letting go of those no longer shown.
    pub(super) fn arrange_levels(&mut self) {
        if self.state.view.arrangement != Arrangement::Columns {
            self.beside.clear();
            self.state.levels = Levels::default();
            return;
        }
        let above = above(&self.state.cwd, self.state.shown_path.as_deref());
        let below = self
            .state
            .cursor_entry()
            .filter(|entry| entry.kind.is_dir())
            .map(|entry| entry.path.clone());
        let shown: BTreeSet<&PathBuf> = above.iter().map(|(dir, _)| dir).chain(&below).collect();
        self.beside.retain(|dir, _| shown.contains(dir));
        self.state.levels = Levels {
            above: above
                .iter()
                .map(|(dir, on)| self.level(dir, Some(on)))
                .collect(),
            below: below.map(|dir| self.level(&dir, None)),
        };
    }

    /// `dir` as it is shown beside the folder listed, read if it has not been.
    fn level(&mut self, dir: &Path, on: Option<&Path>) -> Arc<Level> {
        if !self.beside.contains_key(dir) {
            self.beside.insert(dir.to_path_buf(), Folder::default());
            self.read_beside(dir);
        }
        let folder = self.beside.get_mut(dir).expect("just put there");
        folder.level(dir, on, self.state.view)
    }

    /// Read `dir`, shown beside the one listed, as a job.
    fn read_beside(&mut self, dir: &Path) {
        let number = self.start_reading(dir);
        if let Some(folder) = self.beside.get_mut(dir) {
            folder.reading = Some(number);
        }
    }

    /// Read again the folders beside the one listed that `changed` names.
    pub(super) fn reread_beside(&mut self, changed: impl Fn(&Path) -> bool) {
        let dirs: Vec<PathBuf> = self.beside.keys().cloned().collect();
        for dir in dirs.iter().filter(|dir| changed(dir)) {
            self.read_beside(dir);
        }
    }

    /// Take the listing the read `number` found of `dir`, shown beside the one
    /// listed; whether it still is, and was not read again since.
    pub(super) fn set_listing_beside(
        &mut self,
        dir: &Path,
        number: u64,
        result: Result<Vec<Entry>, String>,
    ) -> bool {
        let folder = self.beside.get_mut(dir);
        let Some(folder) = folder.filter(|folder| folder.reading == Some(number)) else {
            return false;
        };
        folder.listing = result.into();
        folder.level = None;
        true
    }

    /// What is known of `dir`, to which the pane is about to move, if it was
    /// beside the folder listed, which goes beside it in its place.
    pub(super) fn trade_places(&mut self, dir: &Path) -> Option<Listing> {
        let known = self.beside.remove(dir)?;
        let left = std::mem::take(&mut self.state.listing);
        if let Listing::Entries(_) = left {
            self.beside
                .insert(self.state.cwd.clone(), Folder::new(left));
        }
        Some(known.listing).filter(|listing| matches!(listing, Listing::Entries(_)))
    }

    /// The folders beside the one listed that have been read. One not yet read is
    /// not to be watched: on an automounted or a network drive, that would wait
    /// for it on the UI thread, where reading it is a job.
    pub(super) fn read_beside_already(&self) -> impl Iterator<Item = &PathBuf> {
        let read = |folder: &Folder| matches!(folder.listing, Listing::Entries(_));
        self.beside
            .iter()
            .filter(move |(_, folder)| read(folder))
            .map(|(dir, _)| dir)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use termfiles_files_protocol::{Command, State, Step, Update};
    use termfiles_jobs_core::{Job, jobs};

    use super::*;
    use crate::listing::Listed;
    use crate::scratch::TempDir;

    /// A pane showing columns, and its reads, each run when asked.
    struct Pane {
        files: Files,
        reads: flume::Receiver<Job<Listed>>,
    }

    impl Pane {
        fn on(dir: &Path) -> Self {
            let (queue, reads) = jobs();
            let view = ViewOptions {
                arrangement: Arrangement::Columns,
                ..ViewOptions::default()
            };
            let files = Files::new(dir.to_path_buf(), view, false, queue, Arc::new(|_| ()));
            let mut pane = Self { files, reads };
            pane.after(Command::Reload);
            pane
        }

        /// Do `command`, and every read it asks for.
        fn after(&mut self, command: Command) -> Update {
            let update = self.files.handle(command);
            while let Ok(read) = self.reads.try_recv() {
                self.files.finish(read.run());
            }
            update
        }

        fn state(&self) -> &State {
            self.files.state()
        }

        /// The names shown of what is under the cursor.
        fn below(&self) -> Option<Vec<String>> {
            self.state().levels.below.as_deref().map(names)
        }
    }

    fn go_to(dir: PathBuf) -> Command {
        Command::GoTo {
            shown: dir.clone(),
            dir,
        }
    }

    fn names(level: &Level) -> Vec<String> {
        let entries = level.listing.entries();
        let name = |&ix: &usize| entries[ix].name.clone();
        level.rows.iter().map(name).collect()
    }

    /// `docs/{.old, a, b}`, `src/{lib/x, z}` and `note`.
    fn scratch(name: &str) -> TempDir {
        let dir = TempDir::new(&format!("levels-{name}"));
        for folder in ["docs/.old", "src/lib"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        for file in ["docs/a", "docs/b", "src/z", "src/lib/x", "note"] {
            fs::write(dir.join(file), "").unwrap();
        }
        dir
    }

    #[test]
    fn the_folders_above_and_the_one_under_the_cursor_are_shown() {
        let dir = scratch("shown");
        let mut pane = Pane::on(&dir.join("src"));
        let levels = &pane.state().levels;
        let parent = levels.above.last().unwrap();
        assert_eq!(parent.dir, *dir);
        assert_eq!(names(parent), ["docs", "src", "note"]);
        assert_eq!(parent.on_path(), Some(dir.join("src").as_path()));
        assert_eq!(levels.above[0].dir, Path::new("/"));
        assert_eq!(pane.below().unwrap(), ["x"], "in lib");
        pane.after(Command::MoveCursor(Step::entries(1)));
        assert_eq!(pane.below(), None, "z is a file");
    }

    /// Going from one column to the next shows what was read of it already, and
    /// the one left goes beside it.
    #[test]
    fn a_folder_gone_to_is_shown_at_once() {
        let dir = scratch("at-once");
        let mut pane = Pane::on(&dir);
        pane.after(Command::MoveCursor(Step::entries(1)));
        let update = pane.files.handle(go_to(dir.join("src")));
        assert_eq!(update.state.entries().len(), 2, "before it is read again");
        let parent = update.state.levels.above.last().unwrap();
        assert_eq!(names(parent), ["docs", "src", "note"]);

        let update = pane.files.handle(go_to(dir.to_path_buf()));
        assert_eq!(update.state.cursor_entry().unwrap().name, "src");
        let below = update.state.levels.below.unwrap();
        assert_eq!(names(&below), ["lib", "z"]);
    }

    #[test]
    fn an_entry_clicked_in_another_column_is_the_users_move() {
        let dir = scratch("clicked");
        let mut pane = Pane::on(&dir.join("src"));
        pane.after(go_to(dir.to_path_buf()));
        let update = pane.after(Command::PickNamed("note".into()));
        assert_eq!(update.moved_by_hand, Some(dir.join("note")));
        // Told of even where the pane put the cursor itself as it came.
        pane.after(go_to(dir.join("src")));
        pane.after(go_to(dir.to_path_buf()));
        let update = pane.after(Command::PickNamed("src".into()));
        assert_eq!(update.moved_by_hand, Some(dir.join("src")));
    }

    /// The way to a folder is shown even through a hidden one; the rest go by the
    /// pane's options.
    #[test]
    fn hidden_names_and_the_order_are_as_the_pane_has_them() {
        let dir = scratch("hidden");
        let mut pane = Pane::on(&dir.join("docs/.old"));
        let docs = pane.state().levels.above.last().unwrap();
        assert_eq!(names(docs), [".old", "a", "b"]);
        pane.after(go_to(dir.to_path_buf()));
        assert_eq!(pane.below().unwrap(), ["a", "b"]);
        let mut view = pane.state().view;
        view.show_hidden = true;
        view.sort.reverse = true;
        pane.after(Command::SetViewOptions(view));
        assert_eq!(pane.below().unwrap(), [".old", "b", "a"]);
    }

    #[test]
    fn only_what_changed_is_read_again() {
        let dir = scratch("changed");
        let mut pane = Pane::on(&dir);
        let new = dir.join("docs/new");
        fs::write(&new, "").unwrap();
        pane.files.handle(Command::Changed(vec![new]));
        assert_eq!(pane.reads.len(), 1);
        pane.after(Command::Changed(vec![dir.join("elsewhere/x")]));
        assert_eq!(pane.below().unwrap(), ["a", "b", "new"]);
        pane.files.handle(Command::Changed(Vec::new()));
        let shown = pane.state().levels.iter().count() + 1;
        assert_eq!(pane.reads.len(), shown, "all of it");
    }

    /// A read that comes back once the cursor is elsewhere changes nothing.
    #[test]
    fn a_folder_no_longer_shown_is_let_go_of() {
        let dir = scratch("gone");
        let mut pane = Pane::on(&dir);
        pane.files.handle(Command::MoveCursor(Step::entries(1)));
        let late = pane.reads.try_recv().unwrap();
        pane.after(Command::MoveCursor(Step::entries(1)));
        assert!(pane.files.finish(late.run()).is_none());

        let mut view = pane.state().view;
        view.arrangement = Arrangement::List;
        pane.after(Command::SetViewOptions(view));
        assert_eq!(pane.state().levels.iter().count(), 0);
        assert!(pane.files.beside.is_empty());
    }

    #[test]
    fn a_folder_that_cannot_be_read_says_why() {
        let dir = scratch("unreadable");
        let mut pane = Pane::on(&dir);
        fs::remove_dir_all(dir.join("docs")).unwrap();
        pane.after(Command::Changed(vec![dir.join("docs/a")]));
        let below = pane.state().levels.below.as_ref().unwrap();
        assert!(matches!(&below.listing, Listing::Error(why) if why.contains("docs")));
    }

    fn paths(cwd: &str, shown: Option<&str>) -> Vec<(String, String)> {
        let text = |path: PathBuf| path.display().to_string();
        above(Path::new(cwd), shown.map(Path::new))
            .into_iter()
            .map(|(dir, on)| (text(dir), text(on)))
            .collect()
    }

    fn pairs(of: &[(&str, &str)]) -> Vec<(String, String)> {
        of.iter().map(|&(a, b)| (a.into(), b.into())).collect()
    }

    #[test]
    fn a_folder_is_below_each_it_is_in() {
        assert_eq!(
            paths("/a/b/c", None),
            pairs(&[("/", "/a"), ("/a", "/a/b"), ("/a/b", "/a/b/c")])
        );
        assert_eq!(paths("/", None), []);
    }

    #[test]
    fn a_folder_in_an_archive_is_below_the_archives_own() {
        let outside = [("/", "/home"), ("/home", "/home/a.zip")];
        assert_eq!(paths("/run/m1", Some("/home/a.zip")), pairs(&outside));
        assert_eq!(
            paths("/run/m1/in/deep", Some("/home/a.zip/in/deep")),
            pairs(&[
                outside[0],
                outside[1],
                ("/run/m1", "/run/m1/in"),
                ("/run/m1/in", "/run/m1/in/deep"),
            ])
        );
    }
}
