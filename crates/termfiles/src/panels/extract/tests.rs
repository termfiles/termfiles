//! Taking archives apart, by the real bsdtar: one thing at the top put
//! straight beside the archive, several in a folder named after it, and
//! nothing written over or left half done.

use super::*;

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

#[test]
fn nothing_is_written_over() {
    let dir = crate::scratch::TempDir::new("extract-taken");
    let archive = archive_of(&dir, "photos.zip", &[("photos/a.jpg", "new")]);
    std::fs::create_dir(dir.join("photos")).unwrap();
    std::fs::write(dir.join("photos/a.jpg"), "mine").unwrap();

    // The one folder's name is taken: it goes in a folder of its own.
    let made = extract_here(&archive).unwrap();
    assert_eq!(made, dir.join("photos (2)"));
    assert_eq!(
        std::fs::read_to_string(dir.join("photos/a.jpg")).unwrap(),
        "mine"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("photos (2)/photos/a.jpg")).unwrap(),
        "new"
    );
    // Again: the next free name.
    assert_eq!(extract_here(&archive).unwrap(), dir.join("photos (3)"));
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
