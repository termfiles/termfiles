use super::{Axis, BUILTIN, FilesView, Group, GroupTab, Layout, Length, Node, Pane, PaneDir, Tab};
use std::path::{Path, PathBuf};
use termfiles_files_protocol::{Arrangement, Columns, SortKey};

/// The home the tests read `~` as, whoever runs them.
const HOME: &str = "/home/tester";

fn home() -> Option<&'static Path> {
    Some(Path::new(HOME))
}

/// `text` read as a layout, with the icons the tests name.
fn read_layout(text: &str) -> Result<Layout, String> {
    Layout::parse(text, crate::test_icons, home())
}

/// The pane `tab` is.
fn pane(tab: &GroupTab) -> &Tab {
    tab.pane().expect("a pane, not a combined tab")
}

fn parse(text: &str) -> Layout {
    read_layout(text).unwrap_or_else(|err| panic!("{err}"))
}

fn error(text: &str) -> String {
    read_layout(text).expect_err("this layout should be refused")
}

#[test]
fn the_builtin_layout_is_a_file_pane_beside_a_terminal() {
    let layout = parse(BUILTIN);
    assert_eq!(layout.app_id, "termfiles");
    let Node::Split { axis, children } = layout.root else {
        panic!("a split at the root");
    };
    assert_eq!(axis, Axis::Horizontal);
    assert_eq!(children.len(), 2);
    assert_eq!(children[0].0, Some(Length::Pixels(360.0)));
    assert!(
        matches!(&children[0].1, Node::Tabs(Group { tabs, .. }) if matches!(tabs[..], [GroupTab::Pane(Tab { pane: Pane::Files { .. }, .. })]))
    );
    assert!(
        matches!(&children[1].1, Node::Tabs(Group { tabs, .. }) if matches!(tabs[..], [GroupTab::Pane(Tab { pane: Pane::Terminal { .. }, .. })]))
    );
}

#[test]
fn every_part_is_read() {
    let layout = parse(
        r#"
        version = 1
        app-id = "termfiles-terminal"
        window = { width = "70%", height = 760 }

        [root]
        split = "vertical"
        children = [
          { size = "25%", tabs = [{ files = { dir = "/tmp" } }] },
          { tabs = [
              { terminal = { dir = "/srv", shell = "/bin/bash" } },
              { terminal = {} },
          ] },
        ]
        "#,
    );
    assert_eq!(layout.app_id, "termfiles-terminal");
    assert_eq!(layout.width, Some(Length::Percent(70.0)));
    assert_eq!(layout.height, Some(Length::Pixels(760.0)));
    let Node::Split { axis, children } = layout.root else {
        panic!("a split at the root");
    };
    assert_eq!(axis, Axis::Vertical);
    assert_eq!(children[0].0, Some(Length::Percent(25.0)));
    assert_eq!(children[1].0, None);
    assert_eq!(
        children[1].1,
        Node::Tabs(Group::of(vec![
            Tab::terminal(PathBuf::from("/srv"), Some("/bin/bash")),
            Tab {
                pane: Pane::Terminal {
                    dir: PaneDir::Default(PathBuf::from(HOME)),
                    shell: None,
                },
                ..Tab::terminal("/", None)
            },
        ]))
    );
}

#[test]
fn a_single_pane_layout_needs_no_split() {
    let layout = parse("version = 1\n[root]\ntabs = [{ terminal = {} }]");
    assert!(matches!(layout.root, Node::Tabs(Group { tabs, .. }) if tabs.len() == 1));
}

/// A group can have a name and be kept, a kept one may start with no
/// tabs, and both are written again when saved.
#[test]
fn a_group_is_named_and_kept() {
    let layout = parse(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { name = "side", keep = true, tabs = [] },
          { name = "main", tabs = [{ terminal = {} }] },
        ]
        "#,
    );
    let Node::Split { children, .. } = &layout.root else {
        panic!("a split");
    };
    let groups: Vec<(Option<&str>, bool, usize)> = children
        .iter()
        .map(|(_, node)| match node {
            Node::Tabs(group) => (group.name.as_deref(), group.keep, group.tabs.len()),
            Node::Split { .. } => panic!("groups"),
        })
        .collect();
    assert_eq!(groups, [(Some("side"), true, 0), (Some("main"), false, 1)]);

    let text = super::replace_root(BUILTIN, &layout.root, crate::test_icons, home()).unwrap();
    assert_eq!(parse(&text).root, layout.root, "saved as:\n{text}");
}

/// A pane's `dir` is where it starts always, its `default-dir` (or home,
/// with neither) where it starts unless termfiles is started on a folder;
/// saved under the key it was read with.
#[test]
fn dir_is_kept_and_default_dir_gives_way_to_a_start_folder() {
    let mut layout = parse(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/usr" } }] },
          { tabs = [{ files = { default-dir = "/usr" } }] },
          { tabs = [{ terminal = {} }] },
        ]
        "#,
    );
    let dirs = |root: &Node| -> Vec<PaneDir> {
        let Node::Split { children, .. } = root else {
            panic!("a split");
        };
        children
            .iter()
            .map(|(_, child)| match child {
                Node::Tabs(group) => match &pane(&group.tabs[0]).pane {
                    Pane::Files { dir, .. } | Pane::Terminal { dir, .. } => dir.clone(),
                    _ => panic!("a pane in a directory"),
                },
                Node::Split { .. } => panic!("a group"),
            })
            .collect()
    };
    assert_eq!(
        dirs(&layout.root),
        [
            PaneDir::Fixed("/usr".into()),
            PaneDir::Default("/usr".into()),
            PaneDir::Default(HOME.into())
        ]
    );
    let text = super::replace_root(BUILTIN, &layout.root, crate::test_icons, home()).unwrap();
    assert!(text.contains("dir = \"/usr\""), "{text}");
    assert!(text.contains("default-dir = \"/usr\""), "{text}");
    assert_eq!(parse(&text).root, layout.root, "saved as:\n{text}");

    layout.root.start_in(std::path::Path::new("/tmp"));
    assert_eq!(
        dirs(&layout.root),
        [
            PaneDir::Fixed("/usr".into()),
            PaneDir::Default("/tmp".into()),
            PaneDir::Default("/tmp".into())
        ],
        "only the `dir` stays"
    );

    let err = read_layout(
        "version = 1\n[root]\ntabs = [{ files = { dir = \"/\", default-dir = \"/\" } }]",
    )
    .expect_err("refused");
    assert!(err.contains("both `dir` and `default-dir`"), "{err}");
    let err = read_layout("version = 1\n[root]\ntabs = [{ log = { default-dir = \"/\" } }]")
        .expect_err("refused");
    assert!(err.contains("default-dir"), "{err}");
}

#[test]
fn only_a_kept_group_starts_empty_and_names_are_one_each() {
    let refused = |root: &str, wanted: &str| {
        let err = read_layout(&format!("version = 1\n[root]\n{root}")).expect_err("refused");
        assert!(err.contains(wanted), "{err}");
    };
    refused(
        "tabs = []",
        "only a group with `keep = true` can start with none",
    );
    refused(
        "split = \"horizontal\"\nkeep = true\nchildren = [{ tabs = [{ files = {} }] }]",
        "`root.keep`: only a tab group can be kept",
    );
    refused(
        "split = \"horizontal\"\nchildren = [{ name = \"a\", tabs = [{ files = {} }] }, { name = \"a\", tabs = [{ files = {} }] }]",
        "`root.children[1].name`: another group is named \"a\"",
    );
    refused(
        "name = \"\"\ntabs = [{ files = {} }]",
        "`root.name` is empty",
    );
    refused(
        "hidden = true\ntabs = [{ files = {} }]",
        "`root.hidden`: a hidden group needs a `name`",
    );
    refused(
        "split = \"horizontal\"\nhidden = true\nchildren = [{ tabs = [{ files = {} }] }]",
        "`root.hidden`: only a tab group can be hidden",
    );
    refused(
        "name = \"a\"\nhide-empty = true\ntabs = [{ files = {} }]",
        "`root.hide-empty`: only a kept group (`keep = true`) is ever empty",
    );
    refused(
        "keep = true\nhide-empty = true\ntabs = []",
        "`root.hide-empty`: the group needs a `name`",
    );
    refused(
        "name = \"my side\"\ntabs = [{ files = {} }]",
        "`root.name`: \"my side\" has to be letters, digits and `_` only",
    );
    refused(
        "name = \"my-side\"\ntabs = [{ files = {} }]",
        "`root.name`: \"my-side\" has to be letters, digits and `_` only",
    );
    refused(
        "icon = \"no-such-icon\"\ntabs = [{ files = {} }]",
        "`root.icon`: \"no-such-icon\" is not one of Lucide's icons",
    );
    refused(
        "split = \"horizontal\"\nicon = \"bot\"\nchildren = [{ tabs = [{ files = {} }] }]",
        "`root.icon`: only a tab group has a button in the bar",
    );
    refused(
        "split = \"horizontal\"\nimmutable = true\nchildren = [{ tabs = [{ files = {} }] }]",
        "`root.immutable`: only a tab group can be immutable",
    );
}

/// A group's `icon` gives it a button in the bar, which can show it again,
/// so a hidden group needs no name then; it is saved as it was read.
#[test]
fn a_group_with_an_icon_can_start_hidden_without_a_name() {
    let layout = parse(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = {} }] },
          { icon = "square-terminal", hidden = true, immutable = true, tabs = [{ terminal = {} }] },
        ]
        "#,
    );
    let Node::Split { children, .. } = &layout.root else {
        panic!("a split");
    };
    let Node::Tabs(group) = &children[1].1 else {
        panic!("a group");
    };
    assert_eq!(group.icon.as_deref(), Some("square-terminal"));
    assert!(group.immutable);
    assert!(group.hidden && group.name.is_none());
    let text = super::replace_root(BUILTIN, &layout.root, crate::test_icons, home()).unwrap();
    assert!(text.contains("icon = \"square-terminal\""), "{text}");
    assert!(text.contains("immutable = true"), "{text}");
    assert_eq!(parse(&text).root, layout.root, "saved as:\n{text}");
}

/// A tab says it is the one its group shows (`shown`), and a group that it
/// takes focus at start (`focus`); saved as they were read, with
/// nothing written for a group showing its first tab.
#[test]
fn a_group_says_which_tab_it_shows_and_one_takes_focus() {
    let layout = parse(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = {} }, { terminal = {} }] },
          { focus = true, tabs = [{ files = {} }, { terminal = { shown = true } }, { files = {} }] },
        ]
        "#,
    );
    let Node::Split { children, .. } = &layout.root else {
        panic!("a split");
    };
    let groups: Vec<&Group> = children
        .iter()
        .map(|(_, node)| match node {
            Node::Tabs(group) => group,
            Node::Split { .. } => panic!("groups"),
        })
        .collect();
    assert_eq!(
        (groups[0].shown, groups[0].focus),
        (0, false),
        "the first, by default"
    );
    assert_eq!((groups[1].shown, groups[1].focus), (1, true));
    let text = super::replace_root(BUILTIN, &layout.root, crate::test_icons, home()).unwrap();
    assert_eq!(text.matches("shown = true").count(), 1, "{text}");
    assert!(text.contains("focus = true"), "{text}");
    assert_eq!(parse(&text).root, layout.root, "saved as:\n{text}");
}

/// A file log tab is `log = {}`, naming it and attaching it as any pane;
/// it is in no directory, so what a directory is for is refused on it.
#[test]
fn a_file_log_tab_is_read_and_saved() {
    let layout = parse(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ terminal = { name = "shell" } }] },
          { tabs = [{ log = {} }, { log = { name = "log", attached-to = ["shell"] } }] },
        ]
        "#,
    );
    let Node::Split { children, .. } = &layout.root else {
        panic!("a split");
    };
    let Node::Tabs(group) = &children[1].1 else {
        panic!("a group");
    };
    assert!(group.tabs.iter().all(|tab| pane(tab).pane == Pane::FileLog));
    assert_eq!(pane(&group.tabs[1]).name.as_deref(), Some("log"));
    let text = super::replace_root(BUILTIN, &layout.root, crate::test_icons, home()).unwrap();
    assert!(text.contains("{ log = {} }"), "{text}");
    assert_eq!(parse(&text).root, layout.root, "saved as:\n{text}");

    let refused = |root: &str, why: &str| {
        let err = error(&format!("version = 1\n[root]\n{root}"));
        assert!(err.contains(why), "{root}: {err}");
    };
    for key in [
        "dir = \"/\"",
        "shell = \"sh\"",
        "link = \"a\"",
        "show-hidden = true",
        "view = \"grid\"",
        "preview-column = true",
    ] {
        let err = error(&format!(
            "version = 1\n[root]\ntabs = [{{ log = {{ {key} }} }}]"
        ));
        assert!(err.starts_with("`root.tabs[0].log."), "{key}: {err}");
    }
    refused(
        "tabs = [{ log = {}, files = {} }]",
        "has both `files` and `log`",
    );
    refused(
        "tabs = [{ files = { feeds = [{ dir = [\"log\"] }] } }, { log = { name = \"log\" } }]",
        "\"log\" is a file log, which takes no `dir` fed; a file pane, a terminal or a preview pane does",
    );
}

#[test]
fn shown_and_focus_mistakes_are_refused() {
    let refused = |root: &str, why: &str| {
        let err = error(&format!("version = 1\n[root]\n{root}"));
        assert!(err.contains(why), "{root}: {err}");
    };
    refused(
        "tabs = [{ files = { shown = true } }, { terminal = { shown = true } }]",
        "`root.tabs[1].terminal.shown`: another tab of the group is shown already",
    );
    refused(
        "split = \"horizontal\"\nchildren = [{ focus = true, tabs = [{ files = {} }] }, { focus = true, tabs = [{ files = {} }] }]",
        "`root.children[1].focus`: another group takes focus at start already",
    );
    refused(
        "split = \"horizontal\"\nfocus = true\nchildren = [{ tabs = [{ files = {} }] }]",
        "`root.focus`: only a tab group takes focus",
    );
    refused(
        "name = \"side\"\nhidden = true\nfocus = true\ntabs = [{ files = {} }]",
        "`root.focus`: a hidden group is not shown to take focus",
    );
    refused(
        "keep = true\nfocus = true\ntabs = []",
        "`root.focus`: the group has no tab to take focus",
    );
}

/// A layout's `[[keymap]]` rows are read as the config file's are, and
/// as strictly as the rest of the layout.
#[test]
fn a_layout_has_keymap_rows() {
    let layout = parse(
        r#"
        version = 1
        [[keymap]]
        keys = "ctrl-alt-t"
        action = "workspace::NewTerminalIn"
        context = "Workspace"
        args = { group = "side" }

        [root]
        name = "side"
        keep = true
        tabs = []
        "#,
    );
    assert_eq!(layout.keymap.len(), 1);
    assert_eq!(layout.keymap[0].action, "workspace::NewTerminalIn");
    let group = layout.keymap[0]
        .args
        .as_ref()
        .and_then(|args| args.get("group"));
    assert_eq!(group.and_then(|group| group.as_str()), Some("side"));

    let err = read_layout(
        "version = 1\n[[keymap]]\nkeys = \"a\"\naction = \"x\"\ncontext = \"y\"\nwhen = 1\n[root]\ntabs = [{ files = {} }]",
    )
    .expect_err("an unknown key in a row");
    assert!(err.contains("when"), "{err}");
}

/// A row can run `actions`, each with its own `args` and `context`, in
/// place of one `action`; it cannot have both, nor `args` of its own.
#[test]
fn a_keymap_row_can_run_steps() {
    let row = |fields: &str| {
        format!(
            "version = 1\n[[keymap]]\nkeys = \"ctrl-alt-t\"\ncontext = \"Workspace\"\n{fields}\n[root]\ntabs = [{{ files = {{}} }}]"
        )
    };
    let layout = parse(&row(r#"actions = [
          { action = "workspace::NewTerminalIn", args = { group = "side" } },
          { action = "workspace::ToggleGroup", args = { group = "side" }, context = "Workspace && side.hidden" },
        ]"#));
    let steps = &layout.keymap[0].steps;
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0].action, "workspace::NewTerminalIn");
    assert_eq!(steps[0].context, None);
    assert_eq!(
        steps[1].context.as_deref(),
        Some("Workspace && side.hidden")
    );

    let refused = |fields: &str, wanted: &str| {
        let err = read_layout(&row(fields)).expect_err("refused");
        assert!(err.contains(wanted), "{err}");
    };
    refused(
        "action = \"workspace::NewTerminal\"\nactions = [{ action = \"workspace::NewFiles\" }]",
        "`keymap[0]` has both `action` and `actions`",
    );
    refused("actions = []", "`keymap[0].actions` is empty");
    refused(
        "actions = [{ action = \"workspace::NewFiles\" }]\nargs = { group = \"a\" }",
        "`keymap[0].args`: a row of `actions` gives each its own `args`",
    );
    refused("", "`keymap[0]` runs nothing");
}

#[test]
fn a_percentage_is_a_share_of_its_whole() {
    assert_eq!(Length::Percent(25.0).resolve(800.0), 200.0);
    assert_eq!(Length::Pixels(120.0).resolve(800.0), 120.0);
}

/// Each mistake is refused, and the message says where it is.
#[test]
fn mistakes_are_refused_with_where_they_are() {
    let cases = [
        (
            "version = 2\n[root]\ntabs = [{ terminal = {} }]",
            "version 2",
        ),
        (
            "version = 1\n[root]\ntabs = [{ terminal = {} }]\ncolour = 1",
            "colour",
        ),
        ("version = 1\n[root]\ntabs = []", "root.tabs"),
        (
            "version = 1\n[root]\nsize = 10\ntabs = [{ terminal = {} }]",
            "root.size",
        ),
        ("version = 1\n[root]\ntabs = [{}]", "root.tabs[0]"),
        (
            "version = 1\n[root]\ntabs = [{ files = {}, terminal = {} }]",
            "root.tabs[0]",
        ),
        (
            "version = 1\n[root]\ntabs = [{ files = { path = \"/\" } }]",
            "path",
        ),
        (
            "version = 1\n[root]\ntabs = [{ terminal = { sort = { by = \"size\" } } }]",
            "root.tabs[0].terminal.sort",
        ),
        (
            "version = 1\n[root]\ntabs = [{ files = { columns = [\"owner\"] } }]",
            "owner",
        ),
        (
            "version = 1\n[root]\nsplit = \"horizontal\"\ntabs = [{ terminal = {} }]",
            "both",
        ),
        (
            "version = 1\n[root]\nsplit = \"horizontal\"",
            "no `children`",
        ),
        (
            "version = 1\n[root]\nsplit = \"sideways\"\nchildren = []",
            "sideways",
        ),
        (
            "version = 1\n[root]\nsplit = \"horizontal\"\nchildren = [{ size = \"60%\", tabs = [{ terminal = {} }] }, { size = \"50%\", tabs = [{ files = {} }] }]",
            "110%",
        ),
        (
            "version = 1\n[root]\nsplit = \"horizontal\"\nchildren = [{ size = \"wide\", tabs = [{ terminal = {} }] }]",
            "root.children[0].size",
        ),
        (
            "version = 1\nwindow = { width = -5 }\n[root]\ntabs = [{ terminal = {} }]",
            "window.width",
        ),
        (
            "version = 1\napp-id = \"\"\n[root]\ntabs = [{ terminal = {} }]",
            "app-id",
        ),
    ];
    for (text, needle) in cases {
        let message = error(text);
        assert!(
            message.contains(needle),
            "for {text:?}, expected the error to mention {needle:?}, got: {message}"
        );
    }
}

// ---- [window.layer-shell] ----

const TERMINAL_ROOT: &str = "[root]\ntabs = [{ terminal = {} }]\n";

#[test]
fn a_layer_shell_window_is_read() {
    use super::{Edge, Keyboard, LayerShell, ShellLayer};

    let layout = parse(&format!(
        r#"
        version = 1
        [window]
        height = "40%"
        [window.layer-shell]
        layer = "overlay"
        anchor = ["top", "left", "right"]
        keyboard = "exclusive"
        margin = [8, 0, 0, 0]
        exclusive-zone = 32
        namespace = "dropdown"
        {TERMINAL_ROOT}"#
    ));
    assert_eq!(layout.height, Some(Length::Percent(40.0)));
    assert_eq!(
        layout.layer_shell,
        Some(LayerShell {
            layer: ShellLayer::Overlay,
            anchor: vec![Edge::Top, Edge::Left, Edge::Right],
            keyboard: Keyboard::Exclusive,
            margin: [8.0, 0.0, 0.0, 0.0],
            exclusive_zone: Some(32.0),
            namespace: Some("dropdown".into()),
        })
    );
}

/// An empty `[window.layer-shell]` is a layer surface with every default.
#[test]
fn layer_shell_fields_have_defaults() {
    use super::{Keyboard, LayerShell, ShellLayer};

    let layout = parse(&format!(
        "version = 1\n[window.layer-shell]\n{TERMINAL_ROOT}"
    ));
    assert_eq!(
        layout.layer_shell,
        Some(LayerShell {
            layer: ShellLayer::Top,
            anchor: Vec::new(),
            keyboard: Keyboard::OnDemand,
            margin: [0.0; 4],
            exclusive_zone: None,
            namespace: None,
        })
    );
    assert_eq!(
        parse(BUILTIN).layer_shell,
        None,
        "an ordinary window by default"
    );
}

#[test]
fn layer_shell_mistakes_are_refused() {
    let cases = [
        ("layer = \"middle\"", "middle"),
        ("anchor = [\"top\", \"top\"]", "twice"),
        ("anchor = [\"up\"]", "up"),
        ("keyboard = \"sometimes\"", "sometimes"),
        ("margin = [1, 2, 3]", "margin"),
        ("exclusive-zone = -2", "exclusive-zone"),
        ("namespace = \" \"", "namespace"),
        ("anchors = [\"top\"]", "anchors"),
    ];
    for (line, needle) in cases {
        let text = format!("version = 1\n[window.layer-shell]\n{line}\n{TERMINAL_ROOT}");
        let message = error(&text);
        assert!(
            message.contains(needle),
            "for {line:?}, expected the error to mention {needle:?}, got: {message}"
        );
    }
}

// ---- saving ----

use super::replace_root;

fn nested_root() -> Node {
    let home = PathBuf::from(HOME);
    Node::Split {
        axis: Axis::Horizontal,
        children: vec![
            (
                Some(Length::Percent(30.5)),
                Node::Tabs(Group::of(vec![Tab::files(home.clone())])),
            ),
            (
                None,
                Node::Split {
                    axis: Axis::Vertical,
                    children: vec![
                        (
                            Some(Length::Pixels(240.0)),
                            Node::Tabs(Group::of(vec![
                                Tab::terminal(home.join("src"), Some("/bin/bash")),
                                Tab::terminal(PathBuf::from("/tmp/a \"quoted\" dir"), None),
                            ])),
                        ),
                        (None, Node::Tabs(Group::of(vec![Tab::files("/")]))),
                    ],
                },
            ),
        ],
    }
}

/// What is saved reads back as the same arrangement.
#[test]
fn a_saved_root_reads_back_the_same() {
    let text = replace_root(BUILTIN, &nested_root(), crate::test_icons, home()).unwrap();
    assert_eq!(parse(&text).root, nested_root(), "saved as:\n{text}");
    assert!(
        text.contains("dir = \"~/src\""),
        "a directory under home is spelled with `~`:\n{text}"
    );
    let single = Node::Tabs(Group::of(vec![Tab::files("/")]));
    assert_eq!(
        parse(&replace_root(BUILTIN, &single, crate::test_icons, home()).unwrap()).root,
        single
    );

    let linked = Node::Tabs(Group::of(vec![
        Tab {
            link: Some("1".into()),
            ..Tab::files("/")
        },
        Tab {
            link: Some("1".into()),
            ..Tab::terminal("/", None)
        },
    ]));
    let text = replace_root(BUILTIN, &linked, crate::test_icons, home()).unwrap();
    assert_eq!(parse(&text).root, linked, "saved as:\n{text}");
}

/// A file pane says how it shows its rows with `[files]`' keys, each
/// left out left to `[files]`; saved, it reads back the same, and only what
/// it says is written.
#[test]
fn a_file_pane_keeps_how_it_shows_its_rows() {
    let layout = parse(
        r#"
        version = 1
        [root]
        tabs = [{ files = { dir = "/", sort = { by = "size" }, columns = ["modified"] } }]
        "#,
    );
    let want = FilesView {
        arrangement: None,
        show_hidden: None,
        sort_by: Some(SortKey::Size),
        sort_reverse: None,
        columns: Some(Columns {
            size: false,
            modified: true,
        }),
        preview: None,
    };
    let Node::Tabs(Group { tabs, .. }) = &layout.root else {
        panic!("one group: {:?}", layout.root);
    };
    assert_eq!(
        pane(&tabs[0]).pane,
        Pane::Files {
            dir: PaneDir::Fixed(PathBuf::from("/")),
            view: want
        }
    );

    let every = Node::Tabs(Group::of(vec![Tab {
        pane: Pane::Files {
            dir: PaneDir::Fixed(PathBuf::from("/")),
            view: FilesView {
                arrangement: Some(Arrangement::Grid),
                show_hidden: Some(true),
                sort_reverse: Some(true),
                columns: Some(Columns {
                    size: false,
                    modified: false,
                }),
                preview: Some(true),
                ..want
            },
        },
        ..Tab::files("/")
    }]));
    let text = replace_root(BUILTIN, &every, crate::test_icons, home()).unwrap();
    assert_eq!(parse(&text).root, every, "saved as:\n{text}");
    assert!(
        text.contains(r#"view = "grid", show-hidden = true, sort = { by = "size", reverse = true }, columns = [], preview-column = true"#),
        "saved as:\n{text}"
    );
    let plain = replace_root(
        BUILTIN,
        &Node::Tabs(Group::of(vec![Tab::files("/")])),
        crate::test_icons,
        home(),
    )
    .unwrap();
    assert!(
        !plain.contains("sort"),
        "nothing said, nothing written:\n{plain}"
    );
}

/// A link name is read on either kind of pane, and has to be on two or
/// more; the error says where the lone one is.
#[test]
fn a_link_joins_two_panes_or_more() {
    let layout = |a: &str, b: &str| {
        format!(
            r#"
            version = 1
            [root]
            split = "horizontal"
            children = [
              {{ tabs = [{{ files = {{ {a} }} }}] }},
              {{ tabs = [{{ terminal = {{ {b} }} }}] }},
            ]
            "#
        )
    };
    let Node::Split { children, .. } = read_layout(&layout(r#"link = "x""#, r#"link = "x""#))
        .unwrap()
        .root
    else {
        panic!("a split");
    };
    let links: Vec<_> = children
        .iter()
        .map(|(_, node)| match node {
            Node::Tabs(Group { tabs, .. }) => pane(&tabs[0]).link.clone(),
            Node::Split { .. } => None,
        })
        .collect();
    assert_eq!(links, [Some("x".to_string()), Some("x".to_string())]);

    let err = read_layout(&layout(r#"link = "x""#, r#"link = "y""#)).unwrap_err();
    assert!(
        err.contains("`root.children[0].tabs[0].files.link`") && err.contains("\"x\""),
        "{err}"
    );
    let err = read_layout(&layout(r#"link = " ""#, "")).unwrap_err();
    assert!(
        err.contains("`root.children[0].tabs[0].files.link` is empty"),
        "{err}"
    );
}

/// `attached-to` and `feeds` name a pane by its `name`: one that is there,
/// not the pane itself, and no two panes share a name. A file pane has no
/// shell. A feed is of `dir` or `cursor`, to panes that take it; the
/// keys it replaced are refused, saying so.
#[test]
fn attachments_and_feeds_name_other_panes() {
    let layout = |a: &str, b: &str| {
        format!(
            r#"
            version = 1
            [root]
            split = "horizontal"
            children = [
              {{ tabs = [{{ files = {{ {a} }} }}] }},
              {{ tabs = [{{ terminal = {{ {b} }} }}] }},
            ]
            "#
        )
    };
    let read = read_layout(&layout(r#"attached-to = ["t"]"#, r#"name = "t""#)).unwrap();
    let Node::Split { children, .. } = read.root else {
        panic!("a split");
    };
    let tabs: Vec<_> = children
        .iter()
        .filter_map(|(_, node)| match node {
            Node::Tabs(Group { tabs, .. }) => Some((
                pane(&tabs[0]).name.clone(),
                pane(&tabs[0]).attached_to.clone(),
            )),
            Node::Split { .. } => None,
        })
        .collect();
    assert_eq!(
        tabs,
        [
            (None, vec!["t".to_string()]),
            (Some("t".to_string()), vec![])
        ]
    );

    let refused = |a: &str, b: &str, wanted: &str| {
        let err = read_layout(&layout(a, b)).expect_err("refused");
        assert!(err.contains(wanted), "{err}");
    };
    refused(
        r#"attached-to = ["x"]"#,
        r#"name = "t""#,
        "`root.children[0].tabs[0].files.attached-to[0]`: no pane is named \"x\"",
    );
    refused(
        r#"name = "t""#,
        r#"name = "t""#,
        "`root.children[1].tabs[0].terminal.name`: another pane is named \"t\"",
    );
    refused(r#"name = "f", attached-to = ["f"]"#, "", "is this pane");
    refused(
        r#"attached-to = [""]"#,
        "",
        "`root.children[0].tabs[0].files.attached-to[0]` is empty",
    );
    refused(
        r#"attached-to-all = ["x"]"#,
        r#"name = "t""#,
        "`root.children[0].tabs[0].files.attached-to-all[0]`: no pane is named \"x\"",
    );
    refused(
        r#"attached-to = ["t"], attached-to-all = ["t"]"#,
        r#"name = "t""#,
        "`root.children[0].tabs[0].files.attached-to-all[0]`: \"t\" is in `attached-to` too",
    );
    refused(r#"shell = "/bin/sh""#, "", "a file pane runs no shell");
    refused(
        r#"feeds = [{ dir = ["x"] }]"#,
        r#"name = "t""#,
        "`root.children[0].tabs[0].files.feeds[0].dir[0]`: no pane is named \"x\"",
    );
    refused(
        r#"feeds = [{ cursor = ["t"] }]"#,
        r#"name = "t""#,
        "\"t\" is a terminal, which takes no `cursor` fed; a preview pane does",
    );
    refused(
        r#"name = "f""#,
        r#"feeds = [{ cursor = ["f"] }]"#,
        "`root.children[1].tabs[0].terminal.feeds[0].cursor`: a terminal has no `cursor` to feed",
    );
    refused(
        r#"feeds = [{ dir = ["t"], cursor = ["t"] }]"#,
        r#"name = "t""#,
        "feeds `dir` or `cursor`, and one of them",
    );
    refused(
        r#"feeds = [{ dir = [] }]"#,
        "",
        "`root.children[0].tabs[0].files.feeds[0].dir` names no pane",
    );
    refused(
        r#"feeds = [{ dir = ["t"], only = "some" }]"#,
        r#"name = "t""#,
        "unknown variant",
    );
    refused(
        r#"sends-to = ["t"]"#,
        r#"name = "t""#,
        "`root.children[0].tabs[0].files.sends-to` is no more: write `feeds = ",
    );
    refused(
        r#"send = "last-focused""#,
        "",
        "`root.children[0].tabs[0].files.send` is no more",
    );

    let read = read_layout(&layout(
        r#"name = "f", feeds = [{ dir = ["t"], only = "last-focused" }]"#,
        r#"name = "t", feeds = [{ dir = ["f"] }]"#,
    ))
    .unwrap();
    let text = replace_root(BUILTIN, &read.root, crate::test_icons, home()).unwrap();
    assert!(
        text.contains(r#"feeds = [{ dir = ["t"], only = "last-focused" }]"#),
        "{text}"
    );
    assert_eq!(read_layout(&text).unwrap().root, read.root, "{text}");

    let root = Node::Tabs(Group::of(vec![
        Tab {
            attached_to: vec!["1".into()],
            ..Tab::files("/")
        },
        Tab {
            name: Some("1".into()),
            ..Tab::terminal("/", None)
        },
        Tab {
            attached_to_all: vec!["1".into()],
            ..Tab::files("/")
        },
    ]));
    let text = super::replace_root(BUILTIN, &root, crate::test_icons, home()).unwrap();
    assert_eq!(parse(&text).root, root, "saved as:\n{text}");
}

/// Only `[root]` is rewritten: the rest of the file, comments included,
/// stays as the user wrote it.
#[test]
fn saving_keeps_the_rest_of_the_file() {
    let base = "# my dropdown\nversion = 1\napp-id = \"drop\" # its own app\n\n[root]\n# old arrangement\ntabs = [{ files = {} }]\n\n[window.layer-shell]\nlayer = \"overlay\"\n";
    let text = replace_root(base, &nested_root(), crate::test_icons, home()).unwrap();
    let layout = parse(&text);
    assert_eq!(layout.app_id, "drop");
    assert!(layout.layer_shell.is_some());
    assert_eq!(layout.root, nested_root());
    assert!(text.starts_with("# my dropdown\n"), "saved as:\n{text}");
    assert!(text.contains("# its own app"), "saved as:\n{text}");
    assert!(!text.contains("old arrangement"), "saved as:\n{text}");
}

#[test]
fn a_chosen_pane_is_written_and_saved_as_chosen() {
    let layout = parse(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { name = "files" } }] },
          { tabs = [{ chosen = {} }] },
        ]
        "#,
    );
    let Node::Split { children, .. } = &layout.root else {
        panic!("a split");
    };
    let Node::Tabs(group) = &children[1].1 else {
        panic!("a group");
    };
    assert_eq!(pane(&group.tabs[0]).pane, Pane::Chosen);
    let text = super::replace_root(BUILTIN, &layout.root, crate::test_icons, home()).unwrap();
    assert!(text.contains("{ chosen = {} }"), "{text}");
    assert_eq!(parse(&text).root, layout.root, "saved as:\n{text}");

    for (root, why) in [
        (
            "tabs = [{ chosen = { dir = \"/\" } }]",
            "a chosen pane is in no directory",
        ),
        (
            "tabs = [{ files = { feeds = [{ dir = [\"c\"] }] } }, { chosen = { name = \"c\" } }]",
            "\"c\" is a chosen pane, which takes no `dir` fed",
        ),
    ] {
        let err = error(&format!("version = 1\n[root]\n{root}"));
        assert!(err.contains(why), "{root}: {err}");
    }
}

/// What each kind of pane feeds and takes, as everything else asks it:
/// directories go between file panes and terminals, and to previews; a
/// cursor goes from a file pane to a preview; a places pane feeds
/// directories and takes nothing; a file log and a chosen pane do neither.
#[test]
fn each_kind_feeds_and_takes_as_its_table_says() {
    use super::{Feed, PaneKind};
    let feeds = |what| -> Vec<PaneKind> {
        PaneKind::ALL
            .into_iter()
            .filter(|kind| kind.feeds(what))
            .collect()
    };
    let takes = |what| -> Vec<PaneKind> {
        PaneKind::ALL
            .into_iter()
            .filter(|kind| kind.takes(what))
            .collect()
    };
    assert_eq!(
        feeds(Feed::Dir),
        [PaneKind::Files, PaneKind::Terminal, PaneKind::Places]
    );
    assert_eq!(feeds(Feed::Cursor), [PaneKind::Files]);
    assert_eq!(
        takes(Feed::Dir),
        [PaneKind::Files, PaneKind::Terminal, PaneKind::Preview]
    );
    assert_eq!(takes(Feed::Cursor), [PaneKind::Preview]);
    assert_eq!(
        PaneKind::takers(Feed::Dir),
        "a file pane, a terminal or a preview pane"
    );
    assert_eq!(PaneKind::takers(Feed::Cursor), "a preview pane");
}

/// A places tab is `places = {}`, in no directory, and feeds the folder
/// clicked in it.
#[test]
fn a_places_tab_is_read_and_saved() {
    let layout = parse(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ places = { feeds = [{ dir = ["files"] }] } }] },
          { tabs = [{ files = { name = "files" } }] },
        ]
        "#,
    );
    let Node::Split { children, .. } = &layout.root else {
        panic!("a split");
    };
    let Node::Tabs(group) = &children[0].1 else {
        panic!("a group");
    };
    assert_eq!(pane(&group.tabs[0]).pane, Pane::Places);
    assert_eq!(pane(&group.tabs[0]).feeds[0].to, ["files"]);
    let text = super::replace_root(BUILTIN, &layout.root, crate::test_icons, home()).unwrap();
    assert!(text.contains("places = {"), "{text}");
    assert_eq!(parse(&text).root, layout.root, "saved as:\n{text}");

    for (root, why) in [
        (
            "tabs = [{ places = { dir = \"/\" } }]",
            "a places pane is in no directory",
        ),
        (
            "tabs = [{ places = { feeds = [{ cursor = [\"p\"] }] } }, { preview = { name = \"p\" } }]",
            "a places pane has no `cursor` to feed",
        ),
        (
            "tabs = [{ files = { feeds = [{ dir = [\"p\"] }] } }, { places = { name = \"p\" } }]",
            "\"p\" is a places pane, which takes no `dir` fed",
        ),
    ] {
        let err = error(&format!("version = 1\n[root]\n{root}"));
        assert!(err.contains(why), "{root}: {err}");
    }
}

/// A tab that holds groups of its own, one of them with several tabs, one of
/// which holds groups again; read, saved, and seen by what goes over a layout.
#[test]
fn a_combined_tab_is_read_and_saved() {
    let mut layout = parse(
        r#"
        version = 1
        [root]
        tabs = [
          { split = "horizontal", children = [
            { size = "15%", tabs = [{ places = { feeds = [{ dir = ["files"] }] } }] },
            { name = "main", tabs = [
              { files = { name = "files" } },
              { shown = true, tabs = [{ terminal = {} }, { log = { shown = true } }] },
            ] },
          ] },
          { files = { dir = "/usr" } },
        ]
        "#,
    );
    let Node::Tabs(group) = &layout.root else {
        panic!("a group");
    };
    let GroupTab::Combined(Node::Split { children, .. }) = &group.tabs[0] else {
        panic!("a combined tab: {:?}", group.tabs[0]);
    };
    assert_eq!(children[0].0, Some(Length::Percent(15.0)));
    let Node::Tabs(main) = &children[1].1 else {
        panic!("a group");
    };
    assert_eq!((main.name.as_deref(), main.shown), (Some("main"), 1));
    assert!(matches!(&main.tabs[1], GroupTab::Combined(Node::Tabs(inner)) if inner.shown == 1));

    let mut places = Vec::new();
    let all = layout.root.each_tab("root", &mut |tab, at| {
        places.push((tab.pane.kind().key(), at.to_string()));
        Ok(())
    });
    all.unwrap();
    let places: Vec<_> = { places.iter() }
        .map(|(kind, at)| (*kind, at.as_str()))
        .collect();
    assert_eq!(
        places,
        [
            ("places", "root.tabs[0].children[0].tabs[0].places"),
            ("files", "root.tabs[0].children[1].tabs[0].files"),
            (
                "terminal",
                "root.tabs[0].children[1].tabs[1].tabs[0].terminal"
            ),
            ("log", "root.tabs[0].children[1].tabs[1].tabs[1].log"),
            ("files", "root.tabs[1].files"),
        ]
    );

    let text = super::replace_root(BUILTIN, &layout.root, crate::test_icons, home()).unwrap();
    assert_eq!(parse(&text).root, layout.root, "saved as:\n{text}");

    layout.root.start_in(Path::new("/srv"));
    let mut dirs = Vec::new();
    layout.root.each_tab_mut(&mut |tab| {
        if let Pane::Files { dir, .. } | Pane::Terminal { dir, .. } = &tab.pane {
            dirs.push(dir.clone());
        }
    });
    assert_eq!(
        dirs,
        [
            PaneDir::Default("/srv".into()),
            PaneDir::Default("/srv".into()),
            PaneDir::Fixed("/usr".into())
        ]
    );
}

#[test]
fn mistakes_in_a_combined_tab_are_refused() {
    for (tabs, why) in [
        (
            r#"{ files = {}, tabs = [{ log = {} }] }"#,
            "`root.tabs[0]` has both `files` and groups of its own",
        ),
        (
            r#"{ files = {}, shown = true }"#,
            "`root.tabs[0].shown`: a pane's `shown` goes with its other keys",
        ),
        (
            r#"{ files = {}, name = "f" }"#,
            "`root.tabs[0].name`: a pane's `name` goes with its other keys",
        ),
        (
            r#"{ files = {}, keep = true }"#,
            "`root.tabs[0].keep`: only a tab group can be kept",
        ),
        (
            r#"{ split = "horizontal" }"#,
            "`root.tabs[0]` has `split` but no `children`",
        ),
        (
            r#"{ size = "50%", tabs = [{ log = {} }] }"#,
            "unknown field `size`",
        ),
        (r#"{ tabs = [] }"#, "`root.tabs[0].tabs` is empty"),
        (
            r#"{ log = { shown = true } }, { shown = true, tabs = [{ log = {} }] }"#,
            "`root.tabs[1].shown`: another tab of the group is shown already",
        ),
        (
            r#"{ name = "a", tabs = [{ log = {} }] }, { name = "a", tabs = [{ log = {} }] }"#,
            "`root.tabs[1].name`: another group is named \"a\" already",
        ),
        (
            r#"{ log = {} }, { focus = true, tabs = [{ files = {} }] }"#,
            "`root.tabs[1].focus`: the tab the group is in is not shown to take focus",
        ),
    ] {
        let err = error(&format!("version = 1\n[root]\ntabs = [{tabs}]"));
        assert!(err.contains(why), "{tabs}: {err}");
    }
}
