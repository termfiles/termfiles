//! What an archive is offered to be called. Making archives is the core's
//! (`termfiles_core::compress`), and tested there.

use super::*;

/// The name offered goes by what is picked, smart or not.
#[test]
fn the_name_offered_is_the_one_picked_or_their_folder() {
    let dir = crate::scratch::TempDir::new("compress-names");
    std::fs::create_dir(dir.join("photos")).unwrap();
    std::fs::write(dir.join("notes.txt"), "notes").unwrap();
    let parent = dir.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        offered_name(&[dir.join("notes.txt")]),
        "notes",
        "without .txt"
    );
    assert_eq!(offered_name(&[dir.join("photos")]), "photos");
    let both = [dir.join("notes.txt"), dir.join("photos")];
    assert_eq!(offered_name(&both), parent, "several: their folder's");
}
