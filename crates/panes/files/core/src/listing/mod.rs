//! A file pane's core: the directory it shows, its listing, and the cursor
//! and the selection in it (see `State` in the protocol for what each is).
//!
//! Reading a directory happens off the UI thread, as a job (see
//! `termfiles-jobs-core`), because a directory on a slow or network
//! filesystem can block for seconds; the listing comes back to
//! [`Files::finish`] rather than being awaited in place, so a slow listing
//! never freezes the window.
//!
//! A **filter** narrows the rows shown to the names that fuzzily match it,
//! best first (see [`crate::fuzzy`]). The cursor and the selection stay
//! among the rows shown, and the arrow keys and Shift ranges go by the order
//! shown.
//!
//! Without a filter, the rows go in the order the pane's `ViewOptions` say,
//! which also say whether the hidden names are among them (see
//! [`crate::view_options`]).
//!
//! The filter is worked in [`filter`], the cursor and the selection
//! are moved in [`selection`], and the folders beside the one listed, in
//! columns, are [`levels`]. What a command changes is worked out here
//! without reading anything; the reads are [`read_listing`], as jobs, and
//! the watch on what is shown, [`crate::watch`].

mod filter;
mod levels;
mod selection;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use termfiles_files_protocol::{Command, Entry, Listing, State, Update, ViewOptions};
use termfiles_jobs_core::Jobs;

use crate::fs;
use crate::watch::DirWatcher;

/// A listing read, for the read numbered `number`, of `dir`.
pub struct Listed {
    number: u64,
    dir: PathBuf,
    result: Result<Vec<Entry>, String>,
}

/// What tells the pane that what it shows changed on disk, with the paths that
/// did (`Command::Changed`): called on the watcher's thread.
pub type Changed = Arc<dyn Fn(Vec<PathBuf>) + Send + Sync>;

/// The listed directory, the cursor and the selection in it, and what they
/// are worked out from.
pub struct Files {
    state: State,
    /// Whether the cursor may be on no entry (`[files] empty-cursor`): a
    /// listing shown starts with it on none rather than on the top row,
    /// and [`Self::clear_cursor`] takes it off.
    empty_cursor: bool,
    /// Whether a row took the last press: the list, under the rows, takes
    /// it after them and so learns the press was on no row. See
    /// [`Self::press_beside_rows`].
    row_pressed: bool,
    /// Whether the user has moved the cursor to another entry since the
    /// last update; see [`Self::by_hand`].
    moved_by_hand: bool,
    /// Whether the cursor's row is to be scrolled into view, since the last
    /// update.
    scroll_to_cursor: bool,
    /// Where a Shift range starts: the entry last picked without Shift.
    anchor: Option<usize>,
    /// An entry pressed while it was already selected. What the press does
    /// to the selection waits for the release, since the press may instead
    /// be the start of dragging the whole selection.
    pressed: Option<usize>,
    /// The deepest directory along the way the pane has come: moving up
    /// keeps it, so the way back down is still known; moving anywhere else
    /// (down past it, or off it) makes it where the pane is.
    trail: PathBuf,
    /// The name to put the cursor on when the listing of a directory just
    /// moved to arrives: the next step along the trail, if it goes on below.
    arriving_on: Option<String>,
    /// A name the cursor is to go to once the next listing has it: one just
    /// made or renamed. See [`Self::put_cursor_on`].
    wanted: Option<String>,
    /// The folders beside the one listed, in columns.
    beside: levels::Beside,
    /// Where the reads go.
    jobs: Jobs<Listed>,
    /// How many reads have been started.
    reads: u64,
    /// The number of the read of the directory shown last started: one that
    /// finishes for an earlier read is not shown, a later one being on its way.
    reading: u64,
    /// What a watch calls when what it watches changes.
    changed: Changed,
    /// The watch on what is shown: `None` until it is asked for, or where there
    /// can be none (inotify's limit reached), which leaves the listing as it
    /// was read.
    watcher: Option<DirWatcher>,
}

impl Files {
    /// A pane on `cwd`, showing its rows as `view` says, with the cursor
    /// allowed on no row when `empty_cursor`, reading on `jobs`. Nothing is
    /// read until it is asked (`Command::Reload`). `changed` is called when
    /// a directory watched (`Command::Watch`) changes on disk.
    pub fn new(
        cwd: PathBuf,
        view: ViewOptions,
        empty_cursor: bool,
        jobs: Jobs<Listed>,
        changed: Changed,
    ) -> Self {
        Self {
            trail: cwd.clone(),
            state: State {
                cwd,
                view,
                ..State::default()
            },
            empty_cursor,
            row_pressed: false,
            moved_by_hand: false,
            scroll_to_cursor: false,
            anchor: None,
            pressed: None,
            arriving_on: None,
            wanted: None,
            beside: levels::Beside::new(),
            jobs,
            reads: 0,
            reading: 0,
            changed,
            watcher: None,
        }
    }

    /// What is shown.
    pub fn state(&self) -> &State {
        &self.state
    }

    /// Do `command`, returning what it changed.
    pub fn handle(&mut self, command: Command) -> Update {
        match command {
            Command::MoveCursor(step) => self.move_cursor(step),
            Command::ExtendCursor(step) => self.extend_cursor(step),
            Command::JumpCursor(step) => self.jump_cursor(step),
            Command::CursorToEnd(last) => self.cursor_to_end(last),
            Command::ToggleAndStep => self.toggle_and_step(),
            Command::SelectAll => self.select_all(),
            Command::ClearCursor => self.clear_cursor(),
            Command::PressBesideRows => self.press_beside_rows(),
            Command::SelectCursorOnly => self.select_cursor_only(),
            Command::PointAt(ix) => self.point_at(ix),
            Command::Press(ix, held) => self.press(ix, held),
            Command::Release(ix, held) => self.release(ix, held),
            Command::SetFilter(filter) => self.set_filter(&filter),
            Command::SetViewOptions(view) => self.set_view_options(view),
            Command::GoTo { dir, shown } => {
                if dir != self.state.cwd {
                    let known = self.trade_places(&dir);
                    self.set_cwd(dir);
                    self.set_shown_path(shown);
                    if let Some(listing) = known {
                        self.show_listing(listing);
                    }
                    self.follow();
                    self.reload();
                }
            }
            Command::PutCursorOn(name) => self.put_cursor_on(&name),
            Command::PickNamed(name) => {
                self.put_cursor_on(&name);
                self.moved_by_hand = true;
            }
            Command::Reload => {
                self.reload();
                self.reread_beside(|_| true);
            }
            Command::Changed(paths) => self.reread(&paths),
            Command::Watch => self.watch(),
        }
        self.update()
    }

    /// Show a listing read: what it changed, or `None` for one of a
    /// directory the pane has since left, or overtaken by a later read.
    pub fn finish(&mut self, listed: Listed) -> Option<Update> {
        let Listed {
            number,
            dir,
            result,
        } = listed;
        let shown = if number == self.reading {
            self.set_listing(&dir, result)
        } else {
            self.set_listing_beside(&dir, number, result)
        };
        shown.then(|| self.update())
    }

    /// The state as it is now, and what has happened to it since the last
    /// update.
    fn update(&mut self) -> Update {
        self.arrange_levels();
        self.follow();
        Update {
            state: self.state.clone(),
            moved_by_hand: self.take_hand_move(),
            scroll_to_cursor: std::mem::take(&mut self.scroll_to_cursor),
        }
    }

    /// Read the directory shown, as a job.
    fn reload(&mut self) {
        self.reading = self.start_reading(&self.state.cwd.clone());
    }

    /// Start a job reading `dir`, returning its number.
    fn start_reading(&mut self, dir: &Path) -> u64 {
        self.reads += 1;
        let (number, dir) = (self.reads, dir.to_path_buf());
        self.jobs.start(move || Listed {
            number,
            result: read_listing(&dir),
            dir,
        });
        number
    }

    /// Read again what is shown of where `paths` are, which changed: all of it
    /// with none.
    fn reread(&mut self, paths: &[PathBuf]) {
        let changed = |dir: &Path| {
            let holds = |path: &PathBuf| path.parent() == Some(dir) || path == dir;
            paths.is_empty() || paths.iter().any(holds)
        };
        if changed(&self.state.cwd) {
            self.reload();
        }
        self.reread_beside(changed);
    }

    /// Watch what is shown from now on.
    fn watch(&mut self) {
        let changed = self.changed.clone();
        self.watcher = DirWatcher::new(move |paths| changed(paths))
            .inspect_err(|err| log::warn!("{err}; listings will not follow changes"))
            .ok();
    }

    /// Point the watch, if there is one, at what is shown.
    fn follow(&mut self) {
        let Some(mut watcher) = self.watcher.take() else {
            return;
        };
        let mut dirs: BTreeSet<PathBuf> = self.read_beside_already().cloned().collect();
        dirs.insert(self.state.cwd.clone());
        watcher.watch(dirs);
        self.watcher = Some(watcher);
    }

    /// Apply a freshly read listing of `dir`, keeping the cursor and the
    /// selection on the same names where they are still shown.
    ///
    /// Reads finish in any order, so a listing for a directory the pane has
    /// since left is dropped: otherwise a slow read of the old directory that
    /// lands after the new one would show the old contents under the new
    /// path. Returns whether the listing was applied.
    pub fn set_listing(&mut self, dir: &Path, result: Result<Vec<Entry>, String>) -> bool {
        if dir != self.state.cwd {
            return false;
        }
        self.show_listing(result.into());
        true
    }

    /// Show `listing`, of the directory shown, as [`Self::set_listing`] says.
    fn show_listing(&mut self, listing: Listing) {
        let arriving_on = self.arriving_on.take();
        let wanted = self.wanted.take();
        // A directory just moved to is shown where its cursor lands. Read
        // again, it stays as it is scrolled: it changes on disk while the
        // user looks elsewhere in it.
        if !matches!(self.state.listing, Listing::Entries(_)) {
            self.scroll_to_cursor();
        }
        self.regroup(wanted, arriving_on, |pane| pane.state.listing = listing);
    }

    /// Show the listing as `view` says, keeping the cursor and the
    /// selection on their names where they are still shown. A column left
    /// out leaves the rows as they are: it still sorts them, by Files: Sort
    /// by Size, say.
    fn set_view_options(&mut self, view: ViewOptions) {
        self.regroup(None, None, |pane| pane.state.view = view);
    }

    /// Make `change` to what the rows are worked out from, and work them out
    /// again, keeping the cursor and the selection on the same names where
    /// they are still shown. `wanted` is a name to put the cursor on ahead
    /// of the one it is on, picked alone; `fallback` one for a cursor that
    /// was on nothing.
    fn regroup(
        &mut self,
        wanted: Option<String>,
        fallback: Option<String>,
        change: impl FnOnce(&mut Self),
    ) {
        let wanted_name = wanted.clone();
        let state = &self.state;
        let name = |ix: Option<usize>| ix.and_then(|ix| state.name(ix)).map(str::to_owned);
        let (cursor, anchor) = (
            wanted.or_else(|| name(state.cursor)).or(fallback),
            name(self.anchor),
        );
        let selection: Vec<String> = state
            .selection
            .iter()
            .filter_map(|&ix| state.name(ix).map(str::to_owned))
            .collect();
        let old_place = state.place_of_cursor();
        self.pressed = None;
        change(self);
        self.match_rows();
        let (rows, entries) = (&self.state.rows, self.state.entries());
        let find = |name: &str| {
            rows.iter()
                .map(|row| row.entry)
                .find(|&ix| entries[ix].name == name)
        };
        // A cursor whose row went stays at its place, on the row that took
        // it (or the last one); a first listing puts it at the top, or, where
        // the cursor may be empty, on nothing.
        let on_nothing = cursor.is_none() && self.empty_cursor;
        let new_cursor = cursor.and_then(|name| find(&name)).or_else(|| {
            let last = rows.len().checked_sub(1)?;
            (!on_nothing).then(|| rows[old_place.unwrap_or(0).min(last)].entry)
        });
        let new_anchor = anchor.and_then(|name| find(&name)).or(new_cursor);
        let new_selection = selection.iter().filter_map(|name| find(name)).collect();
        self.state.cursor = new_cursor;
        self.anchor = new_anchor;
        self.state.selection = new_selection;
        // A name wanted and found is picked alone, as a click would, and
        // shown.
        if wanted_name.is_some()
            && wanted_name.as_deref() == self.state.cursor.and_then(|ix| self.state.name(ix))
        {
            self.state.selection = self.state.cursor.into_iter().collect();
            self.anchor = self.state.cursor;
            self.scroll_to_cursor();
        }
        // With nothing it held left, the selection is the cursor's row, as it
        // is when a listing is first shown.
        if self.state.selection.is_empty() {
            self.state.selection.extend(self.state.cursor);
        }
    }

    /// Show `dir` in place of the directory shown, nothing picked or
    /// filtered in it until its listing arrives. Where the trail goes on below
    /// `dir`, the cursor then lands on its next step: from `/a/b/c` up to `/a`
    /// on `b`, and back down to `/a/b` on `c`. Elsewhere it starts at the top.
    pub fn set_cwd(&mut self, dir: PathBuf) {
        if !self.trail.starts_with(&dir) {
            self.trail = dir.clone();
        }
        self.arriving_on = self
            .trail
            .strip_prefix(&dir)
            .ok()
            .and_then(|below| below.components().next())
            .map(|child| child.as_os_str().to_string_lossy().into_owned());
        self.state = State {
            cwd: dir,
            view: self.state.view,
            ..State::default()
        };
        self.anchor = None;
        self.pressed = None;
    }

    /// Put the cursor on the row named `name`, picking it alone: now if it is
    /// shown, else when a listing next has it (a file just made, which the
    /// listing has not been read again with yet).
    pub fn put_cursor_on(&mut self, name: &str) {
        let found = self
            .state
            .rows
            .iter()
            .map(|row| row.entry)
            .find(|&ix| self.state.name(ix) == Some(name));
        match found {
            Some(ix) => {
                self.pick(ix);
                self.scroll_to_cursor();
            }
            None => self.wanted = Some(name.to_owned()),
        }
    }

    /// Show `path` for the directory shown, in place of its own, until the
    /// pane moves: what the directory stands for, such as the archive a
    /// mount is of.
    pub fn set_shown_path(&mut self, path: PathBuf) {
        self.state.shown_path = (path != self.state.cwd).then_some(path);
    }
}

/// Read a directory and turn failures into a message the UI can show.
pub fn read_listing(dir: &Path) -> Result<Vec<Entry>, String> {
    fs::read_dir(dir).map_err(|err| format!("{}: {err}", dir.display()))
}
