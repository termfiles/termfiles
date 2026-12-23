//! What is dragged between panes, and how a pane takes it.
//!
//! A drag is a [`Dragged`]: what it carries, and which pane it is from. Inside
//! the window it is gpui's own drag; files leaving the window are handed to the
//! platform as a file drag, for another application to take (where gpui can:
//! Wayland, in gpui-pre 0.3.9). Files dragged in from outside arrive as gpui's
//! [`ExternalPaths`] instead. A pane hears of neither: it says what it takes
//! ([`CarriedKind`]), and is handed a [`Dropped`] either way
//! ([`take_drops`]).
//!
//! What a drop does is the application's business, the listing's too.

use std::any::Any;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, Context, ExternalDragPayload, ExternalPaths, FileDragPaths, IntoElement, Pixels, Point,
    Render, SharedString, StyleRefinement, Window, div, prelude::*, px, rgb, svg,
};

use crate::icon::{FILES_ICON, LINK_ICON, icon_path};
use crate::style::FilesStyle;
use crate::view::{ICON_GAP, ICON_SIZE, RADIUS};
use termfiles_files_protocol::Entry;

/// Where a drag began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A file pane's listing: files the user picked there.
    Files,
    /// A link in a terminal's text, which any program can have printed.
    Terminal,
    /// The list of a places pane: folders to go to.
    Places,
    /// Another application, or another window.
    Outside,
}

impl Origin {
    /// Whether files from here are moved or copied into the folder they are
    /// dropped on. One a terminal names is only gone to: it was picked out
    /// to be looked at, and by its name alone, which a program chose. So is
    /// one a places pane lists, which is there to go to.
    pub fn files_are_moved(self) -> bool {
        !matches!(self, Self::Terminal | Self::Places)
    }
}

/// What a pane can say it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CarriedKind {
    Files,
    /// The address of something that is no file here.
    Address,
}

/// What a drop brings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Carried {
    Files(Vec<PathBuf>),
    Address(String),
}

/// Something dropped on a pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dropped {
    pub what: Carried,
    pub from: Origin,
    /// The folder under the pointer, or else the one listed, where it was
    /// dropped on a listing.
    pub into: Option<PathBuf>,
}

/// Something being dragged from a pane.
#[derive(Clone, Debug)]
pub enum Dragged {
    Files { entries: Vec<Entry>, from: Origin },
    Address { address: String, from: Origin },
}

impl Dragged {
    fn kind(&self) -> CarriedKind {
        match self {
            Self::Files { .. } => CarriedKind::Files,
            Self::Address { .. } => CarriedKind::Address,
        }
    }

    fn dropped(&self, into: Option<PathBuf>) -> Dropped {
        let (what, from) = match self {
            Self::Files { entries, from } => {
                let paths = entries.iter().map(|entry| entry.path.clone()).collect();
                (Carried::Files(paths), *from)
            }
            Self::Address { address, from } => (Carried::Address(address.clone()), *from),
        };
        Dropped { what, from, into }
    }

    /// It as the platform takes it, for a drag leaving the window: files alone
    /// can.
    pub fn external(&self) -> Option<ExternalDragPayload> {
        let Self::Files { entries, .. } = self else {
            return None;
        };
        Some(ExternalDragPayload::Files(FileDragPaths::new(
            entries
                .iter()
                .map(|entry| (entry.path.clone(), entry.kind.is_dir())),
        )))
    }
}

/// Whether `value`, a drag gpui has under way, is of a kind in `takes`.
pub(crate) fn is_taken(value: &dyn Any, takes: &[CarriedKind]) -> bool {
    let kind = match value.downcast_ref::<Dragged>() {
        Some(dragged) => dragged.kind(),
        None if value.is::<ExternalPaths>() => CarriedKind::Files,
        None => return false,
    };
    takes.contains(&kind)
}

/// Whether `value`, a drag of files, is to go into the folder it is dropped on
/// (see [`Origin::files_are_moved`]).
pub(crate) fn goes_into_folder(value: &dyn Any) -> bool {
    match value.downcast_ref::<Dragged>() {
        Some(Dragged::Files { from, .. }) => from.files_are_moved(),
        Some(Dragged::Address { .. }) => false,
        None => true,
    }
}

/// What is called with a drop.
pub type DropHandler = Rc<dyn Fn(Dropped, &mut Window, &mut App)>;

/// Draw `element` as `marked` says while something in `takes` is dragged over
/// it.
pub fn mark_drops<E: InteractiveElement>(
    element: E,
    takes: &'static [CarriedKind],
    marked: impl Fn(StyleRefinement) -> StyleRefinement + Clone + 'static,
) -> E {
    let outside = marked.clone();
    element
        .drag_over::<Dragged>(move |style, dragged, _, _| {
            if is_taken(dragged, takes) {
                marked(style)
            } else {
                style
            }
        })
        .drag_over::<ExternalPaths>(move |style, paths, _, _| {
            if is_taken(paths, takes) {
                outside(style)
            } else {
                style
            }
        })
}

/// Have `element` hand `handler` what is dropped on it, `into` the folder it
/// stands for, if it is one. What is not in `takes` is dropped there too, and
/// does nothing.
pub fn take_drops<E: InteractiveElement>(
    element: E,
    takes: &'static [CarriedKind],
    into: Option<PathBuf>,
    handler: DropHandler,
) -> E {
    let (outside_into, outside) = (into.clone(), handler.clone());
    element
        .on_drop(move |dragged: &Dragged, window, cx| {
            if is_taken(dragged, takes) {
                handler(dragged.dropped(into.clone()), window, cx);
            }
        })
        .on_drop(move |paths: &ExternalPaths, window, cx| {
            if is_taken(paths, takes) {
                let dropped = Dropped {
                    what: Carried::Files(paths.paths().to_vec()),
                    from: Origin::Outside,
                    into: outside_into.clone(),
                };
                outside(dropped, window, cx);
            }
        })
}

/// How much of an address the card shows.
const ADDRESS_SHOWN: usize = 64;

/// The room around the preview's label, which the pointer holds it by.
const PADDING: Pixels = px(10.0);

/// What follows the pointer during a drag: an address, or files' names (one
/// file's with its icon, as its row has it; more with a stack of files), up and
/// left of the pointer, wherever in the row it was picked up, the pointer
/// holding the card at its label's bottom right corner.
///
/// gpui draws a drag's view where the dragged element was, kept at the
/// same place under the pointer: the pointer stays where in the view the
/// drag began. A row is the pane's width and the preview only its label's,
/// so drawn at the view's origin the label showed far from a pointer that
/// picked the row up at its right. The card is put against that place
/// instead, as far onto it as the pointer goes without being over the name:
/// the label's corner, across the padding from the card's. The pointer's
/// arrow points up and left from there, so it does not cover the name.
///
/// Where the drag began can be outside the row, even above or left of it:
/// a window that moves under a still pointer (as niri scrolls one into view
/// when a press focuses it) has the pointer jump that far within it, which
/// begins the drag there and then.
pub struct DragPreview {
    label: SharedString,
    /// The icon before the label, and its color.
    icon: &'static str,
    icon_color: u32,
    /// The font family of what it was picked up from: gpui draws what is dragged
    /// outside the window's own elements, and so in none of their fonts.
    font: SharedString,
    style: FilesStyle,
    /// Where the pointer is in the view: where, from the row's origin, the
    /// drag began.
    pointer: Point<Pixels>,
}

impl DragPreview {
    /// The preview of `dragged`, the drag begun `begun` into what it was
    /// picked up from. An address is shown itself, whatever text it was under.
    pub fn new(
        dragged: &Dragged,
        begun: Point<Pixels>,
        font: SharedString,
        style: FilesStyle,
    ) -> Self {
        let (label, icon, icon_color) = match dragged {
            Dragged::Files { entries, .. } => match entries.as_slice() {
                [one] => (one.name.clone(), icon_path(one), style.name_color(one.kind)),
                many => (format!("{} files", many.len()), FILES_ICON, style.text),
            },
            Dragged::Address { address, .. } => {
                let label = match address.char_indices().nth(ADDRESS_SHOWN) {
                    Some((end, _)) => format!("{}…", &address[..end]),
                    None => address.clone(),
                };
                (label, LINK_ICON, style.text)
            }
        };
        Self {
            label: label.into(),
            icon,
            icon_color,
            font,
            style,
            pointer: begun,
        }
    }
}

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let card = div()
            .flex_none()
            .whitespace_nowrap()
            .p(PADDING)
            .rounded(px(RADIUS))
            .shadow_md()
            .border_1()
            .border_color(rgb(self.style.border))
            .bg(rgb(self.style.selection))
            .font_family(self.font.clone())
            .text_color(rgb(self.style.text))
            .debug_selector(|| "drag-preview".to_string())
            .flex()
            .items_center()
            .gap(px(ICON_GAP))
            .child(
                svg()
                    .debug_selector(|| "drag-preview-icon".to_string())
                    .path(self.icon)
                    .flex_none()
                    .size(px(ICON_SIZE))
                    .text_color(rgb(self.icon_color)),
            )
            .child(self.label.clone());
        // An empty box at the card's corner, a padding past the pointer, with
        // the card against it, spilling up and left. Moved there within a box
        // of its own: the corner can be above or left of the view's origin,
        // and gpui places the view's root element itself, applying no offset
        // on it.
        let corner = self.pointer + Point::new(PADDING, PADDING);
        div().child(
            div()
                .relative()
                .left(corner.x)
                .top(corner.y)
                .size_0()
                .flex()
                .justify_end()
                .items_end()
                .child(card),
        )
    }
}
