//! The listing as a list: a row to each entry, its size and time in columns
//! beside its name, under a line naming them.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Div, IntoElement, ListHorizontalSizingBehavior, MouseButton, Pixels,
    SharedString, Window, div, prelude::*, px, rgb, uniform_list,
};
use termfiles_files_protocol::{Columns, Entry, Row, SortKey, State};

use super::entry::{Beside, Entries, marked_name, selector};
use super::{ICON_GAP, ICON_SIZE, INSET, LIST_PADDING, ROW_HEIGHT, SortHandler};
use crate::style::FilesStyle;
use crate::text as fs;
use crate::viewport::{Lines, Viewport};

/// The rows `shown` of `entries`, drawn with `drawing`, and the line naming
/// their columns, over them.
pub(super) fn list(
    drawing: Entries,
    shown: Vec<Row>,
    entries: Arc<[Entry]>,
    viewport: &Viewport,
    on_sort: Option<SortHandler>,
    window: &Window,
) -> (impl IntoElement + use<>, impl IntoElement + use<>) {
    viewport.lay_out(
        Lines {
            across: 1,
            height: px(ROW_HEIGHT),
            margin: px(0.0),
            padding: px(LIST_PADDING),
        },
        drawing.picked.place_of_cursor(),
    );
    let (widths, widest_row) = ColumnWidths::measure(window, &shown, &entries);
    let names = column_names(&drawing.picked, viewport, widths, on_sort, drawing.style);
    let rows = Rows { drawing, widths };
    (names, file_list(rows, shown, entries, widest_row, viewport))
}

/// How wide each column is drawn, the name's at its narrowest.
#[derive(Clone, Copy)]
struct ColumnWidths {
    name: Pixels,
    size: Pixels,
    time: Pixels,
    /// The window's rem, for the room a row's padding and gaps take.
    rem: Pixels,
}

impl ColumnWidths {
    /// The widths for the rows `shown` of `entries`, and the place of the
    /// widest row, which the list takes its width from.
    ///
    /// Every row's size and time take the same width, the widest either can
    /// be in the font they are drawn in, so they line up as a table's columns
    /// whatever the names before them. The name column is never narrower
    /// than the longest name shown, so no name is cut short: a pane narrower
    /// than that scrolls sideways instead. The longest is found by its
    /// characters and only it is measured, which a directory of thousands can
    /// afford.
    fn measure(window: &Window, shown: &[Row], entries: &[Entry]) -> (Self, Option<usize>) {
        let longest = shown
            .iter()
            .enumerate()
            .filter_map(|(place, row)| Some((place, entries.get(row.entry)?.name.as_str())))
            .max_by_key(|(_, name)| name.chars().count());
        let names = window.text_style().font_size.to_pixels(window.rem_size());
        let details = details_size(window.rem_size());
        let widths = Self {
            // The icon before every name, and the gap after it, are the name's.
            name: longest.map_or(px(0.0), |(_, name)| text_width(window, name, names))
                + px(ICON_SIZE + ICON_GAP),
            size: text_width(window, "000.0 M", details),
            time: text_width(window, "0000-00-00 00:00", details),
            rem: window.rem_size(),
        };
        (widths, longest.map(|(place, _)| place))
    }

    /// The width a row's content takes: the columns, the gaps between them,
    /// and the row's padding. `px_3` and `gap_3` are 0.75 rem. A row and the line of column names are both at least this
    /// wide, so each is as wide as what scrolls and the two stay aligned.
    fn natural_width(&self, columns: Columns) -> Pixels {
        let space = self.rem * 0.75;
        let mut width = self.name + space * 2.0;
        if columns.size {
            width += space + self.size;
        }
        if columns.modified {
            width += space + self.time;
        }
        width
    }
}

/// The rows `shown` of `entries`, drawn as `rows` says: a list as wide as
/// its widest row, scrolling sideways in a pane narrower.
fn file_list(
    rows: Rows,
    shown: Vec<Row>,
    entries: Arc<[Entry]>,
    widest_row: Option<usize>,
    viewport: &Viewport,
) -> impl IntoElement + use<> {
    let beside_rows = rows.drawing.press_beside();
    uniform_list(
        "file-list",
        shown.len(),
        move |range: std::ops::Range<usize>, _window: &mut Window, _cx: &mut App| {
            range
                .filter_map(|place| {
                    let row = shown.get(place)?;
                    let selected = |place: Option<usize>| {
                        place
                            .and_then(|place| shown.get(place))
                            .is_some_and(|row| rows.drawing.picked.is_selected(row.entry))
                    };
                    let beside = Beside {
                        above: selected(place.checked_sub(1)),
                        below: selected(place.checked_add(1)),
                    };
                    Some(rows.row(row.entry, entries.get(row.entry)?, &row.marks, beside))
                })
                .collect::<Vec<_>>()
        },
    )
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .with_width_from_item(widest_row)
    // gpui-pre's `track_scroll` borrows the handle rather than taking it.
    .track_scroll(&viewport.scroll)
    .on_mouse_down(MouseButton::Left, beside_rows)
    .flex_1()
    .min_h_0()
    .py(px(LIST_PADDING))
}

/// What every row of a frame is drawn with.
struct Rows {
    drawing: Entries,
    widths: ColumnWidths,
}

impl Rows {
    /// The row of the entry at `ix`, with the characters at `marks` of its
    /// name in bold.
    fn row(
        &self,
        ix: usize,
        entry: &Entry,
        marks: &[usize],
        beside: Beside,
    ) -> impl IntoElement + use<> {
        let columns = self.drawing.picked.view_options().columns;
        // The whole width, so the name takes what the columns leave and they
        // sit at the same x in every row; at least as wide as its content, so
        // in a pane narrower than the longest name the selection reaches the
        // end of what scrolls, not just the pane's width.
        self.drawing
            .holder("file-row", ix, entry, beside, inset_in_row)
            .w_full()
            .min_w(self.widths.natural_width(columns))
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .h(px(ROW_HEIGHT))
            .child(self.name_cell(entry, marks))
            .when(columns.size, |row| row.child(self.size_cell(entry)))
            .when(columns.modified, |row| row.child(self.time_cell(entry)))
    }

    /// The name, with the characters at `marks` in bold: it takes what the
    /// columns leave, and makes room for them, a long one cut in the middle,
    /// keeping its extension. Its icon comes first, in the name's color.
    fn name_cell(&self, entry: &Entry, marks: &[usize]) -> impl IntoElement + use<> {
        let color = self.drawing.style.name_color(entry.kind);
        let name: AnyElement = self.drawing.field(entry).unwrap_or_else(|| {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_middle()
                .child(marked_name(&entry.name, marks))
                .into_any_element()
        });
        div()
            .flex_1()
            .min_w(self.widths.name)
            .flex()
            .items_center()
            .gap(px(ICON_GAP))
            .text_color(rgb(color))
            .child(self.drawing.icon(entry, ICON_SIZE))
            .child(name)
    }

    /// The size, right-aligned; a directory has a dash.
    fn size_cell(&self, entry: &Entry) -> impl IntoElement + use<> {
        let size = if entry.kind.is_dir() {
            String::from("—")
        } else {
            fs::format_size(entry.len)
        };
        div()
            .debug_selector(selector("file-size", &entry.path))
            .flex_none()
            .w(self.widths.size)
            .whitespace_nowrap()
            .flex()
            .justify_end()
            .text_sm()
            .text_color(rgb(self.drawing.style.text_muted))
            .child(SharedString::from(size))
    }

    /// When it was last written to.
    fn time_cell(&self, entry: &Entry) -> impl IntoElement + use<> {
        div()
            .debug_selector(selector("file-time", &entry.path))
            .flex_none()
            .w(self.widths.time)
            .whitespace_nowrap()
            .text_sm()
            .text_color(rgb(self.drawing.style.text_muted))
            .child(SharedString::from(fs::format_time(entry.modified)))
    }
}

/// What covers a row but for the inset at its sides.
fn inset_in_row() -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(INSET))
        .right(px(INSET))
}

/// The line naming the columns over the rows, parted from them by a line as
/// wide as their surfaces, which they scroll away under: laid out as a row
/// is, so each name sits over its column, and moved as far sideways as the
/// list is scrolled. The key sorted by is marked with the way it goes, and a click
/// on a name is handed to `on_sort`.
fn column_names(
    pane: &State,
    viewport: &Viewport,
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
        let handle = &viewport.scroll.0.borrow().base_handle;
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
                cell.hover(move |cell| cell.text_color(rgb(style.text)))
                    .on_click(move |_, window, cx| on_sort(key, window, cx))
            })
    };
    div()
        .flex_none()
        .relative()
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .bottom_0()
                .left(px(INSET))
                .right(px(INSET))
                .h(px(1.0))
                .bg(rgb(style.border)),
        )
        .child(
            // As a row: its padding and gaps.
            div()
                .relative()
                .left(scrolled)
                .w_full()
                .min_w(widths.natural_width(view.columns))
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .h(px(ROW_HEIGHT))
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

/// The size a row's size and time are drawn in, smaller than its name:
/// `text_sm`'s.
fn details_size(rem: Pixels) -> Pixels {
    rem * 0.875
}

/// How wide `text` is drawn at `font_size` in the window's text style now,
/// with a pixel to spare against rounding.
fn text_width(window: &Window, text: &str, font_size: Pixels) -> Pixels {
    let style = window.text_style();
    let line = window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        font_size,
        &[style.to_run(text.len())],
        None,
    );
    line.width + px(1.0)
}
