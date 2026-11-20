//! Drawing the file listing.
//!
//! The pane is drawn by a [`RenderOnce`] element that reads its own
//! [`FilesPane`] through the entity it belongs to. That is what lets the painter
//! live here: gpui hands element closures `&App`, not the owning view's
//! `Context`, so a painter needing a `Context` would have to stay in the
//! application.

use gpui::{
    App, AppContext, Entity, ExternalPaths, IntoElement, MouseButton, MouseDownEvent, RenderOnce,
    SharedString, Window, div, prelude::*, px, rgb, uniform_list,
};

use crate::drag::{DragPreview, DraggedFiles, DropHandler, FileDrop, take_drops};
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
///
/// A row drags its file ([`DraggedFiles`]). Files dropped on the listing
/// are handed to [`Self::on_drop`], into the directory row under the
/// pointer or else the directory listed; without a handler, nothing takes
/// a drop.
#[derive(IntoElement)]
pub struct FilesPaneElement {
    pane: Entity<FilesPane>,
    style: FilesStyle,
    on_drop: Option<DropHandler>,
}

impl FilesPaneElement {
    pub fn new(pane: Entity<FilesPane>, style: FilesStyle) -> Self {
        Self {
            pane,
            style,
            on_drop: None,
        }
    }

    /// Call `handler` with files dropped on the listing.
    pub fn on_drop(mut self, handler: impl Fn(FileDrop, &mut Window, &mut App) + 'static) -> Self {
        self.on_drop = Some(std::rc::Rc::new(handler));
        self
    }
}

/// The group the whole listing is, so its header can show a drop on it.
const DROP_GROUP: &str = "files-drop";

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

        let cursor = pane.cursor;
        // The cursor is outlined only where the highlight alone would not
        // show it: with more than its own row selected, or its own row not.
        let outline_cursor =
            pane.selected_entries().len() > 1 || cursor.is_some_and(|ix| !pane.is_selected(ix));
        let picked = pane.clone();
        let rows = self.pane.clone();
        let on_drop = self.on_drop.clone();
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
                        let row = div()
                            .id(("file-row", ix))
                            .debug_selector({
                                let path = entry.path.clone();
                                move || format!("file-row {}", path.display())
                            })
                            .on_drag(
                                DraggedFiles(picked.dragged_from(ix)),
                                move |files, _offset, _window, cx| {
                                    cx.new(|_| DragPreview::new(files, style))
                                },
                            )
                            .external_drag_payload(|files: &DraggedFiles, _window, _cx| {
                                Some(files.external())
                            });
                        // A directory row takes a drop into itself.
                        let row = match &on_drop {
                            Some(handler) if entry.kind.is_dir() => {
                                let selection = style.selection;
                                let highlight =
                                    move |style: gpui::StyleRefinement| style.bg(rgb(selection));
                                take_drops(row, entry.path.clone(), handler)
                                    .drag_over::<DraggedFiles>(move |s, _, _, _| highlight(s))
                                    .drag_over::<ExternalPaths>(move |s, _, _, _| highlight(s))
                            }
                            _ => row,
                        };
                        row.flex()
                            .items_center()
                            .gap_3()
                            .px_3()
                            .h(px(ROW_HEIGHT))
                            .when(picked.is_selected(ix), |this| this.bg(rgb(style.selection)))
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .when(outline_cursor && cursor == Some(ix), |this| {
                                this.border_color(rgb(style.text_muted))
                            })
                            .on_mouse_down(MouseButton::Left, {
                                let rows = rows.clone();
                                move |event: &MouseDownEvent, _window, cx| {
                                    rows.update(cx, |pane, cx| {
                                        pane.press(ix, event.modifiers);
                                        cx.notify();
                                    });
                                }
                            })
                            .on_click(move |event, _window, cx| {
                                rows.update(cx, |pane, cx| {
                                    pane.release(ix, event.modifiers());
                                    cx.notify();
                                });
                            })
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

        let selection = style.selection;
        let listing = div()
            .id("files")
            .group(DROP_GROUP)
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                // The header names the directory a drop on the listing goes
                // into, so it is what lights up for one.
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .h(px(32.0))
                    .border_b_1()
                    .border_color(rgb(style.border))
                    .text_color(rgb(style.text_muted))
                    .debug_selector(|| format!("files-header {}", pane.cwd.display()))
                    .when(self.on_drop.is_some(), |header| {
                        header
                            .group_drag_over::<DraggedFiles>(DROP_GROUP, move |s| {
                                s.bg(rgb(selection))
                            })
                            .group_drag_over::<ExternalPaths>(DROP_GROUP, move |s| {
                                s.bg(rgb(selection))
                            })
                    })
                    .child(SharedString::from(pane.display_path())),
            )
            .child(list);
        match &self.on_drop {
            Some(handler) => take_drops(listing, pane.cwd.clone(), handler).into_any_element(),
            None => listing.into_any_element(),
        }
    }
}
