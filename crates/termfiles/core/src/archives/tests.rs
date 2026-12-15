//! The archives' own parts, without a window: names, paths through
//! archives, what is mounted, and a mount's lifecycle on disk.

use std::sync::Arc;

use super::*;

struct NoMounts;

impl Mounter for NoMounts {
    fn mount(&self, _: &Path, _: &Path, _: bool) -> Result<(), MountError> {
        Ok(())
    }
    fn unmount(&self, _: &Path, _: bool) -> Result<(), String> {
        Ok(())
    }
}

fn archives() -> Archives {
    Archives::new(PathBuf::from("/run/t/archives/1"), Arc::new(NoMounts))
}

#[test]
fn an_archive_is_known_by_its_name() {
    for name in ["a.zip", "a.TAR.GZ", "a.tgz", "a.7z", "a.tar.zst", "a.iso"] {
        assert!(is_archive(Path::new(name)), "{name}");
    }
    for name in ["a.gz", "zip", ".zip", "a.txt", "a.zipx"] {
        assert!(!is_archive(Path::new(name)), "{name}");
    }
}

#[test]
fn a_format_libarchive_cannot_write_is_mounted_read_only() {
    let archives = archives();
    assert!(archives.plan(Path::new("/nowhere/a.rar")).read_only);
    assert!(!archives.plan(Path::new("/nowhere/a.zip")).read_only);
    let at = archives.plan(Path::new("/nowhere/a.zip")).at;
    assert!(at.starts_with("/run/t/archives/1"));
    assert_eq!(
        at,
        archives.plan(Path::new("/nowhere/a.zip")).at,
        "the same place"
    );
}

#[test]
fn a_backup_already_there_makes_the_mount_read_only() {
    let dir = crate::scratch::TempDir::new("archives-backup");
    let archive = dir.join("a.zip");
    std::fs::write(&archive, "").unwrap();
    assert!(!archives().plan(&archive).read_only);
    std::fs::write(dir.join("a.zip.orig"), "mine").unwrap();
    let plan = archives().plan(&archive);
    assert!(plan.read_only && plan.had_backup);
}

#[test]
fn a_path_in_a_mount_is_shown_through_its_archive_nested_too() {
    let mut archives = archives();
    let outer = archives.plan(Path::new("/home/u/a.zip"));
    archives.add(outer.clone());
    let inner = archives.plan(&outer.at.join("in/b.tar"));
    archives.add(inner.clone());

    assert_eq!(archives.shown(&outer.at), Path::new("/home/u/a.zip"));
    assert_eq!(
        archives.shown(&outer.at.join("in")),
        Path::new("/home/u/a.zip/in")
    );
    assert_eq!(
        archives.shown(&inner.at.join("deep")),
        Path::new("/home/u/a.zip/in/b.tar/deep")
    );
    assert_eq!(archives.shown(Path::new("/tmp")), Path::new("/tmp"));
    assert_eq!(archives.mount_at(&outer.at), Some(&outer));
    assert_eq!(archives.mount_holding(&inner.at.join("x")), Some(&inner));
}

#[test]
fn a_mount_is_unused_once_nothing_is_in_it_and_nested_ones_go_first() {
    let mut archives = archives();
    let outer = archives.plan(Path::new("/home/u/a.zip"));
    archives.add(outer.clone());
    let inner = archives.plan(&outer.at.join("b.tar"));
    archives.add(inner.clone());

    let in_inner = vec![inner.at.join("sub")];
    assert!(
        archives.unused(&in_inner, &[]).is_empty(),
        "the outer holds the inner"
    );
    assert_eq!(
        archives.unused(std::slice::from_ref(&outer.at), &[]),
        vec![inner.clone()]
    );
    assert_eq!(
        archives.unused(&[], &[]),
        vec![inner.clone()],
        "inner first"
    );
    assert_eq!(archives.take_all(), vec![inner, outer]);
}

#[test]
fn a_path_through_an_archive_is_split_where_it_goes_in() {
    let dir = crate::scratch::TempDir::new("archives-through");
    std::fs::write(dir.join("a.zip"), "").unwrap();
    let inside = dir.join("a.zip/sub/deep");
    assert_eq!(
        through_archive(&inside),
        Some((dir.join("a.zip"), PathBuf::from("sub/deep")))
    );
    assert_eq!(
        through_archive(&dir.join("a.zip")),
        Some((dir.join("a.zip"), PathBuf::new()))
    );
    assert_eq!(through_archive(&dir), None);
    assert_eq!(nearest_dir(&inside), Some(dir.to_path_buf()));
}

#[test]
fn a_fingerprint_changes_with_what_is_in_the_mount() {
    let dir = crate::scratch::TempDir::new("archives-fingerprint");
    std::fs::create_dir(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/a"), "a").unwrap();
    let before = fingerprint(&dir);
    assert_eq!(fingerprint(&dir), before, "the same, read again");
    std::fs::write(dir.join("sub/a"), "longer").unwrap();
    let written = fingerprint(&dir);
    assert_ne!(written, before, "a file written");
    std::fs::write(dir.join("b"), "").unwrap();
    assert_ne!(fingerprint(&dir), written, "a file made");
}

#[test]
fn unmounting_takes_away_the_backup_it_left_but_not_one_there_before() {
    let dir = crate::scratch::TempDir::new("archives-unmount");
    let root = dir.join("mounts");
    let archives = Archives::new(root, Arc::new(NoMounts));
    let archive = dir.join("a.zip");
    std::fs::write(&archive, "").unwrap();

    let plan = archives.plan(&archive);
    mount(&NoMounts, &plan).unwrap();
    assert!(plan.at.is_dir());
    // The write back leaves one.
    std::fs::write(dir.join("a.zip.orig"), "old").unwrap();
    unmount(&NoMounts, &plan, false).unwrap();
    assert!(!dir.join("a.zip.orig").exists(), "this mount's backup goes");
    assert!(!plan.at.exists());

    std::fs::write(dir.join("a.zip.orig"), "mine").unwrap();
    let plan = archives.plan(&archive);
    mount(&NoMounts, &plan).unwrap();
    unmount(&NoMounts, &plan, false).unwrap();
    assert!(dir.join("a.zip.orig").exists(), "one there before stays");
}

#[test]
fn a_file_with_no_extension_is_told_by_its_first_bytes() {
    let dir = crate::scratch::TempDir::new("archives-kinds");
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let zip = write("bundle", b"PK\x03\x04rest of a zip");
    assert_eq!(kind_of(&zip), Some(Kind::Writable));
    let rar = write("music", b"Rar!\x1A\x07\x01\x00");
    assert_eq!(kind_of(&rar), Some(Kind::ReadOnly));
    let mut tar = vec![0u8; 1024];
    tar[257..262].copy_from_slice(b"ustar");
    assert_eq!(kind_of(&write("backup", &tar)), Some(Kind::Writable));
    let mut iso = vec![0u8; 0x8010];
    iso[0x8001..0x8006].copy_from_slice(b"CD001");
    assert_eq!(kind_of(&write("disc", &iso)), Some(Kind::ReadOnly));

    assert_eq!(kind_of(&write("notes", b"plain text")), None);
    assert_eq!(kind_of(&write("empty", b"")), None);
    assert_eq!(kind_of(&dir), None, "a directory");
    // An extension says what it is, even with a zip inside.
    assert_eq!(kind_of(&write("book.epub", b"PK\x03\x04")), None);
    assert_eq!(
        kind_of(&write("named.zip", b"not a zip")),
        Some(Kind::Writable)
    );
    assert_eq!(kind_of(&write("named.iso", b"")), Some(Kind::ReadOnly));
}

#[test]
fn a_read_only_kind_told_by_content_mounts_read_only() {
    let dir = crate::scratch::TempDir::new("archives-kind-plan");
    std::fs::write(dir.join("music"), b"Rar!\x1A\x07\x01\x00").unwrap();
    std::fs::write(dir.join("bundle"), b"PK\x03\x04").unwrap();
    assert!(archives().plan(&dir.join("music")).read_only);
    assert!(!archives().plan(&dir.join("bundle")).read_only);
}

#[test]
fn a_file_holds_an_archive_whatever_its_extension_says() {
    let dir = crate::scratch::TempDir::new("archives-holds");
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    assert!(holds_archive(&write("book.epub", b"PK\x03\x04")));
    assert!(holds_archive(&write("tool.jar", b"PK\x03\x04")));
    assert!(
        holds_archive(&write("named.zip", b"anything")),
        "by its name"
    );
    assert!(!holds_archive(&write("notes.txt", b"plain text")));
    assert!(!holds_archive(&dir), "a directory");
}

/// A named pipe waits to be opened until something writes to it, and a
/// right click asks this of the file under it on the UI thread.
#[test]
fn a_named_pipe_is_not_opened_to_tell_its_kind() {
    let dir = crate::scratch::TempDir::new("archives-fifo");
    let pipe = dir.join("pipe");
    nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRWXU).unwrap();
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || tell.send((kind_of(&pipe), holds_archive(&pipe))));
    let told = told.recv_timeout(std::time::Duration::from_secs(5));
    assert_eq!(told, Ok((None, false)), "told without waiting");
}
