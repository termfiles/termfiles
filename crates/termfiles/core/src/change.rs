//! Changing files (see `termfiles_protocol::change`): making room for the
//! change, doing it, and noting what takes it back, in one place, so that
//! one that fails partway loses nothing. What was put in the trash to make
//! room comes back then, where its place is free, and what takes the rest
//! back is handed over with why it failed.

use std::path::PathBuf;

use termfiles_files_core as files;
use termfiles_files_protocol::{Transfer, Trashed};
use termfiles_protocol::change::{Change, Changed};
use termfiles_protocol::undo::{Undo, UndoStep};

use crate::{compress, extract, undo};

/// Do `change`, once what is at each of `replacing` is in the trash. Blocks.
pub fn run(change: Change, replacing: &[PathBuf]) -> Changed {
    let (mut room, made_room) = files::trash(replacing);
    let mut changed = match made_room {
        Ok(()) => take(change),
        Err(why) => {
            if let Change::Place { unpacked, .. } = &change {
                extract::throw_away(unpacked);
            }
            failed(why)
        }
    };
    if changed.failed.is_some() {
        put_back(&mut room);
    }
    // Last: its place is free once what was done is taken back.
    changed.undo = changed.undo.then(UndoStep::Restore(room));
    changed
}

/// Put each of `room` back where it was, leaving those that cannot go: the
/// part done has taken their places.
fn put_back(room: &mut Vec<Trashed>) {
    room.retain(|item| files::restore(std::slice::from_ref(item)).1.is_err());
}

fn failed(why: String) -> Changed {
    Changed {
        failed: Some(why),
        ..Changed::default()
    }
}

/// Having done `undo`'s opposite, all of it or up to why not.
fn done(undo: Undo, outcome: Result<(), String>) -> Changed {
    Changed {
        made: None,
        undo,
        failed: outcome.err(),
    }
}

/// Having made `made`, taken back by `step`.
fn made(made: PathBuf, step: UndoStep) -> Changed {
    Changed {
        made: Some(made),
        undo: Undo::default().then(step),
        failed: None,
    }
}

fn take(change: Change) -> Changed {
    match change {
        Change::Trash(paths) => {
            let (trashed, outcome) = files::trash(&paths);
            done(Undo::default().then(UndoStep::Restore(trashed)), outcome)
        }
        Change::DeletePermanently(paths) => {
            done(Undo::default(), files::delete_permanently(&paths))
        }
        Change::Transfer { pairs, how } => {
            let (pairs, outcome) = files::transfer_each(&pairs, how);
            // A copy's copies go; a move moves back.
            let step = match how {
                Transfer::Copy => UndoStep::Trash(pairs.into_iter().map(|(_, to)| to).collect()),
                Transfer::Move => {
                    UndoStep::MoveBack(pairs.into_iter().map(|(from, to)| (to, from)).collect())
                }
            };
            done(Undo::default().then(step), outcome)
        }
        Change::Rename { path, name } => match files::rename(&path, &name) {
            Ok(to) => made(to.clone(), UndoStep::MoveBack(vec![(to, path)])),
            Err(why) => failed(why),
        },
        Change::Create { dir, name } => match files::create(&dir, &name) {
            // What the name names goes; folders made on the way to it stay.
            Ok(first) => made(
                first,
                UndoStep::Trash(vec![dir.join(name.trim_end_matches('/'))]),
            ),
            Err(why) => failed(why),
        },
        Change::Write { path, text } => match files::write_new(&path, &text) {
            Ok(()) => made(path.clone(), UndoStep::Trash(vec![path])),
            Err(why) => failed(why),
        },
        Change::Compress { making, to } => match compress::compress(&making, &to) {
            Ok((first, all)) => made(first, UndoStep::Trash(all)),
            Err(why) => failed(why),
        },
        Change::Place { unpacked, to } => match extract::place(&unpacked, &to) {
            Ok(placed) => made(placed.clone(), UndoStep::Trash(vec![placed])),
            Err(why) => {
                extract::throw_away(&unpacked);
                failed(why)
            }
        },
        Change::TakeBack(steps) => {
            let (back, outcome) = undo::run(&steps);
            done(back, outcome)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::TempDir;
    use std::fs;
    use std::path::Path;

    /// A scratch directory with a trash in it, and nothing else.
    fn scratch(name: &str) -> TempDir {
        let dir = TempDir::new(&format!("change-{name}"));
        files::use_trash_on_this_thread(Some(dir.join("trash")));
        dir
    }

    fn read(path: &Path) -> Option<String> {
        fs::read_to_string(path).ok()
    }

    /// Of two replacing what is there, the second fails: the first stays
    /// done, the second's comes back, and the undo gives the first's back.
    #[test]
    fn a_change_failing_partway_keeps_what_takes_back_its_part() {
        let dir = scratch("partway");
        fs::create_dir(dir.join("into")).unwrap();
        for name in ["one", "two"] {
            fs::write(dir.join("into").join(name), "old").unwrap();
        }
        fs::write(dir.join("one"), "new").unwrap();
        let into = |name: &str| dir.join("into").join(name);
        let pairs = vec![
            (dir.join("one"), into("one")),
            (dir.join("gone"), into("two")),
        ];
        let changed = run(
            Change::Transfer {
                pairs,
                how: Transfer::Move,
            },
            &[into("one"), into("two")],
        );
        assert!(changed.failed.is_some_and(|why| why.contains("gone")));
        assert_eq!(read(&into("one")).as_deref(), Some("new"));
        assert_eq!(read(&into("two")).as_deref(), Some("old"), "put back");

        let back = run(Change::TakeBack(changed.undo), &[]);
        assert_eq!(back.failed, None);
        assert_eq!(read(&dir.join("one")).as_deref(), Some("new"));
        assert_eq!(read(&into("one")).as_deref(), Some("old"));
    }

    /// Making room is all of it or none: one that cannot go to the trash
    /// brings back those that went, and nothing else is done.
    #[test]
    fn room_that_cannot_be_made_is_put_back() {
        let dir = scratch("room");
        fs::write(dir.join("there"), "old").unwrap();
        let change = Change::Create {
            dir: dir.to_path_buf(),
            name: "new".into(),
        };
        let changed = run(change, &[dir.join("there"), dir.join("gone")]);
        assert!(changed.failed.is_some());
        assert_eq!(changed.undo.some(), None);
        assert_eq!(read(&dir.join("there")).as_deref(), Some("old"));
        assert!(!dir.join("new").exists());
    }

    #[test]
    fn a_file_written_is_taken_back_and_what_it_replaced_comes_back() {
        let dir = scratch("write");
        let path = dir.join("log");
        fs::write(&path, "old").unwrap();
        let write = Change::Write {
            path: path.clone(),
            text: "new".into(),
        };
        let refused = run(write.clone(), &[]);
        assert!(refused.failed.is_some(), "never written over");
        assert_eq!(read(&path).as_deref(), Some("old"));

        let changed = run(write, std::slice::from_ref(&path));
        assert_eq!(changed.failed, None);
        assert_eq!(read(&path).as_deref(), Some("new"));
        assert_eq!(run(Change::TakeBack(changed.undo), &[]).failed, None);
        assert_eq!(read(&path).as_deref(), Some("old"));
    }

    #[test]
    fn a_trash_failing_partway_gives_back_what_went() {
        let dir = scratch("trash");
        fs::write(dir.join("one"), "1").unwrap();
        let changed = run(Change::Trash(vec![dir.join("one"), dir.join("gone")]), &[]);
        assert!(changed.failed.is_some());
        assert!(!dir.join("one").exists());
        assert_eq!(run(Change::TakeBack(changed.undo), &[]).failed, None);
        assert_eq!(read(&dir.join("one")).as_deref(), Some("1"));
    }
}
