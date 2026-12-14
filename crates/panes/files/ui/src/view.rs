//! Drawing the file listing.
//!
//! The pane is drawn by a [`RenderOnce`] element that reads its own
//! [`FilesPane`] through the entity it belongs to. That is what lets the painter
//! live here: gpui hands element closures `&App`, not the owning view's
//! `Context`, so a painter needing a `Context` would have to stay in the
//! application.

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, AppContext, Div, Entity, ExternalPaths, FontWeight, HighlightStyle,
    IntoElement, ListHorizontalSizingBehavior, MouseButton, MouseDownEvent, Pixels, Point,
    RenderOnce, SharedString, Stateful, StyledText, UniformListScrollHandle, Window, div,
    prelude::*, px, rgb, svg, uniform_list,
};

use std::sync::Arc;

use termfiles_files_protocol::{Columns, Command, Entry, Held, Listing, Row, SortKey, State};

use crate::drag::{DragPreview, DraggedFiles, DropHandler, FileDrop, take_drops};
use crate::icon::icon_path;
use crate::pane::FilesPane;
use crate::style::FilesStyle;
use crate::text as fs;

/// Row height, shared so the list and any click mapping cannot disagree. The
/// header and the line of column names are as tall.
pub(crate) const ROW_HEIGHT: f32 = 28.0;

/// The room left at each side of what is drawn raised (the header, the field
/// under it, a row's surface), so it stops short of the pane's edges, and
/// between one of them and the next.
const INSET: f32 = 6.0;

/// The room above the first row and below the last, within what scrolls.
pub(crate) const LIST_PADDING: f32 = 4.0;

/// The corners of what is drawn raised, the same for each.
pub(crate) const RADIUS: f32 = 8.0;

/// The side of the icon before each name ([`icon_path`]).
pub(crate) const ICON_SIZE: f32 = 14.0;

/// The room between a name's icon and the name.
pub(crate) const ICON_GAP: f32 = 6.0;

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
    name_field: Option<(PathBuf, NameField)>,
}

/// What draws the field a name is typed in: called for each time its row
/// is drawn, which may be more than once a frame (the widest row is
/// measured too).
type NameField = std::rc::Rc<dyn Fn() -> AnyElement>;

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
            name_field: None,
        }
    }

    /// Draw `field` under the header, for typing the filter in.
    pub fn filter_field(mut self, field: impl IntoElement) -> Self {
        self.filter_field = Some(field.into_any_element());
        self
    }

    /// Draw what `field` makes in place of the name of the entry at `path`,
    /// for typing a new name in. A press in it stays in it: the row neither
    /// picks nor drags.
    pub fn name_field(mut self, path: PathBuf, field: impl Fn() -> AnyElement + 'static) -> Self {
        self.name_field = Some((path, std::rc::Rc::new(field)));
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
        let (pane, scroll) = {
            let ui = self.pane.read(cx);
            (ui.state().clone(), ui.scroll.clone())
        };
        let style = self.style;

        let entries = match &pane.listing {
            Listing::Entries(entries) => entries.clone(),
            Listing::Empty => Arc::from([]),
            Listing::Error(message) => return error_listing(message, style),
        };
        let shown = pane.rows().to_vec();
        let nothing_matched = shown.is_empty() && !pane.filter().is_empty();
        let (widths, widest_row) = ColumnWidths::measure(window, &shown, &entries);
        let column_names = column_names(&pane, &scroll, widths, self.on_sort.clone(), style);
        let rows = Rows {
            pane: self.pane.clone(),
            picked: pane.clone(),
            widths,
            on_drop: self.on_drop.clone(),
            on_open: self.on_open.clone(),
            name_field: self.name_field,
            style,
        };
        let list = file_list(rows, shown, entries, widest_row, &scroll);

        let filter_field = self
            .filter_field
            .map(|field| div().flex_none().px(px(INSET)).pb(px(INSET)).child(field));
        let listing = div()
            .id("files")
            .group(DROP_GROUP)
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(path_header(&pane, &scroll, self.on_drop.is_some(), style))
            .children(filter_field)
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

/// What is drawn in place of the rows when the directory could not be read.
fn error_listing(message: &str, style: FilesStyle) -> AnyElement {
    div()
        .id("files-error")
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .p_3()
        .text_color(rgb(style.error))
        .child(SharedString::from(message.to_owned()))
        .into_any_element()
}

/// The header: the directory listed, and how its rows are shown, raised as
/// a row's surface is, its icon over the rows' icons. It names the directory
/// a drop on the listing goes into, so it is what lights up for one, when
/// the listing `takes_drops`, but not where the drop would go into a
/// directory's row instead.
fn path_header(
    pane: &State,
    scroll: &UniformListScrollHandle,
    takes_drops: bool,
    style: FilesStyle,
) -> impl IntoElement + use<> {
    let (state, scroll) = (pane.clone(), scroll.clone());
    let cwd = pane.cwd.clone();
    let header = div()
        .flex()
        .items_center()
        // With the inset and the border, a row's own padding.
        .px(px(5.0))
        .h(px(ROW_HEIGHT))
        .rounded(px(RADIUS))
        .border_1()
        .border_color(rgb(style.border))
        .bg(style.wash())
        .text_color(rgb(style.text_muted))
        .debug_selector(move || format!("files-header {}", cwd.display()))
        .when(takes_drops, |header| {
            header
                // gpui-pre 0.3.9 gives an element with only the styles below
                // no hitbox, and without one applies neither: a group of its
                // own gets it one.
                .group("files-header")
                .can_drop(move |_, window, _| {
                    !directory_row_at(&state, &scroll, window.mouse_position())
                })
                .group_drag_over::<DraggedFiles>(DROP_GROUP, |s| drop_target(s, style))
                .group_drag_over::<ExternalPaths>(DROP_GROUP, |s| drop_target(s, style))
        })
        .gap_3()
        .child(path_shown(&pane.display_path(), style))
        .child(
            div()
                .flex_none()
                .text_xs()
                .debug_selector(|| "files-view-state".to_string())
                .child(SharedString::from(view_state(pane))),
        );
    div().flex_none().px(px(INSET)).pb(px(INSET)).child(header)
}

/// `path` with its icon, the directory itself standing out from the way to
/// it, which is what is cut, from its start, where there is no room.
fn path_shown(path: &str, style: FilesStyle) -> impl IntoElement + use<> {
    let (way, name) = match path.rfind('/') {
        Some(slash) if slash + 1 < path.len() => path.split_at(slash + 1),
        _ => ("", path),
    };
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .whitespace_nowrap()
        .overflow_hidden()
        .child(
            svg()
                .path("icons/folder.svg")
                .flex_none()
                .size(px(ICON_SIZE))
                .mr(px(ICON_GAP))
                .text_color(rgb(style.text_muted)),
        )
        .when(!way.is_empty(), |line| {
            line.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis_start()
                    // Cut, it is a little short of its room: kept against
                    // the name.
                    .text_right()
                    .child(SharedString::from(way.to_owned())),
            )
        })
        .child(
            div()
                .flex_none()
                .max_w_full()
                .overflow_hidden()
                .text_ellipsis_middle()
                .text_color(rgb(style.text))
                .child(SharedString::from(name.to_owned())),
        )
}

/// Whether `at`, in the window, is on a directory's row, by where the list
/// was last drawn.
fn directory_row_at(pane: &State, scroll: &UniformListScrollHandle, at: Point<Pixels>) -> bool {
    let handle = &scroll.0.borrow().base_handle;
    let bounds = handle.bounds();
    if !bounds.contains(&at) {
        return false;
    }
    let down = f32::from(at.y - bounds.top() - handle.offset().y) - LIST_PADDING;
    let Listing::Entries(entries) = &pane.listing else {
        return false;
    };
    down >= 0.0
        && pane
            .rows()
            .get((down / ROW_HEIGHT) as usize)
            .and_then(|row| entries.get(row.entry))
            .is_some_and(|entry| entry.kind.is_dir())
}

/// How what a drop goes into is drawn while files are dragged over it.
fn drop_target(element: gpui::StyleRefinement, style: FilesStyle) -> gpui::StyleRefinement {
    element
        .bg(rgb(style.selection))
        .rounded(px(RADIUS))
        .border_1()
        .border_color(rgb(style.directory))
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
    scroll: &UniformListScrollHandle,
) -> impl IntoElement + use<> {
    // A press reaches a row first, then the list under it: one no row took
    // was on the space beside or below the rows.
    let beside_rows = {
        let pane = rows.pane.clone();
        move |_: &MouseDownEvent, _: &mut Window, cx: &mut App| {
            pane.update(cx, |pane, cx| pane.send(Command::PressBesideRows, cx));
        }
    };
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
                            .is_some_and(|row| rows.picked.is_selected(row.entry))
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
    .track_scroll(scroll)
    .on_mouse_down(MouseButton::Left, beside_rows)
    .flex_1()
    .min_h_0()
    .py(px(LIST_PADDING))
}

/// Whether the rows above and below one are selected: where they are, its
/// own selection runs on into theirs.
#[derive(Clone, Copy)]
struct Beside {
    above: bool,
    below: bool,
}

/// What every row of a frame is drawn with.
struct Rows {
    /// The pane, for a click or a press to pick in.
    pane: Entity<FilesPane>,
    /// The pane as this frame draws it: what is selected, and where the
    /// cursor is.
    picked: State,
    widths: ColumnWidths,
    on_drop: Option<DropHandler>,
    on_open: Option<OpenHandler>,
    /// The field to draw in place of a name, and whose.
    name_field: Option<(PathBuf, NameField)>,
    style: FilesStyle,
}

impl Rows {
    /// The row of the entry at `ix`, with the characters at `marks` of its
    /// name in bold: it picks on a press or a click (and opens on a double
    /// one), drags the files picked, and for a directory, takes a drop into
    /// it.
    fn row(
        &self,
        ix: usize,
        entry: &Entry,
        marks: &[usize],
        beside: Beside,
    ) -> impl IntoElement + use<> {
        let style = self.style;
        let picked = &self.picked;
        let columns = picked.view_options().columns;
        // The cursor is outlined only where the highlight alone would not
        // show it: with more than its own row selected, or its own row not.
        let outline_cursor = picked.selected_entries().len() > 1
            || picked.cursor.is_some_and(|ix| !picked.is_selected(ix));
        let row = div()
            .id(("file-row", ix))
            .debug_selector(selector("file-row", &entry.path))
            .on_drag(
                DraggedFiles(picked.dragged_from(ix)),
                move |files, begun, _window, cx| cx.new(|_| DragPreview::new(files, begun, style)),
            )
            .external_drag_payload(|files: &DraggedFiles, _window, _cx| Some(files.external()));
        // A directory row takes a drop into itself.
        let (row, takes_drops) = match &self.on_drop {
            Some(handler) if entry.kind.is_dir() => {
                (take_drops(row, entry.path.clone(), handler), true)
            }
            _ => (row, false),
        };
        let field = match &self.name_field {
            Some((path, field)) if *path == entry.path => Some(field()),
            _ => None,
        };
        let surface = RowSurface {
            group: SharedString::from(format!("file-row-{ix}")),
            selected: picked.is_selected(ix).then_some(beside),
            // The ends of a name being typed fade into the color behind it
            // (see `renaming.rs`), which is to stay the one it knows.
            hover: field.is_none(),
            takes_drops,
        };
        // The whole width, so the name takes what the columns leave and they
        // sit at the same x in every row; at least as wide as its content, so
        // in a pane narrower than the longest name the selection reaches the
        // end of what scrolls, not just the pane's width.
        let row = row
            .w_full()
            .min_w(self.widths.natural_width(columns))
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .h(px(ROW_HEIGHT))
            .relative()
            .group(surface.group.clone())
            .child(surface.draw(style))
            .when(outline_cursor && picked.cursor == Some(ix), |this| {
                this.child(cursor_outline(style))
            });
        self.take_pointer(row, ix, entry)
            .child(self.name_cell(entry, marks, field))
            .when(columns.size, |row| row.child(self.size_cell(entry)))
            .when(columns.modified, |row| row.child(self.time_cell(entry)))
    }

    /// Have `row`, the row of the entry at `ix`, pick on a press (the right
    /// button only pointing at it) and open on a double click.
    fn take_pointer(&self, row: Stateful<Div>, ix: usize, entry: &Entry) -> Stateful<Div> {
        row.on_mouse_down(MouseButton::Right, {
            let pane = self.pane.clone();
            move |_: &MouseDownEvent, _window, cx| {
                pane.update(cx, |pane, cx| pane.send(Command::PointAt(ix), cx));
            }
        })
        .on_mouse_down(MouseButton::Left, {
            let pane = self.pane.clone();
            move |event: &MouseDownEvent, _window, cx| {
                let held = held(event.modifiers);
                pane.update(cx, |pane, cx| pane.send(Command::Press(ix, held), cx));
            }
        })
        .on_click({
            let (pane, on_open, entry) = (self.pane.clone(), self.on_open.clone(), entry.clone());
            move |event, window, cx| {
                let held = held(event.modifiers());
                pane.update(cx, |pane, cx| pane.send(Command::Release(ix, held), cx));
                // The first click of the two picked the row.
                if event.click_count() == 2
                    && let Some(open) = &on_open
                {
                    open(&entry, window, cx);
                }
            }
        })
    }

    /// The name, with the characters at `marks` in bold: it takes what the
    /// columns leave, and makes room for them, a long one cut in the middle,
    /// keeping its extension. Its icon comes first, in the name's color.
    /// With `field`, that is drawn in place of the name, keeping its presses
    /// to itself.
    fn name_cell(
        &self,
        entry: &Entry,
        marks: &[usize],
        field: Option<AnyElement>,
    ) -> impl IntoElement + use<> {
        let color = self.style.name_color(entry.kind);
        div()
            .flex_1()
            .min_w(self.widths.name)
            .flex()
            .items_center()
            .gap(px(ICON_GAP))
            .text_color(rgb(color))
            .child(
                svg()
                    .debug_selector(selector("file-icon", &entry.path))
                    .path(icon_path(entry))
                    .flex_none()
                    .size(px(ICON_SIZE))
                    .text_color(rgb(color)),
            )
            .child(match field {
                Some(field) => div()
                    .id("name-field")
                    .flex_1()
                    .min_w_0()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(field)
                    .into_any_element(),
                None => div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_middle()
                    .child(marked_name(&entry.name, marks))
                    .into_any_element(),
            })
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
            .text_color(rgb(self.style.text_muted))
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
            .text_color(rgb(self.style.text_muted))
            .child(SharedString::from(fs::format_time(entry.modified)))
    }
}

/// What is drawn under a row's text: its color while it is selected, under
/// the pointer, or a directory a drop would go into. It is inset from the
/// row's sides: the row keeps the whole width (the columns line up on it),
/// the color stops short of the pane's edges.
struct RowSurface {
    /// The group its row is, which it follows the pointer by.
    group: SharedString,
    /// Selected, and whether the rows beside it are.
    selected: Option<Beside>,
    /// Whether it shows the pointer over it.
    hover: bool,
    takes_drops: bool,
}

impl RowSurface {
    fn draw(self, style: FilesStyle) -> impl IntoElement {
        let surface = inset_in_row();
        let surface = match self.selected {
            // Rows selected one after another are one block, rounded and
            // edged around them all.
            Some(Beside { above, below }) => surface
                .bg(rgb(style.selection))
                .border_color(rgb(style.border))
                .border_x_1()
                .when(!above, |s| s.border_t_1().rounded_t(px(RADIUS)))
                .when(!below, |s| s.border_b_1().rounded_b(px(RADIUS))),
            None => surface.rounded(px(RADIUS)).when(self.hover, |s| {
                s.group_hover(self.group.clone(), |s| s.bg(style.wash()))
            }),
        };
        surface.when(self.takes_drops, |s| {
            s.group(DROP_SURFACE_GROUP)
                .group_drag_over::<DraggedFiles>(self.group.clone(), |s| drop_target(s, style))
                .group_drag_over::<ExternalPaths>(self.group, |s| drop_target(s, style))
        })
    }
}

/// The group a directory row's surface is: named by nothing, and there only
/// for the hitbox it brings (see [`path_header`]).
const DROP_SURFACE_GROUP: &str = "file-row-surface";

/// The cursor's outline, where the highlight alone would not show it: the
/// row's surface ringed, rather than standing out past it at the sides.
fn cursor_outline(style: FilesStyle) -> impl IntoElement {
    inset_in_row()
        .rounded(px(RADIUS))
        .border_1()
        .border_color(rgb(style.text_muted))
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

/// What the tests find a part of a row by: `kind` and the entry's path.
fn selector(kind: &'static str, path: &Path) -> impl Fn() -> String + use<> {
    let path = path.to_path_buf();
    move || format!("{kind} {}", path.display())
}

/// The line naming the columns over the rows, parted from them by a line as
/// wide as their surfaces, which they scroll away under: laid out as a row is, so each
/// name sits over its column, and moved as far sideways as the list is
/// scrolled. The key sorted by is marked with the way it goes, and a click
/// on a name is handed to `on_sort`.
fn column_names(
    pane: &State,
    scroll: &UniformListScrollHandle,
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
        let handle = &scroll.0.borrow().base_handle;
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
fn view_state(pane: &State) -> String {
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

/// The keys gpui says are held, as a command takes them.
fn held(modifiers: gpui::Modifiers) -> Held {
    Held {
        shift: modifiers.shift,
        control: modifiers.control,
    }
}
