//! Dragging files out of a listing, and dropping files on one.
//!
//! A row drags a [`DraggedFiles`]. Inside the window it is gpui's own drag,
//! which a pane takes by its type; leaving the window, it is handed to the
//! platform as a file drag, for another application to take (where gpui can:
//! Wayland, in gpui-pre 0.3.9). Files dragged in from outside arrive as
//! gpui's [`ExternalPaths`] instead, and a listing takes either.
//!
//! What a drop does is not the listing's business: it says where the files
//! went ([`FileDrop`]), and the application moves them.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, Context, ExternalDragPayload, ExternalPaths, FileDragPaths, IntoElement, Pixels, Point,
    Render, SharedString, Window, div, prelude::*, px, rgb, svg,
};

use crate::icon::{FILES_ICON, icon_path};
use crate::style::FilesStyle;
use crate::view::{ICON_GAP, ICON_SIZE, RADIUS};
use termfiles_files_protocol::Entry;

/// Files dragged from a file pane.
#[derive(Clone, Debug)]
pub struct DraggedFiles(pub Vec<Entry>);

impl DraggedFiles {
    pub fn paths(&self) -> Vec<PathBuf> {
        self.0.iter().map(|entry| entry.path.clone()).collect()
    }

    /// The files as the platform takes them, for a drag leaving the window.
    pub(crate) fn external(&self) -> ExternalDragPayload {
        ExternalDragPayload::Files(FileDragPaths::new(
            self.0
                .iter()
                .map(|entry| (entry.path.clone(), entry.kind.is_dir())),
        ))
    }
}

/// Files dropped on a listing: which, and the directory they were dropped
/// into — the one under the pointer, or else the one listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDrop {
    pub paths: Vec<PathBuf>,
    pub into: PathBuf,
}

/// What a listing calls when files are dropped on it.
pub(crate) type DropHandler = Rc<dyn Fn(FileDrop, &mut Window, &mut App)>;

/// Have `element` take a drop of either kind, from a pane or from outside,
/// as files dropped into `into`.
pub(crate) fn take_drops<E: InteractiveElement>(
    element: E,
    into: PathBuf,
    handler: &DropHandler,
) -> E {
    let (pane_into, pane_handler) = (into.clone(), handler.clone());
    let handler = handler.clone();
    element
        .on_drop(move |files: &DraggedFiles, window, cx| {
            let drop = FileDrop {
                paths: files.paths(),
                into: pane_into.clone(),
            };
            pane_handler(drop, window, cx);
        })
        .on_drop(move |outside: &ExternalPaths, window, cx| {
            let drop = FileDrop {
                paths: outside.paths().to_vec(),
                into: into.clone(),
            };
            handler(drop, window, cx);
        })
}

/// The room around the preview's label, which the pointer holds it by.
const PADDING: Pixels = px(10.0);

/// What follows the pointer while files are dragged: their names (one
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
pub(crate) struct DragPreview {
    label: SharedString,
    /// The icon before the label, and its color.
    icon: &'static str,
    icon_color: u32,
    style: FilesStyle,
    /// Where the pointer is in the view: where, from the row's origin, the
    /// drag began.
    pointer: Point<Pixels>,
}

impl DragPreview {
    /// The preview of `files`, the drag begun `begun` into their row.
    pub(crate) fn new(files: &DraggedFiles, begun: Point<Pixels>, style: FilesStyle) -> Self {
        let (label, icon, icon_color) = match files.0.as_slice() {
            [one] => (one.name.clone(), icon_path(one), style.name_color(one.kind)),
            many => (format!("{} files", many.len()), FILES_ICON, style.text),
        };
        Self {
            label: label.into(),
            icon,
            icon_color,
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
