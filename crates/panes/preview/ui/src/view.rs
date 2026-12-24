//! Drawing a preview: a header naming the path and what it is, and below
//! it what it holds.

use std::path::Path;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Entity, IntoElement, ObjectFit, SharedString, Window, div, img, px, rgb, svg,
};
use gpui_kit::component::text::TextView;
use termfiles_files_ui::{format_size, home_relative};
use termfiles_preview_protocol::{Content, ENTRY_LIMIT, TEXT_LIMIT};

use crate::media;
use crate::pages;
use crate::pane::PreviewPane;

/// A preview's colors, as `0xRRGGBB`.
#[derive(Clone, Copy, Debug)]
pub struct PreviewStyle {
    /// What is said and listed.
    pub text: u32,
    /// The header's folder and kind, and what is said in place of content.
    pub muted: u32,
    /// A folder's icon among a folder's entries. The icons are the
    /// application's assets, `icons/folder.svg` and `icons/file.svg`.
    pub accent: u32,
}

/// A preview drawn: its header and what it holds, filling the space given.
/// The application frames it (focus, drops, background).
#[derive(IntoElement)]
pub struct PreviewView {
    pane: Entity<PreviewPane>,
    style: PreviewStyle,
}

impl PreviewView {
    pub fn new(pane: Entity<PreviewPane>, style: PreviewStyle) -> Self {
        Self { pane, style }
    }
}

impl RenderOnce for PreviewView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.pane.entity_id();
        let PreviewStyle { text, muted, .. } = self.style;
        let pane = self.pane.read(cx);
        let shown = pane.shown().map(|path| (path, pane.content()));
        let inner = match shown {
            None => said(
                "Drop a file here, or feed this pane the entry under a file pane's cursor \
                 (Feed ▸ Entry Under Cursor To… on the file pane)",
                muted,
            ),
            Some((path, None)) => div()
                .flex()
                .flex_col()
                .size_full()
                .child(header(path, None, muted))
                .child(said("Reading…", muted))
                .into_any_element(),
            Some((path, Some(content))) => div()
                .flex()
                .flex_col()
                .size_full()
                .child(header(path, Some(content), muted))
                .child(
                    div()
                        .debug_selector(move || format!("preview-body {id:?}"))
                        .flex_1()
                        .min_h_0()
                        .child(body(&self.pane, path, content, self.style, cx)),
                )
                .into_any_element(),
        };
        div().size_full().text_color(rgb(text)).child(inner)
    }
}

/// A line saying something in place of what is shown.
fn said(what: &'static str, muted: u32) -> AnyElement {
    div()
        .p(px(8.0))
        .text_color(rgb(muted))
        .child(what)
        .into_any_element()
}

/// The path's name and folder, and what kind of thing it is.
fn header(path: &Path, content: Option<&Content>, muted: u32) -> impl IntoElement + use<> {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned();
    let folder = path.parent().map(home_relative).unwrap_or_default();
    let kind = content.map(|content| match content {
        Content::Folder { entries, .. } => count(entries.len(), "entry", "entries"),
        Content::Archive { entries, .. } => {
            format!("archive, {}", count(entries.len(), "entry", "entries"))
        }
        Content::Image => "image".to_string(),
        Content::Pdf(pdf) => format!("PDF, {}", count(pdf.pages, "page", "pages")),
        Content::Media(media) => match media.size {
            Some((width, height)) => format!("video, {width} × {height}"),
            None => "sound".to_string(),
        },
        Content::Markdown { .. } => "Markdown".to_string(),
        Content::Text { language, .. } => language.unwrap_or("text").to_string(),
        Content::Other { kind, size } => format!("{kind}, {}", format_size(*size)),
        Content::Unreadable(_) => "unreadable".to_string(),
    });
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .px(px(8.0))
        .py(px(4.0))
        .child(div().flex_none().child(name))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(rgb(muted))
                .child(folder),
        )
        .children(kind.map(|kind| {
            div()
                .flex_none()
                .text_xs()
                .text_color(rgb(muted))
                .debug_selector(|| "preview-kind".to_string())
                .child(kind)
        }))
}

/// "1 entry", "3 entries".
fn count(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

/// What is shown of `content`, filling the pane below the header.
fn body(
    pane: &Entity<PreviewPane>,
    path: &Path,
    content: &Content,
    style: PreviewStyle,
    cx: &App,
) -> AnyElement {
    let PreviewStyle { muted, accent, .. } = style;
    let id = pane.entity_id();
    let scroll = |name: &'static str| {
        div()
            .id((name, id))
            .size_full()
            .overflow_y_scroll()
            .px(px(8.0))
            .pb(px(8.0))
    };
    let note = |text: String| {
        div()
            .pt(px(6.0))
            .text_xs()
            .text_color(rgb(muted))
            .child(text)
    };
    match content {
        Content::Folder { entries, cut } => scroll("preview-folder")
            .children(entries.iter().map(|(name, is_dir)| {
                let icon = if *is_dir { "folder" } else { "file" };
                let tint = if *is_dir { accent } else { muted };
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        svg()
                            .path(format!("icons/{icon}.svg"))
                            .size(px(14.0))
                            .flex_none()
                            .text_color(rgb(tint)),
                    )
                    .child(div().truncate().child(name.clone()))
            }))
            .children(cut.then(|| note(format!("Only the first {ENTRY_LIMIT} are listed."))))
            .into_any_element(),
        Content::Archive { entries, cut } => scroll("preview-archive")
            .children(
                entries
                    .iter()
                    .map(|entry| div().truncate().child(entry.clone())),
            )
            .children(cut.then(|| note(format!("Only the first {ENTRY_LIMIT} are listed."))))
            .into_any_element(),
        Content::Image => div()
            .size_full()
            .p(px(8.0))
            .child(
                img(path.to_path_buf())
                    .object_fit(ObjectFit::Contain)
                    .size_full(),
            )
            .into_any_element(),
        Content::Pdf(pdf) => match pane.read(cx).pages() {
            Some(pages) => pages::view(pane.clone(), pages, pdf, muted),
            None => said("Drawing…", muted),
        },
        Content::Media(shown) => match pane.read(cx).media_shown() {
            Some(media) => media::view(pane.clone(), media, shown, style),
            None => said("Reading…", muted),
        },
        Content::Markdown { text, cut } => scroll("preview-markdown")
            .child(
                TextView::markdown(
                    SharedString::from(format!("preview-md-{id:?}")),
                    text.clone(),
                )
                .selectable(true),
            )
            .children(cut.then(|| note(cut_note())))
            .into_any_element(),
        Content::Text {
            text,
            language,
            cut,
        } => scroll("preview-text")
            .child(
                TextView::markdown(
                    SharedString::from(format!("preview-text-{id:?}")),
                    code_block(text, *language),
                )
                .selectable(true),
            )
            .children(cut.then(|| note(cut_note())))
            .into_any_element(),
        Content::Other { .. } => said("Nothing of it to show here", muted),
        Content::Unreadable(why) => div()
            .p(px(8.0))
            .text_color(rgb(muted))
            .child(why.clone())
            .into_any_element(),
    }
}

/// What a text cut short says.
fn cut_note() -> String {
    format!("Only the first {} KiB is shown.", TEXT_LIMIT / 1024)
}

/// `text` as a Markdown code block to be highlighted as `language`, fenced
/// with more backticks than any run in it, so none of it ends the block.
fn code_block(text: &str, language: Option<&str>) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}{}\n{text}\n{fence}\n", language.unwrap_or("text"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_block_is_fenced_past_any_backticks_in_it() {
        assert_eq!(code_block("x", Some("rust")), "```rust\nx\n```\n");
        assert_eq!(code_block("a ```` b", None), "`````text\na ```` b\n`````\n");
    }
}
