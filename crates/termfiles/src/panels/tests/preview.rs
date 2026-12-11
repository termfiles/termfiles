//! The preview pane: nothing until a file is dropped on it or a file pane
//! sends it its cursor's entry, then what that file holds.

use std::fs;

use super::file_drops::{Scratch, drag, focus_pane};
use super::*;
use crate::panels::preview::PreviewPanel;
use crate::panels::preview::content::Content;

/// A file pane on `a`, sending its cursor to the preview beside it, and a
/// file pane on `b` that sends to nothing.
fn layout(dir: &Scratch) -> String {
    format!(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          {{ tabs = [{{ files = {{ dir = "{a}", sends-to = ["pv"] }} }}] }},
          {{ tabs = [{{ files = {{ dir = "{b}" }} }}] }},
          {{ tabs = [{{ preview = {{ name = "pv" }} }}] }},
        ]
        "#,
        a = dir.path("a").display(),
        b = dir.path("b").display()
    )
}

fn the_preview(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<PreviewPanel> {
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .all_panels(cx)
            .into_iter()
            .find_map(|panel| match panel {
                crate::panels::panel::Panel::Preview(preview) => Some(preview),
                _ => None,
            })
            .expect("a preview")
    })
}

/// What the preview shows, once read.
fn shown(
    preview: &Entity<PreviewPanel>,
    cx: &mut VisualTestContext,
) -> (Option<PathBuf>, Option<Content>) {
    wait_until("the preview read", cx, |cx| {
        cx.update(|_, cx| {
            let preview = preview.read(cx);
            preview.shown().is_none() || preview.content().is_some()
        })
    });
    cx.update(|_, cx| {
        let preview = preview.read(cx);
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
    assert_eq!(shown(&preview, cx), (None, None), "b sends it nothing");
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
        "gaining the keyboard sends the cursor's entry"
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
        "a folder, from a file pane that sends it nothing"
    );
    assert!(dir.path("b/sub").is_dir(), "dropping on it moves nothing");
}

#[test]
fn a_preview_is_kept_in_a_saved_layout() {
    let layout = crate::layout::Layout::parse(
        "version = 1\n[root]\ntabs = [{ preview = { name = \"pv\" } }]",
    )
    .expect("a layout");
    let text = crate::layout::replace_root(crate::layout::BUILTIN, &layout.root).unwrap();
    assert!(text.contains("preview = {"), "{text}");
    for refused in ["dir = \"/\"", "sends-to = [\"x\"]", "shell = \"sh\""] {
        let err = crate::layout::Layout::parse(&format!(
            "version = 1\n[root]\ntabs = [{{ preview = {{ {refused} }} }}]"
        ))
        .expect_err("refused");
        assert!(err.contains("a preview pane is in no directory"), "{err}");
    }
}
