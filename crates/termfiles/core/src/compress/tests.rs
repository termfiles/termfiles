//! Making archives: what goes in, each format by the real bsdtar, a
//! password, and splitting.

use std::process::{Command, Stdio};

use termfiles_protocol::compress::Level;

use super::*;
use crate::bsdtar::BSDTAR;

fn scratch(name: &str) -> crate::scratch::TempDir {
    let dir = crate::scratch::TempDir::new(name);
    std::fs::create_dir(dir.join("photos")).unwrap();
    std::fs::write(dir.join("photos/one.jpg"), "1").unwrap();
    std::fs::write(dir.join("photos/two.jpg"), "2").unwrap();
    std::fs::write(dir.join("notes.txt"), "notes").unwrap();
    dir
}

fn request(dir: &Path, names: &[&str], file: &str) -> Making {
    Making {
        base: dir.to_path_buf(),
        names: names.iter().map(PathBuf::from).collect(),
        file: file.to_string(),
        level: Level::Normal,
        password: None,
        part_size: None,
    }
}

fn listed(archive: &Path, passphrase: Option<&str>) -> Vec<String> {
    let mut command = Command::new(BSDTAR);
    command.arg("-t").arg("-f").arg(archive);
    if let Some(passphrase) = passphrase {
        command.arg("--passphrase").arg(passphrase);
    }
    let out = command.stdin(Stdio::null()).output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn smart_contents_extract_a_lone_folder() {
    let dir = scratch("compress-smart");
    let (base, names) = contents(&[dir.join("photos")], true).unwrap();
    assert_eq!(base, dir.join("photos"), "from inside the folder");
    assert_eq!(names, [PathBuf::from("one.jpg"), PathBuf::from("two.jpg")]);
    let (base, names) = contents(&[dir.join("notes.txt")], true).unwrap();
    assert_eq!(
        (base, names),
        (dir.to_path_buf(), vec![PathBuf::from("notes.txt")])
    );
}

#[test]
fn without_smart_everything_goes_in_as_it_is() {
    let dir = scratch("compress-plain");
    let (base, names) = contents(&[dir.join("photos")], false).unwrap();
    assert_eq!(
        (base, names),
        (dir.to_path_buf(), vec![PathBuf::from("photos")])
    );
    assert_eq!(contents(&[], false), None);
}

#[test]
fn each_format_and_level_makes_an_archive_that_reads_back() {
    let dir = scratch("compress-formats");
    std::fs::write(dir.join("-dash"), "a name").unwrap();
    for format in FORMATS {
        for level in Level::ALL {
            let file = format!("out-{level:?}{}", format.ending);
            let mut asked = request(&dir, &["notes.txt", "photos", "-dash"], &file);
            asked.level = level;
            let to = dir.join(&file);
            make_archive(&asked, &to).unwrap_or_else(|err| panic!("{err}"));
            let names = listed(&to, None);
            for name in ["notes.txt", "photos/one.jpg", "-dash"] {
                assert!(names.iter().any(|each| each == name), "{file}: {names:?}");
            }
        }
    }
}

#[test]
fn a_zip_with_a_password_opens_only_with_it() {
    let dir = scratch("compress-password");
    let mut asked = request(&dir, &["notes.txt"], "locked.zip");
    asked.password = Some("open sesame".into());
    let to = dir.join("locked.zip");
    make_archive(&asked, &to).unwrap();
    let out = |passphrase: &str| {
        Command::new(BSDTAR)
            .args(["-x", "-O", "-f"])
            .arg(&to)
            .arg("--passphrase")
            .arg(passphrase)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    assert_eq!(String::from_utf8_lossy(&out("open sesame").stdout), "notes");
    assert!(!out("wrong").status.success(), "not with another");
}

#[test]
fn a_split_archive_is_parts_that_join_back() {
    let dir = scratch("compress-split");
    std::fs::write(dir.join("big"), vec![7u8; 10_000]).unwrap();
    let mut asked = request(&dir, &["big"], "big.tar");
    asked.part_size = Some(4096);
    let to = dir.join("big.tar");
    make_archive(&asked, &to).unwrap();
    let whole = std::fs::read(&to).unwrap();
    let parts = split(&to, 4096).unwrap();
    assert_eq!(parts[0], dir.join("big.tar.001"));
    assert!(!to.exists(), "the whole goes");
    let mut joined = Vec::new();
    let mut n = 1;
    while let Ok(part) = std::fs::read(part_path(&to, n)) {
        assert!(part.len() <= 4096);
        joined.extend(part);
        n += 1;
    }
    assert!(n > 3, "several parts");
    assert_eq!(joined, whole);
}

#[test]
fn a_failed_archive_leaves_nothing() {
    let dir = scratch("compress-fails");
    let to = dir.join("out.zip");
    let failed = make_archive(&request(&dir, &["not-there"], "out.zip"), &to);
    assert!(failed.is_err_and(|err| err.starts_with("cannot make")));
    assert!(!to.exists());
}

/// A name taken since it was settled fails the archive, and what is there
/// stays: the whole's name, or one of its parts'.
#[test]
fn what_is_there_is_not_written_over() {
    let dir = crate::scratch::TempDir::new("compress-taken");
    std::fs::write(dir.join("note"), "x".repeat(30_000)).unwrap();
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    let making = |part_size| Making {
        base: dir.to_path_buf(),
        names: vec!["note".into()],
        file: "note.tar".into(),
        level: termfiles_protocol::compress::Level::Normal,
        password: None,
        part_size,
    };
    std::fs::write(dir.join("note.tar"), "mine").unwrap();
    assert!(compress(&making(None), &dir.join("note.tar")).is_err());
    assert_eq!(read("note.tar").as_deref(), Some("mine"));

    std::fs::remove_file(dir.join("note.tar")).unwrap();
    std::fs::write(dir.join("note.tar.002"), "mine").unwrap();
    assert!(compress(&making(Some(10_000)), &dir.join("note.tar")).is_err());
    assert_eq!(read("note.tar.002").as_deref(), Some("mine"));
    assert!(!dir.join("note.tar.001").exists() && !dir.join("note.tar").exists());
}
