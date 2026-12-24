//! The listing as columns: the folders it is in to its left, a column each, and
//! what is in the folder under the cursor to its right.
//!
//! The pane is on one of them, the listing, whose rows are as a list's. A row of
//! another column is gone to by a click: the pane moves to that folder, its
//! cursor on the row. That is done as the button is released, so that a press
//! can become a drag.

use std::any::Any;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Div, ExternalPaths, IntoElement, MouseButton, MouseDownEvent,
    Pixels, SharedString, Stateful, StyleRefinement, StyledText, UniformListScrollHandle, Window,
    canvas, div, prelude::*, px, relative, rgb, svg, uniform_list,
};
use termfiles_files_protocol::{Entry, Level, Listing, Row};

use super::entry::{Beside, Entries, Surface, icon_of, marked_name, selector};
use super::list::inset_in_row;
use super::{Drops, ICON_GAP, ICON_SIZE, LIST_PADDING, RADIUS, ROW_HEIGHT};
use crate::drag::{DragPreview, Dragged, Origin, goes_into_folder, take_drops};
use crate::style::FilesStyle;
use crate::viewport::{Lines, Viewport};

/// How wide a column is.
pub(crate) const COLUMN: Pixels = px(220.0);

/// How wide the last column is when it previews files: at least this, and what the
/// others leave of a wider pane.
const PREVIEW: Pixels = px(360.0);

/// The side of the mark at the end of a folder's row.
const MARK: f32 = 12.0;

/// What is called to go to another column: its folder, and the row clicked, if
/// one was.
pub(super) type GoHandler = Rc<dyn Fn(&Path, Option<&Entry>, &mut Window, &mut App)>;

/// The listing, the rows `shown` of `entries` drawn with `drawing`, or `said` in
/// their place, between the folders beside it: where the cursor is on a file, the
/// last is its `preview`, if there is one.
pub(super) fn columns(
    drawing: Entries,
    shown: Vec<Row>,
    entries: Arc<[Entry]>,
    said: Option<AnyElement>,
    preview: Option<AnyElement>,
    viewport: &Viewport,
    on_go: Option<GoHandler>,
) -> impl IntoElement + use<> {
    viewport.lay_out(
        Lines {
            across: 1,
            height: px(ROW_HEIGHT),
            margin: px(0.0),
            padding: px(LIST_PADDING),
        },
        drawing.picked.place_of_cursor(),
    );
    let levels = drawing.picked.levels.clone();
    let previews = drawing.picked.view_options().preview;
    let opened = {
        let (viewport, on_open) = (viewport.clone(), drawing.on_open.clone());
        let entry = drawing.picked.cursor_entry().cloned();
        move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
            if event.button == MouseButton::Left
                && viewport.columns.is_second_press(event.click_count)
            {
                cx.stop_propagation();
                if let (Some(open), Some(entry)) = (&on_open, &entry) {
                    open(entry, window, cx);
                }
            }
        }
    };
    let on_go = on_go.map(|go| -> GoHandler {
        let went = viewport.columns.went.clone();
        Rc::new(move |dir, entry, window, cx| {
            went.set(entry.is_some());
            go(dir, entry, window, cx);
        })
    });
    let beyond = Beyond {
        on_go,
        on_drop: drawing.on_drop.clone(),
        font: drawing.font.clone(),
        style: drawing.style,
    };
    let level = |level: &Arc<Level>| {
        let scroll = viewport.columns.level(&level.dir);
        beyond.clone().column(level.clone(), scroll)
    };
    let listing = column(drawing.style)
        .debug_selector(|| "files-column-listed".to_string())
        .child(said.unwrap_or_else(|| rows(drawing, shown, entries, viewport).into_any_element()));
    let below = match (&levels.below, preview) {
        (Some(below), _) => level(below),
        (None, Some(preview)) => div()
            .debug_selector(|| "files-column-preview".to_string())
            .size_full()
            .child(preview)
            .into_any_element(),
        (None, None) => div().into_any_element(),
    };
    // The room of the last is the same whatever is in it, so that nothing moves as
    // the cursor goes from a folder to a file.
    let last_two = div()
        .flex()
        .h_full()
        .map(|both| {
            if previews {
                // In a pane too narrow for both, what there is of it.
                both.flex_grow(1.0)
                    .flex_shrink_0()
                    .w(COLUMN + PREVIEW)
                    .min_w(COLUMN * 2.0)
                    .max_w(relative(1.0))
            } else {
                both.flex_none().w(COLUMN * 2.0)
            }
        })
        .child(listing)
        .child(div().flex_1().min_w_0().h_full().child(below));
    let listed_from = COLUMN * levels.above.len();
    let wanted = move |width: Pixels| {
        let room = if previews {
            width.max(COLUMN * 2.0).min(COLUMN + PREVIEW)
        } else {
            COLUMN * 2.0
        };
        listed_from..listed_from + room
    };
    // Those the last move closed, on their way out of view. Nothing there is to
    // be clicked or dropped on.
    let closed = Beyond {
        on_go: None,
        on_drop: None,
        ..beyond.clone()
    };
    let end = listed_from + COLUMN * 2.0;
    let wanted_last = wanted(viewport.columns.width());
    let leaving = { viewport.columns.leaving(end, &wanted_last) }.map(|(leaving, opacity)| {
        div()
            .flex_none()
            .w(COLUMN)
            .h_full()
            .opacity(opacity)
            .children(leaving.map(|it| closed.clone().column(it.level.clone(), it.scroll.clone())))
    });
    let leaving = div()
        .absolute()
        .top_0()
        .left(end)
        .w(viewport.columns.room_past(end))
        .h_full()
        .flex()
        .overflow_hidden()
        .children(leaving);
    let scroller = div()
        .id("file-levels")
        .size_full()
        .flex()
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .track_scroll(&viewport.columns.scroll)
        .children(levels.above.iter().map(level))
        .child(last_two)
        .child(leaving);
    // Laid out before the columns are, whose scroll it sets. The listing and the
    // next are brought into view together, as one.
    let room = {
        let columns = viewport.columns.clone();
        canvas(
            move |bounds, window, cx| {
                let now = cx.background_executor().now();
                let width = bounds.size.width;
                if columns.lay_out(width, &wanted(width), now, cx.reduce_motion()) {
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full()
    };
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .capture_any_mouse_down(opened)
        .child(room)
        .child(scroller)
}

/// A column, parted from the next by a line.
fn column(style: FilesStyle) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(COLUMN)
        .h_full()
        .border_r_1()
        .border_color(rgb(style.border))
}

/// The rows of the listing itself.
fn rows(
    drawing: Entries,
    shown: Vec<Row>,
    entries: Arc<[Entry]>,
    viewport: &Viewport,
) -> impl IntoElement + use<> {
    let beside_rows = drawing.press_beside();
    let mut list = uniform_list(
        "file-list",
        shown.len(),
        move |range: Range<usize>, _: &mut Window, _: &mut App| {
            range
                .filter_map(|place| {
                    let row = shown.get(place)?;
                    let entry = entries.get(row.entry)?;
                    let beside = Beside::of(place, &shown, &drawing.picked);
                    let name = drawing.field(entry).unwrap_or_else(|| {
                        clipped(marked_name(&entry.name, &row.marks)).into_any_element()
                    });
                    let (icon, style) = (drawing.icon(entry, ICON_SIZE), drawing.style);
                    let row = drawing.holder("file-row", row.entry, entry, beside, inset_in_row);
                    Some(fill_row(row, entry, icon, name, style))
                })
                .collect::<Vec<_>>()
        },
    )
    .track_scroll(&viewport.scroll)
    .on_mouse_down(MouseButton::Left, beside_rows)
    .flex_1()
    .min_h_0()
    .py(px(LIST_PADDING));
    list.style().restrict_scroll_to_axis = Some(true);
    list
}

/// What the folders beside the listing are drawn with.
#[derive(Clone)]
struct Beyond {
    on_go: Option<GoHandler>,
    on_drop: Option<Drops>,
    font: SharedString,
    style: FilesStyle,
}

impl Beyond {
    /// `level` as a column. A click beside its rows goes to it, and a drop there
    /// goes into it.
    fn column(self, level: Arc<Level>, scroll: UniformListScrollHandle) -> AnyElement {
        let (dir, style) = (level.dir.clone(), self.style);
        let (on_go, on_drop) = (self.on_go.clone(), self.on_drop.clone());
        let inner = match &level.listing {
            Listing::Error(why) => div()
                .p_3()
                .text_sm()
                .text_color(rgb(style.error))
                .child(SharedString::from(why.clone()))
                .into_any_element(),
            Listing::Empty | Listing::Entries(_) => self.rows(level, scroll).into_any_element(),
        };
        let column = column(style)
            .id(SharedString::from(format!("files-level {}", dir.display())))
            .debug_selector(selector("files-level", &dir))
            .child(inner);
        let column = match on_drop {
            Some(drops) => take_drops(column, drops.takes, Some(dir.clone()), drops.handler)
                .drag_over::<Dragged>(move |s, dragged, _, _| marked(s, dragged, style))
                .drag_over::<ExternalPaths>(move |s, paths, _, _| marked(s, paths, style)),
            None => column,
        };
        match on_go {
            Some(go) => column
                .on_click(move |_, window, cx| go(&dir, None, window, cx))
                .into_any_element(),
            None => column.into_any_element(),
        }
    }

    /// The rows of `level`.
    fn rows(self, level: Arc<Level>, scroll: UniformListScrollHandle) -> impl IntoElement + use<> {
        let mut list = uniform_list(
            "level-rows",
            level.rows.len(),
            move |range: Range<usize>, _: &mut Window, _: &mut App| {
                range
                    .filter_map(|place| Some(self.row(&level, place, level.row(place)?)))
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&scroll)
        .flex_1()
        .min_h_0()
        .py(px(LIST_PADDING));
        list.style().restrict_scroll_to_axis = Some(true);
        list
    }

    /// The row of `entry`, at `place` in `level`: gone to by a click, or by the
    /// right button, whose menu is then for it.
    fn row(&self, level: &Level, place: usize, entry: &Entry) -> impl IntoElement + use<> {
        let (font, style) = (self.font.clone(), self.style);
        let row = div()
            .id(("level-row", place))
            .debug_selector(selector("level-row", &entry.path))
            .on_drag(
                Dragged::Files {
                    entries: vec![entry.clone()],
                    from: Origin::Files,
                },
                move |dragged, begun, _, cx| {
                    cx.new(|_| DragPreview::new(dragged, begun, font.clone(), style))
                },
            )
            .external_drag_payload(|dragged: &Dragged, _, _| dragged.external());
        let (row, takes_drops) = match &self.on_drop {
            Some(drops) if entry.kind.is_dir() => {
                let into = Some(entry.path.clone());
                let handler = drops.handler.clone();
                (take_drops(row, drops.takes, into, handler), true)
            }
            _ => (row, false),
        };
        let surface = Surface {
            group: SharedString::from(format!("level-row-{place}")),
            selected: None,
            hover: true,
            takes_drops,
        };
        let row = row
            .relative()
            .group(surface.group.clone())
            // The way to the listing.
            .when(level.rows.get(place).copied() == level.on, |row| {
                row.child(inset_in_row().rounded(px(RADIUS)).bg(rgb(style.selection)))
            })
            .child(surface.draw(inset_in_row(), style));
        let row = match &self.on_go {
            Some(go) => {
                let (pressed, dir, clicked) = (go.clone(), level.dir.clone(), entry.clone());
                let (go, to, entry) = (go.clone(), dir.clone(), entry.clone());
                row.on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    pressed(&dir, Some(&clicked), window, cx);
                })
                .on_click(move |_, window, cx| {
                    // Not a click beside the rows too.
                    cx.stop_propagation();
                    go(&to, Some(&entry), window, cx);
                })
            }
            None => row,
        };
        let name = clipped(marked_name(&entry.name, &[])).into_any_element();
        fill_row(row, entry, icon_of(entry, ICON_SIZE, style), name, style)
    }
}

/// How a column is drawn while `dragged` is over it, if that would go into it.
fn marked(s: StyleRefinement, dragged: &dyn Any, style: FilesStyle) -> StyleRefinement {
    if goes_into_folder(dragged) {
        s.bg(style.wash())
    } else {
        s
    }
}

/// `row` with what every column's rows hold: the icon and the name, and for a
/// folder a mark that there is more to its right.
fn fill_row<I: IntoElement>(
    row: Stateful<Div>,
    entry: &Entry,
    icon: I,
    name: AnyElement,
    style: FilesStyle,
) -> impl IntoElement + use<I> {
    row.w_full()
        .flex()
        .items_center()
        .gap(px(ICON_GAP))
        .px_3()
        .h(px(ROW_HEIGHT))
        .text_color(rgb(style.name_color(entry.kind)))
        .child(icon)
        .child(name)
        .when(entry.kind.is_dir(), |row| {
            row.child(
                svg()
                    .path("icons/chevron-right.svg")
                    .flex_none()
                    .size(px(MARK))
                    .text_color(rgb(style.text_muted)),
            )
        })
}

/// `name` in what room there is, a long one cut in the middle, keeping its
/// extension.
fn clipped(name: StyledText) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .child(name)
}
