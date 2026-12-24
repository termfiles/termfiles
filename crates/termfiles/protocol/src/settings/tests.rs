//! The config file read: each section, and what is done with a mistake.

use termfiles_files_protocol::{Arrangement, Columns, Sort, SortKey};
use termfiles_terminal_protocol::CursorShape;

use super::{Scrolling, Settings, Theme, WhenTaken};

/// `text` read as a config file, with the icons the tests name.
fn parse(text: &str) -> (Settings, Vec<String>) {
    Settings::parse(text, crate::test_icons)
}

#[test]
fn an_empty_file_is_the_defaults() {
    assert_eq!(parse(""), (Settings::default(), Vec::new()));
}

#[test]
fn every_section_is_read() {
    let (settings, problems) = parse(
        r##"
        [terminal]
        shell = "/bin/fish"
        cd-up-to-archive-dir = true
        scroll = "rows"
        blocks = false
        output-rows = 12
        trim-prompt = false
        padding = [4, 8.5, 0, 8]

        [font]
        family = "Inter"

        [terminal.font]
        family = "JetBrains Mono"
        size = 14
        line-height = 1.2

        [terminal.cursor]
        shape = "bar"
        blink = 500

        [files]
        opener = "handlr open"
        vim-keys = true
        view = "list"
        show-hidden = true
        columns = ["modified"]

        [files.sort]
        by = "size"
        reverse = true

        [mouse]
        hide-while-typing = false

        [confirm]
        move = true
        delete = false

        [name-taken]
        do = "rename"
        new-name = "{name}_{number}{extension}"

        [bar]
        default-icon = "bot"

        [theme]
        accent = "#123456"
        terminal.background = "#000000"

        [theme.files]
        directory = "#ABCDEF"

        [theme.button.hover]
        background = "#111111"
        text = "#222222"

        [[keymap]]
        keys = "ctrl-shift-x"
        action = "terminal::SelectAll"
        context = "Terminal"
        "##,
    );
    assert_eq!(problems, Vec::<String>::new());
    assert_eq!(settings.terminal.shell.as_deref(), Some("/bin/fish"));
    assert_eq!(settings.font_family.as_deref(), Some("Inter"));
    assert_eq!(settings.terminal.font.family, "JetBrains Mono");
    assert_eq!(settings.terminal.font.size, 14.0);
    assert_eq!(settings.terminal.font.line_height, 1.2);
    assert_eq!(settings.terminal.cursor.shape, CursorShape::Bar);
    assert_eq!(settings.terminal.cursor.blink, 500);
    assert_eq!(settings.terminal.padding, [4.0, 8.5, 0.0, 8.0]);
    assert!(settings.terminal.cd_up_to_archive_dir);
    assert_eq!(settings.terminal.scroll, Scrolling::Rows);
    assert!(!settings.terminal.blocks);
    assert_eq!(settings.terminal.output_rows, 12);
    assert!(!settings.terminal.trim_prompt);
    assert_eq!(settings.files.opener, "handlr open");
    assert!(settings.files.vim_keys);
    assert_eq!(settings.files.view.arrangement, Arrangement::List);
    assert!(settings.files.view.show_hidden);
    assert_eq!(
        settings.files.view.sort,
        Sort {
            key: SortKey::Size,
            reverse: true
        }
    );
    assert_eq!(
        settings.files.view.columns,
        Columns {
            size: false,
            modified: true
        }
    );
    assert!(!settings.mouse.hide_while_typing);
    assert!(settings.confirm.moves && !settings.confirm.delete);
    assert!(!settings.confirm.copy, "a key left out keeps its default");
    assert_eq!(settings.name_taken.then, WhenTaken::Rename);
    assert_eq!(settings.bar.default_icon, "bot");
    assert_eq!(
        settings.name_taken.new_name.apply("a.txt", false, 2),
        "a_2.txt"
    );
    assert_eq!(settings.theme.accent, 0x123456);
    assert_eq!(
        settings.theme.terminal_background, 0x000000,
        "as Zed names it"
    );
    assert_eq!(settings.theme.files_directory, 0xabcdef, "in its own table");
    assert_eq!(
        settings.theme.terminal_foreground,
        Theme::default().terminal_foreground,
        "a color left out keeps its default"
    );
    assert_eq!(settings.theme.button_hover_background, 0x111111);
    assert_eq!(settings.theme.button_hover_text, 0x222222);
    assert_eq!(settings.keymap.len(), 1);
    assert_eq!(settings.keymap[0].action, "terminal::SelectAll");
}

/// The four sides alike are one number, and anything but that or four
/// lengths is a mistake.
#[test]
fn a_padding_is_one_length_or_four() {
    let (settings, problems) = parse("terminal.padding = 8");
    assert_eq!(problems, Vec::<String>::new());
    assert_eq!(settings.terminal.padding, [8.0; 4]);

    for wrong in ["-1", "nan", "\"8\"", "[8, 8]", "[1, 2, 3, -4]", "[]"] {
        let (settings, problems) = parse(&format!("terminal.padding = {wrong}"));
        assert_eq!(settings.terminal.padding, [0.0; 4], "{wrong}");
        assert_eq!(problems.len(), 1, "{wrong}");
        assert!(problems[0].contains("terminal.padding"), "{problems:?}");
    }
}

/// One mistake costs one item: the rest of the file still applies.
#[test]
fn a_mistake_costs_only_its_own_item() {
    let (settings, problems) = parse(
        r##"
        [terminal]
        font.size = "big"
        font.famly = "typo"
        font.family = "Iosevka"
        cursor.shape = "beam"
        cursor.blink = true

        [theme]
        foreground = "#ffffff"

        [theme.terminal]
        background = "black"
        cursor = "#ff0000"

        [[keymap]]
        keys = "ctrl-q"
        action = "workspace::NewTerminal"

        [colours]
        x = 1

        [name-taken]
        do = "overwrite"
        new-name = "{name} copy"

        [bar]
        default-icon = "no-such-icon"
        "##,
    );
    assert_eq!(settings.terminal.font.family, "Iosevka");
    assert_eq!(
        settings.terminal.font.size, 13.0,
        "the bad value kept its default"
    );
    assert_eq!(
        settings.theme.terminal_background,
        Theme::default().terminal_background
    );
    assert_eq!(settings.theme.terminal_cursor, 0xff0000);
    assert!(settings.keymap.is_empty(), "the incomplete row is dropped");

    let mentions = |needle: &str| problems.iter().any(|problem| problem.contains(needle));
    assert!(mentions("terminal.font.size"), "{problems:#?}");
    assert!(mentions("terminal.font.famly"), "{problems:#?}");
    assert!(
        mentions("terminal.cursor.shape") && mentions("underline"),
        "{problems:#?}"
    );
    assert_eq!(
        settings.terminal.cursor.shape,
        CursorShape::Block,
        "the default kept"
    );
    assert!(mentions("theme.terminal.background"), "{problems:#?}");
    assert!(
        mentions("theme.foreground"),
        "a key no theme has: {problems:#?}"
    );
    assert!(mentions("terminal.cursor.blink"), "{problems:#?}");
    assert_eq!(settings.terminal.cursor.blink, 0, "the default kept");
    assert!(mentions("keymap row 1"), "{problems:#?}");
    assert!(mentions("colours"), "{problems:#?}");
    assert!(mentions("name-taken.do"), "{problems:#?}");
    assert!(
        mentions("name-taken.new-name") && mentions("{number}"),
        "{problems:#?}"
    );
    assert!(mentions("bar.default-icon"), "{problems:#?}");
    assert_eq!(settings.bar.default_icon, "app-window", "the default kept");
    assert_eq!(problems.len(), 11, "{problems:#?}");
}

/// A file that is not TOML at all applies nothing, and reports it.
#[test]
fn a_file_that_is_not_toml_is_the_defaults() {
    let (settings, problems) = parse("[terminal.font\nsize = 14");
    assert_eq!(settings, Settings::default());
    assert_eq!(problems.len(), 1);
}

/// A section written twice is not TOML: the whole file is refused, which is
/// why termfiles does not start with it (see `main`).
#[test]
fn a_section_written_twice_is_a_problem() {
    let (settings, problems) = parse(
        "[terminal]\nshell = \"nu\"\n[terminal]\ncd-up-to-archive-dir = true\n\n[files]\nvim-keys = true\n",
    );
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0].contains("duplicate key `terminal`"),
        "{problems:?}"
    );
    assert_eq!(settings, Settings::default(), "none of it applies");
}

#[test]
fn the_panes_shape_is_a_length_of_zero_or_more() {
    let (settings, problems) = parse(
        r##"
        [theme.pane]
        spacing = 0
        radius = -2
        divider = true

        [theme.title]
        hide-alone = true
        new-tab-button = false
        "##,
    );
    assert_eq!(settings.theme.pane_spacing, 0.0, "zero is no space");
    assert!(settings.theme.pane_divider);
    assert!(settings.theme.title_hide_alone);
    assert!(!settings.theme.title_new_tab_button);
    assert_eq!(settings.theme.pane_radius, Theme::default().pane_radius);
    assert!(
        problems.iter().any(|p| p.contains("theme.pane.radius")),
        "{problems:#?}"
    );
}

#[test]
fn layouts_name_the_layout_for_each_way_of_starting() {
    let (settings, problems) = parse(
        r#"
        [layouts.default]
        start = "work"

        [layouts.default.pick]
        any = "picker"
        save = "~/saving.toml"
        multiple-directory = "folders"
        "#,
    );
    assert!(problems.is_empty(), "{problems:?}");
    let layouts = &settings.layouts.default;
    assert_eq!(layouts.start.as_deref(), Some("work"));
    // (multiple, directory, save)
    assert_eq!(
        layouts.pick.for_kind(false, false, true),
        Some(("save", "~/saving.toml"))
    );
    assert_eq!(
        layouts.pick.for_kind(true, true, false),
        Some(("multiple-directory", "folders"))
    );
    assert_eq!(
        layouts.pick.for_kind(true, false, false),
        Some(("any", "picker")),
        "one left out is any's"
    );
    assert_eq!(
        layouts.pick.for_kind(false, true, false),
        Some(("any", "picker"))
    );
    assert_eq!(
        layouts.pick.for_kind(false, false, false),
        Some(("any", "picker"))
    );
    assert_eq!(
        Settings::default()
            .layouts
            .default
            .pick
            .for_kind(false, false, false),
        None
    );

    let (settings, problems) = parse("[layouts.default]\npick.directory = \" \"\nstarts = \"x\"\n");
    assert_eq!(settings.layouts.default.pick.directory, None);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("`layouts.default.pick.directory` is empty")),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|p| p.contains("starts")),
        "{problems:?}"
    );
}

#[test]
fn columns_are_read_with_vim_keys_too() {
    for vim in ["", "vim-keys = true\n"] {
        let (settings, problems) = parse(&format!("[files]\nview = \"columns\"\n{vim}"));
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(settings.files.view.arrangement, Arrangement::Columns);
        assert!(!settings.files.view.preview);
    }
    let (settings, problems) = parse("[files]\npreview-column = true\n");
    assert!(problems.is_empty(), "{problems:?}");
    assert!(settings.files.view.preview);
}

#[test]
fn a_grid_is_read_and_refused_with_vim_keys() {
    let (settings, problems) = parse("[files]\nview = \"grid\"\n");
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(settings.files.view.arrangement, Arrangement::Grid);
    let (settings, problems) = parse("[files]\nview = \"grid\"\nvim-keys = true\n");
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0].contains("`files.view`") && problems[0].contains("`files.vim-keys`"),
        "{problems:?}"
    );
    assert_eq!(settings.files.view.arrangement, Arrangement::List);
}

#[test]
fn an_empty_cursor_is_read_and_refused_with_vim_keys() {
    let (settings, problems) = parse("[files]\nempty-cursor = true\n");
    assert!(problems.is_empty(), "{problems:?}");
    assert!(settings.files.empty_cursor);
    let (settings, problems) = parse("[files]\nempty-cursor = true\nvim-keys = true\n");
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0].contains("`files.empty-cursor`") && problems[0].contains("`files.vim-keys`"),
        "{problems:?}"
    );
    assert!(!settings.files.empty_cursor);
}

#[test]
fn the_terminals_selection_is_read() {
    let (settings, problems) = parse(
        r##"
        [theme.terminal.selection]
        color = "#112233"
        opacity = 1
        radius = 0
        "##,
    );
    assert_eq!(problems, Vec::<String>::new());
    assert_eq!(settings.theme.terminal_selection, 0x112233);
    assert_eq!(settings.theme.terminal_selection_opacity, 1.0);
    assert_eq!(settings.theme.terminal_selection_radius, 0.0);

    for opacity in ["0", "1.5", "-0.1", "\"half\"", "nan"] {
        let text = format!("[theme.terminal.selection]\nopacity = {opacity}");
        let (settings, problems) = parse(&text);
        assert_eq!(settings.theme, Theme::default(), "{opacity}");
        assert_eq!(problems.len(), 1, "{problems:#?}");
        assert!(problems[0].contains("theme.terminal.selection.opacity"));
    }
}

#[test]
fn the_colors_of_commands_may_have_an_alpha() {
    let (settings, problems) = parse(
        r##"
        [theme.terminal.command]
        running = "#11223344"
        failed = "#AABBCC"
        other = "#55667788"
        [theme.terminal.search]
        current = "#12345678"
        "##,
    );
    assert_eq!(problems, Vec::<String>::new());
    let (theme, usual) = (settings.theme, Theme::default());
    assert_eq!(theme.terminal_command_running, 0x11223344);
    assert_eq!(theme.terminal_search_current, 0x12345678);
    assert_eq!(theme.terminal_search_match, usual.terminal_search_match);
    assert_eq!(theme.terminal_command_failed, 0xaabbccff, "opaque");
    assert_eq!(theme.terminal_command_other, Some(0x55667788));
    assert_eq!(
        theme.terminal_command_succeeded,
        usual.terminal_command_succeeded
    );

    for color in ["\"#1122334\"", "\"11223344\"", "\"#1122334g\"", "3"] {
        let text = format!("[theme.terminal.command]\nrunning = {color}");
        let (settings, problems) = parse(&text);
        assert_eq!(settings.theme, usual, "{color}");
        assert_eq!(problems.len(), 1, "{problems:#?}");
        assert!(problems[0].contains("`theme.terminal.command.running`"));
    }
    // No other color has one.
    let (_, problems) = parse("[theme]\naccent = \"#11223344\"");
    assert_eq!(problems.len(), 1, "{problems:#?}");
}

#[test]
fn places_are_paths_or_tables() {
    let (settings, problems) = parse(
        r#"
        [places]
        dirs = ["~", { path = "~/src", name = "Code", icon = "folder" }, { path = "/srv" }]
        "#,
    );
    assert_eq!(problems, Vec::<String>::new());
    let dirs = settings.places.dirs.expect("dirs");
    let paths: Vec<&str> = dirs.iter().map(|place| place.path.as_str()).collect();
    assert_eq!(paths, ["~", "~/src", "/srv"]);
    assert_eq!(dirs[1].name.as_deref(), Some("Code"));
    assert_eq!(dirs[1].icon.as_deref(), Some("folder"));
    assert_eq!((dirs[2].name.as_ref(), dirs[2].icon.as_ref()), (None, None));
    assert_eq!(parse("").0.places.dirs, None, "the usual ones");
    assert_eq!(parse("[places]\ndirs = []").0.places.dirs, Some(Vec::new()));
}

#[test]
fn a_mistaken_place_is_refused_by_its_key() {
    let (settings, problems) = parse(
        r#"
        [places]
        dirs = ["", 3, { name = "x" }, { path = "/a", icon = "nope" }, { path = "/b", colour = 1 }, "/kept"]
        "#,
    );
    let at = |key: &str| problems.iter().any(|problem| problem.contains(key));
    for key in [
        "`places.dirs[0]`",
        "`places.dirs[1]`",
        "`places.dirs[2]` has no `path`",
        "`places.dirs[3].icon`",
        "`places.dirs[4].colour`",
    ] {
        assert!(at(key), "{key}: {problems:#?}");
    }
    assert_eq!(problems.len(), 5, "{problems:#?}");
    let kept: Vec<String> = settings
        .places
        .dirs
        .unwrap()
        .into_iter()
        .map(|place| place.path)
        .collect();
    assert_eq!(kept, ["/kept"]);
    assert!(parse("[places]\ndirs = \"~\"").1[0].contains("`places.dirs`"));
}
