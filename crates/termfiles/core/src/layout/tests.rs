//! A layout as files: read by name or path, listed, written; and the
//! command line's paths checked against a layout.

use std::path::PathBuf;

use termfiles_protocol::layout::{BUILTIN, Layout, Node, Pane, PaneDir};

use super::{check_args, list, path_for_name, resolve, write};

/// The home `~` is read as: the one the layout files are read with.
fn home() -> Option<&'static std::path::Path> {
    static HOME: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    HOME.get_or_init(termfiles_files_core::home_dir).as_deref()
}

fn parse(text: &str) -> Layout {
    Layout::parse(text, crate::test_icons, home()).unwrap_or_else(|err| panic!("{err}"))
}

fn scratch_dir(name: &str) -> crate::scratch::TempDir {
    crate::scratch::TempDir::new(&format!("layout-test-{name}"))
}

#[test]
fn a_named_layout_is_read_from_the_directory() {
    let dir = scratch_dir("named");
    std::fs::write(
        dir.join("terminal.toml"),
        "version = 1\napp-id = \"tt\"\n[root]\ntabs = [{ terminal = {} }]",
    )
    .unwrap();
    assert_eq!(
        resolve(Some("terminal"), Some(&dir), crate::test_icons)
            .unwrap()
            .0
            .app_id,
        "tt"
    );
    assert_eq!(list(&dir).unwrap(), vec!["terminal".to_string()]);
}

#[test]
fn a_missing_or_unusable_name_is_an_error() {
    let dir = scratch_dir("missing");
    assert!(
        resolve(Some("nope"), Some(&dir), crate::test_icons)
            .unwrap_err()
            .contains("no layout named")
    );
    assert!(
        resolve(Some(".hidden"), Some(&dir), crate::test_icons)
            .unwrap_err()
            .contains("not a layout name")
    );
}

/// Anything with a `/` in it is a path to a layout file, wherever it is,
/// rather than a name looked up in the layouts directory.
#[test]
fn a_path_is_read_as_a_layout_file() {
    let dir = scratch_dir("path");
    let elsewhere = scratch_dir("path-elsewhere");
    std::fs::write(
        elsewhere.join("mine.toml"),
        "version = 1\napp-id = \"from-path\"\n[root]\ntabs = [{ files = {} }]",
    )
    .unwrap();
    let path = elsewhere.join("mine.toml");
    assert_eq!(
        resolve(Some(path.to_str().unwrap()), Some(&dir), crate::test_icons)
            .unwrap()
            .0
            .app_id,
        "from-path"
    );
    let missing = elsewhere.join("nope.toml");
    assert!(
        resolve(
            Some(missing.to_str().unwrap()),
            Some(&dir),
            crate::test_icons
        )
        .unwrap_err()
        .contains("no layout file at")
    );
}

#[test]
fn with_no_name_default_toml_wins_over_the_builtin() {
    let dir = scratch_dir("default");
    assert_eq!(
        resolve(None, Some(&dir), crate::test_icons).unwrap().0,
        parse(BUILTIN),
        "no default.toml: the built-in layout"
    );
    std::fs::write(
        dir.join("default.toml"),
        "version = 1\napp-id = \"mine\"\n[root]\ntabs = [{ files = {} }]",
    )
    .unwrap();
    assert_eq!(
        resolve(None, Some(&dir), crate::test_icons)
            .unwrap()
            .0
            .app_id,
        "mine"
    );
    std::fs::write(dir.join("default.toml"), "version = 1\n[root]\ntabs = []").unwrap();
    assert!(
        resolve(None, Some(&dir), crate::test_icons).is_err(),
        "a broken default.toml is an error, not a silent fallback"
    );
}

#[test]
fn a_layout_is_saved_by_name_and_replaced_whole() {
    let dir = scratch_dir("save");
    assert!(path_for_name(&dir, "../escape").is_err());
    let path = path_for_name(&dir.join("layouts"), "mine").unwrap();
    write(&path, "version = 1\n[root]\ntabs = [{ files = {} }]\n").unwrap();
    write(
        &path,
        "version = 1\napp-id = \"second\"\n[root]\ntabs = [{ files = {} }]\n",
    )
    .unwrap();
    assert_eq!(
        resolve(Some("mine"), Some(&dir.join("layouts")), crate::test_icons)
            .unwrap()
            .0
            .app_id,
        "second"
    );
    assert_eq!(
        list(&dir.join("layouts")).unwrap(),
        vec!["mine".to_string()]
    );
}

/// With nothing named and no `default.toml`, saving goes to
/// `default.toml`: the file the same command line reads next time.
#[test]
fn the_builtin_layout_saves_to_default_toml() {
    let dir = scratch_dir("builtin-source");
    let (_, source) = resolve(None, Some(&dir), crate::test_icons).unwrap();
    assert_eq!(source.path, Some(dir.join("default.toml")));
    assert_eq!(parse(&source.text), parse(BUILTIN));
}

/// A layout naming its command line's paths: `args` says what each must
/// be, and a `dir`, a `default-dir` or a preview's `path` names one by
/// `"$args.N"`. A save writes the names back, not the paths given.
#[test]
fn args_name_the_command_lines_paths() {
    use termfiles_protocol::layout::{ArgDir, ArgKind, StartPath};
    let text = r#"
        version = 1
        args = ["dir", "file", "path"]
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ terminal = { dir = "$args.0", default-dir = "/tmp" } }] },
          { tabs = [{ files = { default-dir = "$args.0" } }] },
          { tabs = [{ preview = { path = "$args.1" } }, { preview = { path = "$args.2" } }] },
          { tabs = [{ preview = { path = "/etc/hostname" } }] },
        ]
    "#;
    let layout = parse(text);
    assert_eq!(layout.args, [ArgKind::Dir, ArgKind::File, ArgKind::Path]);
    let Node::Split { children, .. } = &layout.root else {
        panic!("a split");
    };
    let first = |ix: usize| match &children[ix].1 {
        Node::Tabs(group) => group.tabs[0].pane().expect("a pane").pane.clone(),
        Node::Split { .. } => panic!("a group"),
    };
    assert_eq!(
        first(0),
        Pane::Terminal {
            dir: PaneDir::Arg(ArgDir {
                arg: 0,
                fixed: true,
                fallback: Some("/tmp".into()),
            }),
            shell: None,
        },
        "with where it starts when the path is not given"
    );
    assert_eq!(
        first(3),
        Pane::Preview {
            path: Some(StartPath::Given("/etc/hostname".into()))
        },
        "a path written out"
    );
    let saved =
        termfiles_protocol::layout::replace_root(text, &layout.root, crate::test_icons, home())
            .unwrap();
    assert!(
        saved.contains(r#"dir = "$args.0", default-dir = "/tmp""#)
            && saved.contains(r#"path = "$args.2""#),
        "{saved}"
    );

    let dir = crate::scratch::TempDir::new("layout-args");
    std::fs::write(dir.join("note"), "").unwrap();
    let given = [dir.to_path_buf(), dir.join("note")];
    check_args(&layout, &given).unwrap();
    let panes: Vec<Pane> = children
        .iter()
        .flat_map(|(_, node)| match node {
            Node::Tabs(group) => group
                .tabs
                .iter()
                .map(|tab| tab.pane().expect("a pane").pane.clone())
                .collect(),
            Node::Split { .. } => Vec::new(),
        })
        .collect();
    let Pane::Terminal { dir: started, .. } = &panes[0] else {
        panic!("a terminal");
    };
    assert_eq!(started.start(&given, home()), *dir, "the path given");
    assert_eq!(
        started.start(&[], home()),
        PathBuf::from("/tmp"),
        "or the default-dir beside"
    );
    let Pane::Preview { path: Some(shown) } = &panes[2] else {
        panic!("a preview");
    };
    assert_eq!(shown.resolve(&given), Some(dir.join("note")));
    let Pane::Preview { path: Some(shown) } = &panes[3] else {
        panic!("a preview");
    };
    assert_eq!(shown.resolve(&given), None, "the third path was not given");
    assert_eq!(parse(text), layout, "the layout itself is left as written");
}

/// What a layout's paths are checked for: each `"$args.N"` names one of
/// `args`, a folder where a folder goes; the command line gives no more of
/// them than `args` names, each of its kind; a `dir` naming one not given
/// has a `default-dir` beside it.
#[test]
fn args_are_checked_in_the_layout_and_on_the_command_line() {
    let layout =
        |args: &str, pane: &str| format!("version = 1\n{args}\n[root]\ntabs = [{{ {pane} }}]");
    let refused = |args: &str, pane: &str, why: &str| {
        let err =
            Layout::parse(&layout(args, pane), crate::test_icons, home()).expect_err("refused");
        assert!(err.contains(why), "{pane}: {err}");
    };
    refused(
        "args = [\"dir\"]",
        "files = { dir = \"$args.1\" }",
        "`root.tabs[0].files.dir` is \"$args.1\", but `args` names 1 path",
    );
    refused(
        "args = [\"file\"]",
        "terminal = { default-dir = \"$args.0\" }",
        "a file, where a folder goes",
    );
    refused(
        "args = [\"dir\"]",
        "files = { dir = \"$args\" }",
        "is written \"$args.N\"",
    );
    refused(
        "args = [\"dir\"]",
        "files = { path = \"/\" }",
        "only a preview pane shows a path",
    );
    refused(
        "args = [\"dir\"]",
        "files = { dir = \"$args.0\", default-dir = \"$args.0\" }",
        "has both `dir` and `default-dir`",
    );
    refused("args = [\"folder\"]", "files = {}", "unknown variant");

    let dir = crate::scratch::TempDir::new("layout-args-check");
    std::fs::write(dir.join("note"), "").unwrap();
    let take = |args: &str, pane: &str, paths: &[std::path::PathBuf]| {
        check_args(
            &Layout::parse(&layout(args, pane), crate::test_icons, home()).unwrap(),
            paths,
        )
    };
    let (folder, note) = (dir.to_path_buf(), dir.join("note"));
    assert!(
        take(
            "args = [\"dir\"]",
            "files = { dir = \"$args.0\" }",
            std::slice::from_ref(&folder)
        )
        .is_ok()
    );
    let err = take(
        "args = [\"dir\"]",
        "files = {}",
        std::slice::from_ref(&note),
    )
    .unwrap_err();
    assert!(err.contains("is not a folder"), "{err}");
    let err = take(
        "args = [\"file\"]",
        "files = {}",
        std::slice::from_ref(&folder),
    )
    .unwrap_err();
    assert!(err.contains("is not a file"), "{err}");
    let err = take(
        "args = [\"path\"]",
        "files = {}",
        &[note.clone(), note.clone()],
    )
    .unwrap_err();
    assert!(err.contains("takes 1 path (path), not 2"), "{err}");
    let err = take("args = [\"dir\"]", "files = { dir = \"$args.0\" }", &[]).unwrap_err();
    assert!(err.contains("no `default-dir` beside it"), "{err}");
    assert!(
        take(
            "args = [\"dir\"]",
            "files = { default-dir = \"$args.0\" }",
            &[]
        )
        .is_ok(),
        "a default-dir not given starts at home"
    );
    let err = take("", "files = {}", &[folder.clone(), folder.clone()]).unwrap_err();
    assert!(
        err.contains("names no `args`, so it takes one path"),
        "{err}"
    );
}
