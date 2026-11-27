//! Drawing the file listing.
//!
//! The pane is drawn by a [`RenderOnce`] element that reads its own
//! [`FilesPane`] through the entity it belongs to. That is what lets the painter
//! live here: gpui hands element closures `&App`, not the owning view's
//! `Context`, so a painter needing a `Context` would have to stay in the
//! application.

use gpui::{
    AnyElement, App, AppContext, Entity, ExternalPaths, FontWeight, HighlightStyle, IntoElement,
    ListHorizontalSizingBehavior, MouseButton, MouseDownEvent, Pixels, RenderOnce, SharedString,
    StyledText, Window, div, prelude::*, px, rgb, uniform_list,
};

use crate::drag::{DragPreview, DraggedFiles, DropHandler, FileDrop, take_drops};
use crate::fs::{self, Entry, Kind};
use crate::listing::{FilesPane, Listing};
use crate::style::FilesStyle;
use crate::view_options::SortKey;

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
/// the characters it matched in bold. Over them each column is named, and
/// a click on a name is handed to [`Self::on_sort`] with its key. The field the filter is typed in is
/// the caller's, drawn under the header ([`Self::filter_field`]).
#[derive(IntoElement)]
pub struct FilesPaneElement {
    pane: Entity<FilesPane>,
    style: FilesStyle,
    on_drop: Option<DropHandler>,
    on_open: Option<OpenHandler>,
    on_sort: Option<SortHandler>,
    filter_field: Option<AnyElement>,
}

/// What a listing calls when a row is double-clicked, with its entry.
type OpenHandler = std::rc::Rc<dyn Fn(&Entry, &mut Window, &mut App)>;

/// What a listing calls when a column's name is clicked, with its key.
type SortHandler = std::rc::Rc<dyn Fn(SortKey, &mut Window, &mut App)>;

impl FilesPaneElement {
    pub fn new(pane: Entity<FilesPane>, style: FilesStyle) -> Self {
        Self {
            pane,
            style,
            on_drop: None,
            on_open: None,
            on_sort: None,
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

    /// Call `handler` with the key of a column whose name is clicked, to
    /// sort by it.
    pub fn on_sort(mut self, handler: impl Fn(SortKey, &mut Window, &mut App) + 'static) -> Self {
        self.on_sort = Some(std::rc::Rc::new(handler));
        self
    }
}

/// The group the whole listing is, so its header can show a drop on it.
const DROP_GROUP: &str = "files-drop";

impl RenderOnce for FilesPaneElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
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

        // Every row's size and time take the same width, the widest either
        // can be in the font they are drawn in, so they line up as a table's
        // columns whatever the names before them. A column the pane leaves
        // out is not drawn, and the name has its room.
        let size_width = text_width(window, "000.0 M");
        let time_width = text_width(window, "0000-00-00 00:00");
        let columns = pane.view_options().columns;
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
        // The name column is never narrower than the longest name shown, so
        // no name is cut short: a pane narrower than that scrolls sideways
        // instead. The longest is found by its characters and only it is
        // measured, which a directory of thousands can afford.
        let longest = shown
            .iter()
            .enumerate()
            .filter_map(|(place, row)| Some((place, entries.get(row.entry)?.name.as_str())))
            .max_by_key(|(_, name)| name.chars().count());
        let name_width = longest.map_or(px(0.0), |(_, name)| text_width(window, name));
        let widest_row = longest.map(|(place, _)| place);
        let column_names = column_names(
            &pane,
            ColumnWidths {
                name: name_width,
                size: size_width,
                time: time_width,
            },
            self.on_sort.clone(),
            style,
        );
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
                        let modified = fs::format_time(entry.modified);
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
                        // The whole width, so the name takes what the columns
                        // leave and they sit at the same x in every row.
                        row.w_full()
                            .flex()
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
                            // The name takes what the columns leave, and gives way
                            // to them: a long one is cut in the middle, keeping its
                            // extension.
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(name_width)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis_middle()
                                    .text_color(rgb(color))
                                    .child(marked_name(&entry.name, marks)),
                            )
                            .when(columns.size, |row| {
                                row.child(
                                    div()
                                        .debug_selector({
                                            let path = entry.path.clone();
                                            move || format!("file-size {}", path.display())
                                        })
                                        .flex_none()
                                        .w(size_width)
                                        .whitespace_nowrap()
                                        .flex()
                                        .justify_end()
                                        .text_color(rgb(style.text_muted))
                                        .child(SharedString::from(size)),
                                )
                            })
                            .when(columns.modified, |row| {
                                row.child(
                                    div()
                                        .debug_selector({
                                            let path = entry.path.clone();
                                            move || format!("file-time {}", path.display())
                                        })
                                        .flex_none()
                                        .w(time_width)
                                        .whitespace_nowrap()
                                        .text_color(rgb(style.text_muted))
                                        .child(SharedString::from(modified)),
                                )
                            })
                    })
                    .collect::<Vec<_>>()
            },
        )
        // As wide as its widest row, scrolling sideways in a pane narrower.
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .with_width_from_item(widest_row)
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
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(SharedString::from(pane.display_path())),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .debug_selector(|| "files-view-state".to_string())
                            .child(SharedString::from(view_state(&pane))),
                    ),
            )
            .children(self.filter_field)
            .child(column_names)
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

/// How wide each column is drawn, the name's at its narrowest.
#[derive(Clone, Copy)]
struct ColumnWidths {
    name: Pixels,
    size: Pixels,
    time: Pixels,
}

/// The line naming the columns over the rows: laid out as a row is, so each
/// name sits over its column, and moved as far sideways as the list is
/// scrolled. The key sorted by is marked with the way it goes, and a click
/// on a name is handed to `on_sort`.
fn column_names(
    pane: &FilesPane,
    widths: ColumnWidths,
    on_sort: Option<SortHandler>,
    style: FilesStyle,
) -> impl IntoElement + use<> {
    let view = pane.view_options();
    let sort = view.sort;
    // As far as the list itself is scrolled. The handle's offset is what the
    // wheel asked for, which the list keeps within its edges only as it is
    // laid out, after this; so it is kept within them here too, by the
    // furthest the list could go when last laid out.
    let scrolled = {
        let handle = &pane.scroll.0.borrow().base_handle;
        let furthest = handle.max_offset().x.max(px(0.0));
        handle.offset().x.clamp(-furthest, px(0.0))
    };
    let name = move |key: SortKey, title: &str| {
        let sorted = sort.key == key;
        let arrow = match (sorted, sort.reverse) {
            (false, _) => "",
            (true, false) => " ↑",
            (true, true) => " ↓",
        };
        let on_sort = on_sort.clone();
        div()
            .id(key.name())
            .debug_selector(move || format!("files-column {}", key.name()))
            .whitespace_nowrap()
            .overflow_hidden()
            .when(sorted, |cell| cell.text_color(rgb(style.text)))
            .child(SharedString::from(format!("{title}{arrow}")))
            .when_some(on_sort, |cell, on_sort| {
                cell.cursor_pointer()
                    .hover(move |cell| cell.text_color(rgb(style.text)))
                    .on_click(move |_, window, cx| on_sort(key, window, cx))
            })
    };
    div()
        .flex_none()
        .overflow_hidden()
        .border_b_1()
        .border_color(rgb(style.border))
        .child(
            // As a row: its padding, gaps and (unseen) border.
            div()
                .relative()
                .left(scrolled)
                .w_full()
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .h(px(ROW_HEIGHT))
                .border_1()
                .border_color(gpui::transparent_black())
                .text_xs()
                .text_color(rgb(style.text_muted))
                .child(name(SortKey::Name, "Name").flex_1().min_w(widths.name))
                .when(view.columns.size, |line| {
                    line.child(
                        name(SortKey::Size, "Size")
                            .flex_none()
                            .w(widths.size)
                            .flex()
                            .justify_end(),
                    )
                })
                .when(view.columns.modified, |line| {
                    line.child(
                        name(SortKey::Modified, "Modified")
                            .flex_none()
                            .w(widths.time),
                    )
                }),
        )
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

/// What the header says of how the rows are shown: the order, and that
/// hidden names are among them when they are (`name ↑`, `size ↓ · hidden`).
fn view_state(pane: &FilesPane) -> String {
    let view = pane.view_options();
    let sort = view.sort;
    let key = sort.key.name();
    let arrow = if sort.reverse { "↓" } else { "↑" };
    if view.show_hidden {
        format!("{key} {arrow} · hidden")
    } else {
        format!("{key} {arrow}")
    }
}

/// How wide `text` is drawn in the window's text style now, with a pixel
/// to spare against rounding.
fn text_width(window: &Window, text: &str) -> Pixels {
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let line = window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        font_size,
        &[style.to_run(text.len())],
        None,
    );
    line.width + px(1.0)
}
