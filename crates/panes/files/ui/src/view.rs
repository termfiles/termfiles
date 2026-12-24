//! Drawing the file listing: the header with its address, and under it the
//! entries, as a [`list`], a [`grid`] or [`columns`].
//!
//! The pane is drawn by a [`RenderOnce`] element that reads its own
//! [`FilesPane`] through the entity it belongs to. That is what lets the painter
//! live here: gpui hands element closures `&App`, not the owning view's
//! `Context`, so a painter needing a `Context` would have to stay in the
//! application.

mod columns;
mod entry;
mod grid;
mod list;

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Entity, ExternalPaths, IntoElement, RenderOnce, SharedString, Window, div,
    prelude::*, px, rgb, svg,
};

use std::sync::Arc;

use termfiles_files_protocol::{Arrangement, Entry, Listing, SortKey, State};

use crate::drag::{
    CarriedKind, Dragged, DropHandler, Dropped, goes_into_folder, is_taken, take_drops,
};
use crate::pane::FilesPane;
use crate::style::FilesStyle;
use crate::viewport::Viewport;
pub(crate) use columns::COLUMN;
use columns::GoHandler;
use entry::Entries;

/// How tall a list's row is. The header and the line of column names are as
/// tall.
const ROW_HEIGHT: f32 = 28.0;

/// The room left at each side of what is drawn raised (the header, the field
/// under it, an entry's surface), so it stops short of the pane's edges, and
/// between one of them and the next.
const INSET: f32 = 6.0;

/// The room above the first row and below the last, within what scrolls.
const LIST_PADDING: f32 = 4.0;

/// The corners of what is drawn raised, the same for each.
pub(crate) const RADIUS: f32 = 8.0;

/// The side of the icon before each name in a list, and in the header.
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
/// A row drags its file ([`Dragged`]). What is dropped on the listing
/// is handed to [`Self::on_drop`], into the directory row under the
/// pointer or else the directory listed; without a handler, nothing takes
/// a drop.
///
/// The entries drawn are those the pane's filter shows, in its order, with
/// the characters it matched in bold: a list, a grid or columns of them, as the
/// pane's view options say. Over a list each column is named, and a click
/// on a name is handed to [`Self::on_sort`] with its key. The field the filter is typed in is
/// the caller's, drawn under the header ([`Self::filter_field`]).
#[derive(IntoElement)]
pub struct FilesPaneElement {
    pane: Entity<FilesPane>,
    style: FilesStyle,
    on_drop: Option<Drops>,
    on_open: Option<OpenHandler>,
    on_sort: Option<SortHandler>,
    on_go: Option<GoHandler>,
    preview: Option<AnyElement>,
    address: Option<AnyElement>,
    address_focused: bool,
    filter_field: Option<AnyElement>,
    name_field: Option<(PathBuf, NameField)>,
}

/// What a listing takes, and what it calls with a drop.
#[derive(Clone)]
struct Drops {
    takes: &'static [CarriedKind],
    handler: DropHandler,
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
            on_go: None,
            preview: None,
            address: None,
            address_focused: false,
            filter_field: None,
            name_field: None,
        }
    }

    /// Draw `address` in the header, for the directory listed: its path, or a
    /// field to type one in, which `focused` says has focus.
    pub fn address(mut self, address: impl IntoElement, focused: bool) -> Self {
        self.address = Some(address.into_any_element());
        self.address_focused = focused;
        self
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

    /// Call `handler` with what is dropped on the listing, of the kinds in
    /// `takes`.
    pub fn on_drop(
        mut self,
        takes: &'static [CarriedKind],
        handler: impl Fn(Dropped, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_drop = Some(Drops {
            takes,
            handler: std::rc::Rc::new(handler),
        });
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

    /// Call `handler` with the folder of another column clicked, and the entry of
    /// the row clicked, if one was, to go there.
    pub fn on_go(
        mut self,
        handler: impl Fn(&Path, Option<&Entry>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_go = Some(std::rc::Rc::new(handler));
        self
    }

    /// Draw `preview`, of the file under the cursor, as the last column.
    pub fn preview(mut self, preview: impl IntoElement) -> Self {
        self.preview = Some(preview.into_any_element());
        self
    }
}

/// The group the whole listing is, so its header can show a drop on it.
const DROP_GROUP: &str = "files-drop";

impl RenderOnce for FilesPaneElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Draw from a copy; the pane itself stays owned by the caller.
        let (pane, viewport) = {
            let ui = self.pane.read(cx);
            (ui.state().clone(), ui.viewport.clone())
        };
        let style = self.style;
        let header = path_header(
            &pane,
            &viewport,
            self.on_drop.as_ref().map(|drops| drops.takes),
            self.address,
            self.address_focused,
            style,
        );

        let arrangement = pane.view_options().arrangement;
        let entries = match &pane.listing {
            Listing::Entries(entries) => entries.clone(),
            Listing::Empty => Arc::from([]),
            // Columns say so in the folder's own, the way out of it beside it.
            Listing::Error(_) if arrangement == Arrangement::Columns => Arc::from([]),
            Listing::Error(message) => return error_listing(header, message, style),
        };
        let shown = pane.rows().to_vec();
        // What is said in place of the entries, if anything is.
        let said = match &pane.listing {
            Listing::Error(message) => Some(error_message(message, style)),
            _ if shown.is_empty() && !pane.filter().is_empty() => Some(
                div()
                    .px_3()
                    .py_2()
                    .text_color(rgb(style.text_muted))
                    .child("No name matches")
                    .into_any_element(),
            ),
            _ => None,
        };
        let drawing = Entries::new(
            self.pane.clone(),
            pane.clone(),
            self.on_drop.clone(),
            self.on_open.clone(),
            self.name_field,
            window.text_style().font_family,
            style,
        );
        // Only a list has columns to name.
        let (column_names, listed) = match arrangement {
            Arrangement::List => {
                let (names, list) =
                    list::list(drawing, shown, entries, &viewport, self.on_sort, window);
                (Some(names), said.unwrap_or(list.into_any_element()))
            }
            Arrangement::Grid => {
                let grid = grid::grid(drawing, shown, entries, &viewport);
                (None, said.unwrap_or(grid.into_any_element()))
            }
            Arrangement::Columns => {
                let (preview, on_go) = (self.preview, self.on_go);
                let columns =
                    columns::columns(drawing, shown, entries, said, preview, &viewport, on_go);
                (None, columns.into_any_element())
            }
        };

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
            .child(header)
            .children(filter_field)
            .children(column_names)
            .child(listed);
        match &self.on_drop {
            Some(drops) => take_drops(
                listing,
                drops.takes,
                Some(pane.cwd.clone()),
                drops.handler.clone(),
            )
            .into_any_element(),
            None => listing.into_any_element(),
        }
    }
}

/// What is drawn in place of the rows when the directory could not be read,
/// under the header, which leads elsewhere.
fn error_listing(header: impl IntoElement, message: &str, style: FilesStyle) -> AnyElement {
    div()
        .id("files-error")
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(header)
        .child(error_message(message, style))
        .into_any_element()
}

/// Why a directory could not be read.
fn error_message(message: &str, style: FilesStyle) -> AnyElement {
    div()
        .p_3()
        .text_color(rgb(style.error))
        .child(SharedString::from(message.to_owned()))
        .into_any_element()
}

/// The header: the `address` of the directory listed, raised as a row's
/// surface is, its icon over the rows' icons. It names the directory
/// a drop on the listing goes into, so it is what lights up for one the
/// listing `takes`, but not where the drop would go into a directory's row
/// instead.
fn path_header(
    pane: &State,
    viewport: &Viewport,
    takes: Option<&'static [CarriedKind]>,
    address: Option<AnyElement>,
    focused: bool,
    style: FilesStyle,
) -> impl IntoElement + use<> {
    let edge = if focused {
        style.directory
    } else {
        style.border
    };
    let (state, viewport) = (pane.clone(), viewport.clone());
    let cwd = pane.cwd.clone();
    let header = div()
        .flex()
        .items_center()
        // With the inset and the border, a row's own padding.
        .px(px(5.0))
        .h(px(ROW_HEIGHT))
        .rounded(px(RADIUS))
        .border_1()
        .border_color(rgb(edge))
        .bg(style.wash())
        .text_color(rgb(style.text_muted))
        .debug_selector(move || format!("files-header {}", cwd.display()))
        .when_some(takes, |header, takes| {
            header
                // gpui-pre 0.3.9 gives an element with only the styles below
                // no hitbox, and without one applies neither: a group of its
                // own gets it one.
                .group("files-header")
                .can_drop(move |dragged, window, _| {
                    let at = window.mouse_position();
                    is_taken(dragged, takes)
                        && !viewport.columns.on_level(at)
                        && !(goes_into_folder(dragged) && directory_at(&state, &viewport, at))
                })
                .group_drag_over::<Dragged>(DROP_GROUP, |s| drop_target(s, style))
                .group_drag_over::<ExternalPaths>(DROP_GROUP, |s| drop_target(s, style))
        })
        .child(
            svg()
                .path("icons/folder.svg")
                .flex_none()
                .size(px(ICON_SIZE))
                .mr(px(ICON_GAP))
                .text_color(rgb(style.text_muted)),
        )
        .children(address);
    div().flex_none().px(px(INSET)).pb(px(INSET)).child(header)
}

/// Whether `at`, in the window, is on a directory's row or tile, by where
/// the listing was last drawn.
fn directory_at(pane: &State, viewport: &Viewport, at: gpui::Point<gpui::Pixels>) -> bool {
    viewport
        .place_at(at)
        .and_then(|place| pane.rows().get(place))
        .and_then(|row| pane.entries().get(row.entry))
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
