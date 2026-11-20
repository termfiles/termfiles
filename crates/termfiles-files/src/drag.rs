//! Dragging files out of a listing, and dropping files on one.
//!
//! A row drags a [`DraggedFiles`]. Inside the window it is gpui's own drag,
//! which a pane takes by its type; leaving the window, it is handed to the
//! platform as a file drag, for another application to take (where gpui can:
//! Wayland, in gpui-pre 0.3.8). Files dragged in from outside arrive as
//! gpui's [`ExternalPaths`] instead, and a listing takes either.
//!
//! What a drop does is not the listing's business: it says where the files
//! went ([`FileDrop`]), and the application moves them.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, Context, ExternalDragPayload, ExternalPaths, FileDragPaths, IntoElement, Render,
    SharedString, Window, div, prelude::*, px, rgb,
};

use crate::fs::Entry;
use crate::style::FilesStyle;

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

/// What follows the pointer while files are dragged: their names.
pub(crate) struct DragPreview {
    label: SharedString,
    style: FilesStyle,
}

impl DragPreview {
    pub(crate) fn new(files: &DraggedFiles, style: FilesStyle) -> Self {
        let label = match files.0.as_slice() {
            [one] => one.name.clone(),
            many => format!("{} files", many.len()),
        };
        Self {
            label: label.into(),
            style,
        }
    }
}

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(px(4.0))
            .border_1()
            .border_color(rgb(self.style.border))
            .bg(rgb(self.style.selection))
            .text_color(rgb(self.style.text))
            .child(self.label.clone())
    }
}
