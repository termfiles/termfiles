//! The preview pane: nothing until a file is dropped on it or a file pane
//! feeds it the entry under its cursor, then what that entry holds.

use std::fs;

use super::file_drops::{Scratch, drag, focus_pane};
use super::*;
use gpui::{point, px};
use gpui_kit::base::TextSelection;
use termfiles_preview_protocol::Content;
use termfiles_ui::panels::preview::PreviewPanel;

/// A file pane on `a`, feeding the entry under its cursor to the preview
/// beside it, and a file pane on `b` that feeds nothing.
fn layout(dir: &Scratch) -> String {
    format!(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          {{ tabs = [{{ files = {{ dir = "{a}", feeds = [{{ cursor = ["pv"] }}] }} }}] }},
          {{ tabs = [{{ files = {{ dir = "{b}" }} }}] }},
          {{ tabs = [{{ preview = {{ name = "pv" }} }}] }},
        ]
        "#,
        a = dir.path("a").display(),
        b = dir.path("b").display()
    )
}

pub fn the_preview(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<PreviewPanel> {
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .all_panels(cx)
            .into_iter()
            .find_map(|panel| match panel {
                termfiles_ui::panels::panel::Panel::Preview(preview) => Some(preview),
                _ => None,
            })
            .expect("a preview")
    })
}

/// What the preview shows, once read.
pub fn shown(
    preview: &Entity<PreviewPanel>,
    cx: &mut VisualTestContext,
) -> (Option<PathBuf>, Option<Content>) {
    wait_until("the preview read", cx, |cx| {
        cx.update(|_, cx| {
            let preview = preview.read(cx).pane.read(cx);
            preview.shown().is_none() || preview.content().is_some()
        })
    });
    cx.update(|_, cx| {
        let preview = preview.read(cx).pane.read(cx);
        (
            preview.shown().map(Path::to_path_buf),
            preview.content().cloned(),
        )
    })
}

fn redraw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn it_shows_nothing_until_a_file_reaches_it(cx: &mut TestAppContext) {
    let dir = Scratch::new("preview-empty");
    let (workspace, _, cx) = workspace_from(cx, &layout(&dir));
    cx.update(|window, _| window.activate_window());
    let preview = the_preview(&workspace, cx);
    focus_pane(&workspace, &dir.path("b"), cx);
    redraw(cx);
    assert_eq!(shown(&preview, cx), (None, None), "b feeds it nothing");
}

/// What is read comes in after the path is shown, and the panel draws again
/// for it by itself: it showed "Reading…" until something else (a move of
/// the mouse) drew the window. The other tests draw the window themselves
/// (`redraw`), which hid it.
#[gpui::test]
fn what_is_read_is_drawn_as_it_comes_in(cx: &mut TestAppContext) {
    let dir = Scratch::new("preview-drawn");
    fs::write(dir.path("a/notes.txt"), "some notes").unwrap();
    let (workspace, _, cx) = workspace_from(cx, &layout(&dir));
    let preview = the_preview(&workspace, cx);
    let drawn = std::rc::Rc::new(std::cell::Cell::new(0));
    let _watching = cx.update(|_, cx| {
        let drawn = drawn.clone();
        cx.observe(&preview, move |_, _| drawn.set(drawn.get() + 1))
    });
    cx.update(|_, cx| preview.update(cx, |preview, cx| preview.show(dir.path("a/notes.txt"), cx)));
    let asked = drawn.get();
    let (_, content) = shown(&preview, cx);
    cx.run_until_parked();
    assert!(matches!(content, Some(Content::Text { .. })));
    assert!(drawn.get() > asked, "the panel draws again once it is read");
}

#[gpui::test]
fn it_follows_the_cursor_of_a_file_pane_that_sends_to_it(cx: &mut TestAppContext) {
    let dir = Scratch::new("preview-cursor");
    fs::write(dir.path("a/second.rs"), "fn f() {}\n").unwrap();
    let (workspace, _, cx) = workspace_from(cx, &layout(&dir));
    cx.update(|window, _| window.activate_window());
    let preview = the_preview(&workspace, cx);
    let files = files_on(&workspace, &dir.path("a"), cx);
    cx.update(|_, cx| files.update(cx, |files, cx| files.reload(cx)));
    cx.run_until_parked();

    focus_pane(&workspace, &dir.path("a"), cx);
    redraw(cx);
    assert_eq!(
        shown(&preview, cx),
        (
            Some(dir.path("a/note")),
            Some(Content::Text {
                text: "hi".into(),
                language: None,
                cut: false
            })
        ),
        "gaining focus feeds the entry under the cursor"
    );

    cx.simulate_keystrokes("down");
    redraw(cx);
    let (path, content) = shown(&preview, cx);
    assert_eq!(path, Some(dir.path("a/second.rs")), "the cursor moved on");
    assert!(
        matches!(
            content,
            Some(Content::Text {
                language: Some("rust"),
                ..
            })
        ),
        "{content:?}"
    );
}

/// A click on a row is a move too, and entering a folder is not: the
/// cursor the new listing puts down is not the user's.
#[gpui::test]
fn a_click_is_shown_and_entering_a_folder_is_not(cx: &mut TestAppContext) {
    let dir = Scratch::new("preview-click");
    fs::create_dir(dir.path("a/inner")).unwrap();
    fs::write(dir.path("a/inner/deep"), "").unwrap();
    let (workspace, _, cx) = workspace_from(cx, &layout(&dir));
    cx.update(|window, _| window.activate_window());
    let preview = the_preview(&workspace, cx);
    redraw(cx);

    // Already focused, so the clicks below are told as moves,
    // not by the pane gaining it.
    focus_pane(&workspace, &dir.path("a"), cx);
    redraw(cx);
    assert_eq!(shown(&preview, cx).0, Some(dir.path("a/inner")), "focused");
    let click = |name: &str, cx: &mut VisualTestContext| {
        let row: &'static str = format!("file-row {}", dir.path(name).display()).leak();
        let at = cx.debug_bounds(row).expect("the row").center();
        cx.simulate_click(at, Modifiers::none());
        redraw(cx);
    };
    click("a/note", cx);
    assert_eq!(shown(&preview, cx).0, Some(dir.path("a/note")), "clicked");
    click("a/inner", cx);
    assert_eq!(shown(&preview, cx).0, Some(dir.path("a/inner")), "clicked");

    cx.simulate_keystrokes("enter");
    redraw(cx);
    let files = files_on(&workspace, &dir.path("a/inner"), cx);
    let cursor = cx.update(|_, cx| files.read(cx).cursor_path(cx));
    assert_eq!(cursor, Some(dir.path("a/inner/deep")), "in the folder");
    assert_eq!(
        shown(&preview, cx).0,
        Some(dir.path("a/inner")),
        "the folder's listing put the cursor down, not the user"
    );
}

#[gpui::test]
fn a_file_dropped_on_it_is_shown(cx: &mut TestAppContext) {
    let dir = Scratch::new("preview-drop");
    let (workspace, _, cx) = workspace_from(cx, &layout(&dir));
    let preview = the_preview(&workspace, cx);
    redraw(cx);
    let id = preview.entity_id();
    drag(
        format!("file-row {}", dir.path("b/sub").display()),
        format!("preview {id:?}"),
        Modifiers::none(),
        cx,
    );
    assert_eq!(
        shown(&preview, cx),
        (
            Some(dir.path("b/sub")),
            Some(Content::Folder {
                entries: Vec::new(),
                cut: false
            })
        ),
        "a folder, from a file pane that feeds it nothing"
    );
    assert!(dir.path("b/sub").is_dir(), "dropping on it moves nothing");
}

/// A press and a drag over a text select it, Ctrl+C copies what is
/// selected, and Ctrl+A selects all of it.
#[gpui::test]
fn text_dragged_over_is_selected_and_copied(cx: &mut TestAppContext) {
    let dir = Scratch::new("preview-select");
    fs::write(dir.path("a/lines.txt"), "first line\nsecond line\n").unwrap();
    let (workspace, _, cx) = workspace_from(cx, &layout(&dir));
    cx.update(|window, _| window.activate_window());
    let preview = the_preview(&workspace, cx);
    cx.update(|_, cx| preview.update(cx, |preview, cx| preview.show(dir.path("a/lines.txt"), cx)));
    shown(&preview, cx);
    redraw(cx);

    let id = cx.update(|_, cx| preview.read(cx).pane.entity_id());
    let selector: &'static str = format!("preview-body {id:?}").leak();
    let body = cx.debug_bounds(selector).expect("the preview's body");
    // On the first line, past the code block's padding: a drag that
    // neither starts nor ends on text selects nothing.
    let from = body.origin + point(px(30.0), px(35.0));
    let to = body.bottom_right() - point(px(4.0), px(4.0));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    redraw(cx);
    let selected = cx.update(TextSelection::selected_text);
    assert!(selected.contains("second line"), "{selected:?}");

    cx.simulate_keystrokes("ctrl-c");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    // TextView's own Ctrl+C, the text having taken focus when
    // pressed; it trims what it copies.
    assert_eq!(
        copied.as_deref(),
        Some(selected.trim()),
        "Ctrl+C copies what is selected"
    );

    cx.simulate_keystrokes("ctrl-a");
    let all = cx.update(TextSelection::selected_text);
    assert!(
        all.contains("first line"),
        "Ctrl+A selects all of it: {all:?}"
    );
}

#[test]
fn a_preview_is_kept_in_a_saved_layout() {
    let layout = termfiles_protocol::layout::Layout::parse(
        "version = 1\n[root]\ntabs = [{ preview = { name = \"pv\" } }]",
        termfiles_ui::is_icon,
        home(),
    )
    .expect("a layout");
    let text = termfiles_protocol::layout::replace_root(
        termfiles_protocol::layout::BUILTIN,
        &layout.root,
        termfiles_ui::is_icon,
        home(),
    )
    .unwrap();
    assert!(text.contains("preview = {"), "{text}");
    for (refused, why) in [
        ("dir = \"/\"", "a preview pane is in no directory"),
        ("shell = \"sh\"", "a preview pane is in no directory"),
        (
            "feeds = [{ dir = [\"x\"] }]",
            "a preview pane has no `dir` to feed",
        ),
    ] {
        let err = termfiles_protocol::layout::Layout::parse(
            &format!("version = 1\n[root]\ntabs = [{{ preview = {{ {refused} }} }}]"),
            termfiles_ui::is_icon,
            home(),
        )
        .expect_err("refused");
        assert!(err.contains(why), "{err}");
    }
}

/// A layout whose `args` take two paths, each shown by a preview of its
/// own: `termfiles -l <layout> <path1> <path2>`. A save names them as the
/// layout did, not as the paths given.
#[gpui::test]
fn each_preview_shows_the_command_line_path_it_names(cx: &mut TestAppContext) {
    let dir = Scratch::new("preview-args");
    let text = r#"
        version = 1
        args = ["path", "path"]
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ preview = { path = "$args.0" } }] },
          { tabs = [{ preview = { path = "$args.1" } }] },
        ]
    "#;
    let layout =
        termfiles_protocol::layout::Layout::parse(text, termfiles_ui::is_icon, home()).unwrap();
    let given = vec![dir.path("a/note"), dir.path("b/sub")];
    let (workspace, _, cx) = workspace_given(cx, layout, given);
    let previews: Vec<Entity<PreviewPanel>> = cx.update(|_, cx| {
        workspace
            .read(cx)
            .all_panels(cx)
            .into_iter()
            .filter_map(|panel| match panel {
                termfiles_ui::panels::panel::Panel::Preview(preview) => Some(preview),
                _ => None,
            })
            .collect()
    });
    assert_eq!(previews.len(), 2);
    let mut shown: Vec<Option<PathBuf>> = previews
        .iter()
        .map(|preview| shown(preview, cx).0)
        .collect();
    shown.sort();
    assert_eq!(shown, [Some(dir.path("a/note")), Some(dir.path("b/sub"))]);

    let root = cx
        .update(|_, cx| workspace.read(cx).layout_root(cx))
        .expect("a root");
    let saved =
        termfiles_protocol::layout::replace_root(text, &root, termfiles_ui::is_icon, home())
            .unwrap();
    assert!(
        saved.contains(r#"path = "$args.0""#) && saved.contains(r#"path = "$args.1""#),
        "{saved}"
    );
}

/// Files: Open in Preview opens a preview pane of its own beside the file
/// pane, showing the file under its cursor, and another each time: the one
/// opened before keeps what it shows.
#[gpui::test]
fn open_in_preview_shows_the_file_in_a_pane_of_its_own_beside(cx: &mut TestAppContext) {
    use termfiles_ui::actions::files::OpenInPreview;

    let dir = Scratch::new("preview-open-in");
    fs::write(dir.path("a/second.rs"), "fn f() {}\n").unwrap();
    let text = format!(
        r#"
        version = 1
        [root]
        tabs = [{{ files = {{ dir = "{a}" }} }}]
        "#,
        a = dir.path("a").display()
    );
    let (workspace, _, cx) = workspace_from(cx, &text);
    cx.update(|window, _| window.activate_window());
    focus_pane(&workspace, &dir.path("a"), cx);

    cx.dispatch_action(OpenInPreview);
    redraw(cx);
    let preview = the_preview(&workspace, cx);
    assert_eq!(
        shown(&preview, cx).0,
        Some(dir.path("a/note")),
        "the file under the cursor"
    );
    assert_eq!(
        group_panels(&workspace, cx).len(),
        2,
        "split off beside the file pane, not a tab over it"
    );

    focus_pane(&workspace, &dir.path("a"), cx);
    cx.simulate_keystrokes("down");
    cx.dispatch_action(OpenInPreview);
    redraw(cx);
    let previews: Vec<_> = cx.update(|_, cx| {
        workspace
            .read(cx)
            .all_panels(cx)
            .into_iter()
            .filter_map(|panel| match panel {
                termfiles_ui::panels::panel::Panel::Preview(preview) => Some(preview),
                _ => None,
            })
            .collect()
    });
    assert_eq!(previews.len(), 2, "a new pane each time");
    let shown_now: Vec<_> = previews
        .iter()
        .map(|preview| shown(preview, cx).0)
        .collect();
    assert!(
        shown_now.contains(&Some(dir.path("a/note")))
            && shown_now.contains(&Some(dir.path("a/second.rs"))),
        "{shown_now:?}"
    );
}

/// A PDF of `count` pages, each a square with nothing on it. It has no
/// cross-reference table, without which its objects are searched for.
fn a_pdf(count: usize) -> String {
    let kids: String = (0..count).map(|n| format!("{} 0 R ", 3 + n)).collect();
    let page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>";
    let pages: String = (0..count)
        .map(|n| format!("{} 0 obj\n{page}\nendobj\n", 3 + n))
        .collect();
    format!(
        "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
         2 0 obj\n<< /Type /Pages /Kids [{kids}] /Count {count} >>\nendobj\n\
         {pages}trailer\n<< /Root 1 0 R >>\n%%EOF\n"
    )
}

/// Every page of a PDF can be scrolled to. Those in view are drawn, each made
/// a texture once; those far from it are let go of.
#[gpui::test]
fn every_page_of_a_pdf_can_be_scrolled_to(cx: &mut TestAppContext) {
    use std::sync::Arc;

    let dir = Scratch::new("preview-pdf");
    fs::write(dir.path("a/doc.pdf"), a_pdf(30)).unwrap();
    let (workspace, _, cx) = workspace_from(cx, &layout(&dir));
    let preview = the_preview(&workspace, cx);
    let show = |name: &str, cx: &mut VisualTestContext| {
        let path = dir.path(name);
        cx.update(|_, cx| preview.update(cx, |preview, cx| preview.show(path, cx)));
        shown(&preview, cx);
        redraw(cx);
        redraw(cx);
    };
    let texture = |index: usize, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let pages = preview.read(cx).pane.read(cx).pages().expect("a PDF");
            pages.texture(index).cloned()
        })
    };
    show("a/doc.pdf", cx);

    let body = {
        let id = cx.update(|_, cx| preview.read(cx).pane.entity_id());
        let name: &'static str = format!("preview-body {id:?}").leak();
        cx.debug_bounds(name).expect("the preview drawn")
    };
    let page = cx.debug_bounds("preview-strip 0").expect("the first page");
    assert_eq!(page.size.width, body.size.width - px(16.0), "as wide");
    assert_eq!(page.size.height, page.size.width, "as high as it is wide");
    let first = texture(0, cx).expect("drawn");
    redraw(cx);
    let again = texture(0, cx).expect("still drawn");
    assert!(Arc::ptr_eq(&first, &again), "made a texture once");
    assert!(texture(29, cx).is_none(), "far below");

    cx.simulate_event(gpui::ScrollWheelEvent {
        position: body.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.0), px(-100_000.0))),
        ..Default::default()
    });
    redraw(cx);
    redraw(cx);
    let last = cx.debug_bounds("preview-strip 29").expect("the last page");
    assert!(last.bottom() <= body.bottom(), "{last:?} in {body:?}");
    assert!(texture(29, cx).is_some(), "drawn once in view");
    assert!(texture(0, cx).is_none(), "let go of");
    let in_atlas = cx.update(|window, _| window.has_image_atlas_entry(&first));
    assert!(!in_atlas, "and out of the window's textures");

    fs::write(dir.path("a/other.pdf"), a_pdf(3)).unwrap();
    show("a/other.pdf", cx);
    let top = cx.update(|_, cx| {
        let pages = preview.read(cx).pane.read(cx).pages().expect("a PDF");
        pages.scroll().logical_scroll_top().item_ix
    });
    assert_eq!(top, 0, "another starts from its top");
}

/// A page many screens high is drawn as sharp as any other: in strips, each of
/// as many pixels as it is shown on, one right below the other.
#[gpui::test]
fn a_high_page_of_a_pdf_is_drawn_as_large_as_it_is_shown(cx: &mut TestAppContext) {
    let dir = Scratch::new("preview-high-pdf");
    let high = a_pdf(1).replace("[0 0 100 100]", "[0 0 100 3333]");
    fs::write(dir.path("a/high.pdf"), high).unwrap();
    let (workspace, _, cx) = workspace_from(cx, &layout(&dir));
    let preview = the_preview(&workspace, cx);
    let path = dir.path("a/high.pdf");
    cx.update(|_, cx| preview.update(cx, |preview, cx| preview.show(path, cx)));
    let (_, content) = shown(&preview, cx);
    let Some(Content::Pdf(pdf)) = content else {
        panic!("{content:?}");
    };
    assert_eq!((pdf.pages, pdf.strips.len()), (1, 22));
    redraw(cx);
    redraw(cx);

    let first = cx.debug_bounds("preview-strip 0").expect("the first strip");
    let second = cx.debug_bounds("preview-strip 1").expect("the second");
    assert_eq!(second.top(), first.bottom(), "no space between them");
    let (drawn, scale) = cx.update(|window, cx| {
        let strips = preview.read(cx).pane.read(cx).pages().expect("a PDF");
        let drawn = strips.texture(0).expect("drawn").size(0);
        (drawn, window.scale_factor())
    });
    let pixels = |at: gpui::Pixels| (f32::from(at) * scale).round() as i32;
    assert_eq!(drawn.width.0, pixels(first.right()) - pixels(first.left()));
    assert_eq!(drawn.height.0, pixels(first.size.height));
}

/// A second of red, ten pictures a second, with nothing to be heard, or a song
/// that says what it is called.
fn make_media(path: &Path) {
    let args = match path.extension().and_then(|extension| extension.to_str()) {
        Some("mp3") => vec!["-i", "sine=d=1", "-metadata", "title=A Tone"],
        _ => vec!["-i", "color=red:s=64x32:r=10:d=1", "-c:v", "mpeg4"],
    };
    let ffmpeg = option_env!("TERMFILES_FFMPEG").unwrap_or("ffmpeg");
    let made = std::process::Command::new(ffmpeg)
        .args(["-v", "error", "-f", "lavfi"])
        .args(args)
        .arg(path)
        .status()
        .expect("ffmpeg runs");
    assert!(made.success());
}

/// The sound or video the preview shows, as it is now.
fn media(
    preview: &Entity<PreviewPanel>,
    cx: &mut VisualTestContext,
) -> termfiles_preview_protocol::Media {
    cx.update(|_, cx| {
        let pane = preview.read(cx).pane.read(cx);
        let media = pane.media();
        { media.cloned() }.unwrap_or_else(|| panic!("no media, but {:?}", pane.content()))
    })
}

/// A video shows its first picture, as large as the pane has room for, until it
/// is played; then every other, and it stops at its end. The bar goes anywhere
/// in it.
#[gpui::test]
fn a_video_is_played_by_its_bar_and_by_keys(cx: &mut TestAppContext) {
    use std::time::Duration;

    let dir = Scratch::new("preview-video");
    make_media(&dir.path("a/red.mkv"));
    let (workspace, _, cx) = workspace_from(cx, &layout(&dir));
    cx.update(|window, _| window.activate_window());
    // The file pane feeds it what its cursor is on, first of all.
    redraw(cx);
    let preview = the_preview(&workspace, cx);
    let path = dir.path("a/red.mkv");
    cx.update(|_, cx| preview.update(cx, |preview, cx| preview.show(path, cx)));
    shown(&preview, cx);
    redraw(cx);
    redraw(cx);
    let first = media(&preview, cx);
    assert!(!first.playing, "not until it is asked to");
    assert_eq!((first.size, first.muted), (Some((64, 32)), None));
    let picture = first.picture.expect("its first picture");
    assert_eq!((picture.width, picture.height), (64, 32));

    let click = |what: &'static str, along: f32, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(what).unwrap_or_else(|| panic!("no {what}"));
        let at = point(bounds.left() + bounds.size.width * along, bounds.center().y);
        cx.simulate_click(at, Modifiers::none());
        redraw(cx);
    };
    // Every job is done before this returns, and so all of it is played.
    let started = std::time::Instant::now();
    click("preview-play", 0.5, cx);
    assert!(started.elapsed() >= Duration::from_secs(1));
    let over = media(&preview, cx);
    assert!(!over.playing);
    assert_eq!(over.position, Duration::from_secs(1));

    click("preview-seek", 0.5, cx);
    let half = media(&preview, cx).position;
    assert!(half.abs_diff(Duration::from_millis(500)) < Duration::from_millis(20));
    // Where the bar is let go, not where it was pressed.
    let bar = cx.debug_bounds("preview-seek").unwrap();
    cx.simulate_mouse_down(bar.center(), MouseButton::Left, Modifiers::none());
    let past = point(bar.left() - px(50.0), bar.top() - px(50.0));
    cx.simulate_mouse_move(past, Some(MouseButton::Left), Modifiers::none());
    assert_eq!(
        media(&preview, cx).position,
        half,
        "not while it is dragged"
    );
    cx.simulate_mouse_up(past, MouseButton::Left, Modifiers::none());
    redraw(cx);
    assert_eq!(media(&preview, cx).position, Duration::ZERO);

    // The click gave the pane focus, and so its keys.
    cx.simulate_keystrokes("right");
    redraw(cx);
    assert_eq!(media(&preview, cx).position, Duration::from_secs(1));
    cx.simulate_keystrokes("left");
    redraw(cx);
    assert_eq!(media(&preview, cx).position, Duration::ZERO);
    cx.simulate_keystrokes("space");
    redraw(cx);
    assert_eq!(media(&preview, cx).position, Duration::from_secs(1));
}

/// A pane that shows another file has nothing of the one before to play, but
/// remembers that it was muted.
#[gpui::test]
fn a_sound_stays_muted_from_one_file_to_the_next(cx: &mut TestAppContext) {
    let dir = Scratch::new("preview-sound");
    make_media(&dir.path("a/one.mp3"));
    fs::copy(dir.path("a/one.mp3"), dir.path("a/two.mp3")).unwrap();
    fs::write(dir.path("a/note.txt"), "a note").unwrap();
    let (workspace, _, cx) = workspace_from(cx, &layout(&dir));
    cx.update(|window, _| window.activate_window());
    redraw(cx);
    let preview = the_preview(&workspace, cx);
    let show = |name: &str, cx: &mut VisualTestContext| {
        let path = dir.path(name);
        cx.update(|_, cx| preview.update(cx, |preview, cx| preview.show(path, cx)));
        shown(&preview, cx);
        redraw(cx);
    };
    show("a/one.mp3", cx);
    let one = media(&preview, cx);
    assert_eq!(one.title.as_deref(), Some("A Tone"));
    assert_eq!(
        (one.size, one.pictured, one.muted),
        (None, false, Some(false))
    );
    let mute = cx
        .debug_bounds("preview-mute")
        .expect("a button to mute it");
    cx.simulate_click(mute.center(), Modifiers::none());
    assert_eq!(media(&preview, cx).muted, Some(true));

    show("a/note.txt", cx);
    assert!(cx.debug_bounds("preview-play").is_none(), "nothing to play");
    cx.simulate_keystrokes("space");
    show("a/two.mp3", cx);
    let two = media(&preview, cx);
    assert_eq!((two.muted, two.playing), (Some(true), false));
}
