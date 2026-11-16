//! Drawing the file listing.
//!
//! The pane is drawn by a [`RenderOnce`] element that reads its own
//! [`FilesPane`] through the entity it belongs to. That is what lets the painter
//! live here: gpui hands element closures `&App`, not the owning view's
//! `Context`, so a painter needing a `Context` would have to stay in the
//! application.

use gpui::{
    App, Entity, IntoElement, MouseButton, MouseDownEvent, RenderOnce, SharedString, Window, div,
    prelude::*, px, rgb, uniform_list,
};

use crate::fs::{self, Kind};
use crate::listing::{FilesPane, Listing};
use crate::style::FilesStyle;

/// Row height, shared so the list and any click mapping cannot disagree.
const ROW_HEIGHT: f32 = 24.0;

/// The file pane, ready to place in an element tree.
///
/// Selection is the pane's own business, so clicking a row updates the pane
/// directly. Focus is the caller's: wrap this in an element that tracks the
/// focus handle and the click will arrive there too.
#[derive(IntoElement)]
pub struct FilesPaneElement {
    pane: Entity<FilesPane>,
    style: FilesStyle,
}

impl FilesPaneElement {
    pub fn new(pane: Entity<FilesPane>, style: FilesStyle) -> Self {
        Self { pane, style }
    }
}

impl RenderOnce for FilesPaneElement {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Draw from a copy; the pane itself stays owned by the caller.
        let pane = self.pane.read(cx).clone();
        let style = self.style;

        let entries = match &pane.listing {
            Listing::Entries(entries) => entries.clone(),
            Listing::Empty => Vec::new(),
            Listing::Error(message) => {
                return div()
                    .id("files-error")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .p_3()
                    .text_color(rgb(style.error))
                    .child(SharedString::from(message.clone()))
                    .into_any_element();
            }
        };

        let selected = pane.selected;
        let rows = self.pane.clone();
        let list = uniform_list(
            "file-list",
            entries.len(),
            move |range: std::ops::Range<usize>, _window: &mut Window, _cx: &mut App| {
                let rows = rows.clone();
                range
                    .filter_map(|ix| entries.get(ix).map(|entry| (ix, entry)))
                    .map(|(ix, entry)| {
                        let color = match entry.kind {
                            Kind::Directory => style.directory,
                            Kind::Executable => style.executable,
                            _ => style.text,
                        };
                        let size = if entry.kind.is_dir() {
                            String::from("—")
                        } else {
                            fs::format_size(entry.len)
                        };
                        let rows = rows.clone();
                        div()
                            .id(("file-row", ix))
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_3()
                            .h(px(ROW_HEIGHT))
                            .when(selected == Some(ix), |this| this.bg(rgb(style.selection)))
                            .on_mouse_down(
                                MouseButton::Left,
                                move |_event: &MouseDownEvent, _window, cx| {
                                    rows.update(cx, |pane, cx| {
                                        pane.selected = Some(ix);
                                        cx.notify();
                                    });
                                },
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(rgb(color))
                                    .child(SharedString::from(entry.name.clone())),
                            )
                            .child(
                                div()
                                    .text_color(rgb(style.text_muted))
                                    .child(SharedString::from(size)),
                            )
                    })
                    .collect::<Vec<_>>()
            },
        )
        // gpui-pre's `track_scroll` borrows the handle rather than taking it.
        .track_scroll(&pane.scroll)
        .h_full();

        div()
            .id("files")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .h(px(32.0))
                    .border_b_1()
                    .border_color(rgb(style.border))
                    .text_color(rgb(style.text_muted))
                    .child(SharedString::from(pane.display_path())),
            )
            .child(list)
            .into_any_element()
    }
}
