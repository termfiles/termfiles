//! Taking archives apart, by the real bsdtar: one thing at the top put
//! straight beside the archive, several in a folder named after it, and
//! nothing left half done. What a taken name does is the pane tests'
//! (`panels::tests::compressing`).

use super::*;

/// Take `archive` apart and put it where it wants to go, as an extraction
/// with no name taken does.
fn extract_here(archive: &Path) -> Result<PathBuf, String> {
    let unpacked = unpack(archive)?;
    unpacked.place(&unpacked.wants)
}

/// A fresh folder, with an archive `name` made of the paths `inside` (as
/// they are in a folder of their own) by bsdtar.
fn archive_of(dir: &Path, name: &str, inside: &[(&str, &str)]) -> PathBuf {
    let src = dir.join(format!("{name}.src"));
    for (path, text) in inside {
        let path = src.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let tops: Vec<String> = std::fs::read_dir(&src)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    let archive = dir.join(name);
    let made = Command::new(BSDTAR)
        .args(["-a", "-c", "-f"])
        .arg(&archive)
        .arg("-C")
        .arg(&src)
        .arg("--")
        .args(&tops)
        .status()
        .unwrap();
    assert!(made.success());
    std::fs::remove_dir_all(&src).unwrap();
    archive
}

/// What is left in `dir` but the archives, and nothing hidden.
fn left(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_single_folder_at_the_top_goes_straight_beside_the_archive() {
    let dir = crate::scratch::TempDir::new("extract-one-folder");
    let archive = archive_of(
        &dir,
        "photos.zip",
        &[("photos/a.jpg", "a"), ("photos/b.jpg", "b")],
    );
    let made = extract_here(&archive).unwrap();
    assert_eq!(made, dir.join("photos"));
    assert_eq!(
        std::fs::read_to_string(dir.join("photos/a.jpg")).unwrap(),
        "a"
    );
    assert_eq!(
        left(&dir),
        ["photos", "photos.zip"],
        "nothing else, nothing hidden"
    );
}

#[test]
fn several_at_the_top_go_in_a_folder_named_after_the_archive() {
    let dir = crate::scratch::TempDir::new("extract-several");
    let archive = archive_of(&dir, "notes.tar.gz", &[("a.txt", "a"), ("b.txt", "b")]);
    let made = extract_here(&archive).unwrap();
    assert_eq!(made, dir.join("notes"), "without .tar.gz");
    assert_eq!(left(&made), ["a.txt", "b.txt"]);
    assert_eq!(left(&dir), ["notes", "notes.tar.gz"]);
}

/// A name taken is not written over: the place is refused, and the work
/// folder kept for another name.
#[test]
fn a_taken_name_is_not_written_over() {
    let dir = crate::scratch::TempDir::new("extract-taken");
    let archive = archive_of(&dir, "notes.zip", &[("a.txt", "new"), ("b.txt", "b")]);
    std::fs::create_dir(dir.join("notes")).unwrap();
    std::fs::write(dir.join("notes/a.txt"), "mine").unwrap();
    let unpacked = unpack(&archive).unwrap();
    assert_eq!(unpacked.wants, dir.join("notes"), "it still wants its name");
    assert!(unpacked.place(&unpacked.wants).is_err());
    assert_eq!(
        std::fs::read_to_string(dir.join("notes/a.txt")).unwrap(),
        "mine"
    );
    let made = unpacked.place(&dir.join("other")).unwrap();
    assert_eq!(left(&made), ["a.txt", "b.txt"]);
}

#[test]
fn a_file_that_is_not_an_archive_leaves_nothing() {
    let dir = crate::scratch::TempDir::new("extract-fails");
    let archive = dir.join("broken.zip");
    std::fs::write(&archive, "not a zip at all").unwrap();
    let failed = extract_here(&archive);
    assert!(failed.is_err_and(|err| err.starts_with("cannot extract broken.zip")));
    assert_eq!(left(&dir), ["broken.zip"], "no hidden folder left");
}

/// A zip with a password says so, at once rather than asking on a
/// terminal, and leaves nothing.
#[test]
fn a_zip_with_a_password_says_so_and_leaves_nothing() {
    let dir = crate::scratch::TempDir::new("extract-password");
    std::fs::write(dir.join("a.txt"), "secret").unwrap();
    let archive = dir.join("locked.zip");
    let made = Command::new(BSDTAR)
        .args(["-a", "-c", "-f"])
        .arg(&archive)
        .args([
            "--options",
            "zip:encryption=aes256",
            "--passphrase",
            "open sesame",
        ])
        .arg("-C")
        .arg(&*dir)
        .arg("a.txt")
        .status()
        .unwrap();
    assert!(made.success());
    std::fs::remove_file(dir.join("a.txt")).unwrap();

    let started = std::time::Instant::now();
    let failed = extract_here(&archive);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "not waiting"
    );
    assert!(
        failed
            .as_ref()
            .is_err_and(|err| err.contains("has a password")),
        "{failed:?}"
    );
    assert_eq!(left(&dir), ["locked.zip"]);
}
