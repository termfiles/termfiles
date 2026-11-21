//! Drawing the file listing.
//!
//! The pane is drawn by a [`RenderOnce`] element that reads its own
//! [`FilesPane`] through the entity it belongs to. That is what lets the painter
//! live here: gpui hands element closures `&App`, not the owning view's
//! `Context`, so a painter needing a `Context` would have to stay in the
//! application.

use gpui::{
    AnyElement, App, AppContext, Entity, ExternalPaths, FontWeight, HighlightStyle, IntoElement,
    MouseButton, MouseDownEvent, RenderOnce, SharedString, StyledText, Window, div, prelude::*, px,
    rgb, uniform_list,
};

use crate::drag::{DragPreview, DraggedFiles, DropHandler, FileDrop, take_drops};
use crate::fs::{self, Entry, Kind};
use crate::listing::{FilesPane, Listing};
use crate::style::FilesStyle;

/// Row height, shared so the list and any click mapping cannot disagree.
pub(crate) const ROW_HEIGHT: f32 = 24.0;

/// The file pane, ready to place in an element tree.
///
/// Selection is the pane's own business, so clicking a row updates the pane
/// directly. Focus is the caller's: wrap this in an element that tracks the
/// focus handle and the click will arrive there too.
///
/// A double-clicked row is handed to [`Self::on_open`].
///
/// A row drags its file ([`DraggedFiles`]). Files dropped on the listing
/// are handed to [`Self::on_drop`], into the directory row under the
/// pointer or else the directory listed; without a handler, nothing takes
/// a drop.
///
/// The rows drawn are those the pane's filter shows, in its order, with
/// the characters it matched in bold. The field the filter is typed in is
/// the caller's, drawn under the header ([`Self::filter_field`]).
#[derive(IntoElement)]
pub struct FilesPaneElement {
    pane: Entity<FilesPane>,
    style: FilesStyle,
    on_drop: Option<DropHandler>,
    on_open: Option<OpenHandler>,
    filter_field: Option<AnyElement>,
}

/// What a listing calls when a row is double-clicked, with its entry.
type OpenHandler = std::rc::Rc<dyn Fn(&Entry, &mut Window, &mut App)>;

impl FilesPaneElement {
    pub fn new(pane: Entity<FilesPane>, style: FilesStyle) -> Self {
        Self {
            pane,
            style,
            on_drop: None,
            on_open: None,
            filter_field: None,
        }
    }

    /// Draw `field` under the header, for typing the filter in.
    pub fn filter_field(mut self, field: impl IntoElement) -> Self {
        self.filter_field = Some(field.into_any_element());
        self
    }

    /// Call `handler` with files dropped on the listing.
    pub fn on_drop(mut self, handler: impl Fn(FileDrop, &mut Window, &mut App) + 'static) -> Self {
        self.on_drop = Some(std::rc::Rc::new(handler));
        self
    }

    /// Call `handler` with the entry of a row double-clicked, to open it.
    pub fn on_open(mut self, handler: impl Fn(&Entry, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(std::rc::Rc::new(handler));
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
        let on_open = self.on_open.clone();
        let shown = pane.rows().to_vec();
        let nothing_matched = shown.is_empty() && !pane.filter().is_empty();
        let list = uniform_list(
            "file-list",
            shown.len(),
            move |range: std::ops::Range<usize>, _window: &mut Window, _cx: &mut App| {
                let rows = rows.clone();
                range
                    .filter_map(|place| {
                        let row = shown.get(place)?;
                        Some((row.entry, entries.get(row.entry)?, &row.marks))
                    })
                    .map(|(ix, entry, marks)| {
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
                            .on_mouse_down(MouseButton::Right, {
                                let rows = rows.clone();
                                move |_: &MouseDownEvent, _window, cx| {
                                    rows.update(cx, |pane, cx| {
                                        pane.point_at(ix);
                                        cx.notify();
                                    });
                                }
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
                            .on_click({
                                let (on_open, entry) = (on_open.clone(), entry.clone());
                                move |event, window, cx| {
                                    rows.update(cx, |pane, cx| {
                                        pane.release(ix, event.modifiers());
                                        cx.notify();
                                    });
                                    // The first click of the two picked the row.
                                    if event.click_count() == 2
                                        && let Some(open) = &on_open
                                    {
                                        open(&entry, window, cx);
                                    }
                                }
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(rgb(color))
                                    .child(marked_name(&entry.name, marks)),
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
            .children(self.filter_field)
            .map(|listing| {
                if nothing_matched {
                    listing.child(
                        div()
                            .px_3()
                            .py_2()
                            .text_color(rgb(style.text_muted))
                            .child("No name matches"),
                    )
                } else {
                    listing.child(list)
                }
            });
        match &self.on_drop {
            Some(handler) => take_drops(listing, pane.cwd.clone(), handler).into_any_element(),
            None => listing.into_any_element(),
        }
    }
}

/// `name` with the characters at `marks` (byte offsets) in bold.
fn marked_name(name: &str, marks: &[usize]) -> StyledText {
    let bold = HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        ..Default::default()
    };
    let highlights: Vec<_> = marks
        .iter()
        .filter_map(|&at| {
            let len = name.get(at..)?.chars().next()?.len_utf8();
            Some((at..at + len, bold))
        })
        .collect();
    StyledText::new(SharedString::from(name.to_owned())).with_highlights(highlights)
}
