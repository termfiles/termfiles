//! What a pane does with something dropped on it, put the same way for every
//! kind of pane: each says what it takes ([`TakesDrops::TAKES`]), which is
//! also what it is outlined for, and is handed the drop with where it was
//! dragged from ([`Dropped::from`]), by which it may act differently.
//!
//! What can be dragged is `termfiles_files_ui`'s [`Dragged`](termfiles_files_ui::Dragged),
//! and files from another application. A pane that takes none of it implements
//! nothing.
//!
//! - A file pane ([`FilesPanel`]) takes files: moved or copied into the folder
//!   they are dropped on, or from a terminal or a places pane, only gone to.
//! - A terminal ([`TerminalPanel`]) takes files and addresses, and types them.
//! - A preview ([`PreviewPanel`]) takes files, and shows the first.
//! - A places pane ([`PlacesPanel`]) takes files, and lists the folders, or
//!   moves one of its own in the list.
//!
//! A file pane's listing hears its drops itself, as it knows which row they
//! are over; the others put a [`drop_area`] over what they show.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Context, IntoElement, Window, div, rgb};
use termfiles_files_ui::{Carried, CarriedKind, Dropped, Origin, mark_drops, take_drops};

use super::files::FilesPanel;
use super::places::PlacesPanel;
use super::preview::PreviewPanel;
use super::terminal::TerminalPanel;

/// A pane that takes what is dropped on it.
pub trait TakesDrops: Sized + 'static {
    /// What it takes. Anything else does nothing when dropped on it.
    const TAKES: &'static [CarriedKind];

    /// Something it takes was dropped on it.
    fn take_drop(&mut self, dropped: Dropped, window: &mut Window, cx: &mut Context<Self>);
}

/// Lies over the whole of pane `P`, which it hands the drops, and draws a
/// line around it while something it takes is dragged there. It is over what
/// the pane shows, since a border of the pane's own would take a pixel off a
/// terminal's grid; every other event goes through it.
pub fn drop_area<P: TakesDrops>(cx: &mut Context<P>) -> impl IntoElement + use<P> {
    let ring = crate::settings::get(cx).theme.files_directory;
    let pane = cx.weak_entity();
    let area = div()
        .absolute()
        .inset_0()
        .border_1()
        .border_color(gpui::transparent_black());
    let area = mark_drops(area, P::TAKES, move |style| style.border_color(rgb(ring)));
    let handler = move |dropped, window: &mut Window, cx: &mut App| {
        let _ = pane.update(cx, |pane, cx| pane.take_drop(dropped, window, cx));
    };
    take_drops(area, P::TAKES, None, Rc::new(handler))
}

impl TakesDrops for FilesPanel {
    const TAKES: &'static [CarriedKind] = &[CarriedKind::Files];

    fn take_drop(&mut self, dropped: Dropped, window: &mut Window, cx: &mut Context<Self>) {
        let Carried::Files(paths) = dropped.what else {
            return;
        };
        if !dropped.from.files_are_moved() {
            if let Some(path) = paths.first() {
                self.go_to_dropped(path, window, cx);
            }
            return;
        }
        let into = dropped.into.unwrap_or_else(|| self.cwd(cx));
        let workspace = self.workspace.clone();
        // Once this panel is done: the workspace looks at its panels.
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.drop_files(paths, into, window, cx);
            });
        });
    }
}

impl TakesDrops for TerminalPanel {
    const TAKES: &'static [CarriedKind] = &[CarriedKind::Files, CarriedKind::Address];

    fn take_drop(&mut self, dropped: Dropped, window: &mut Window, cx: &mut Context<Self>) {
        if self.slipped_click(window, cx) {
            return;
        }
        match dropped.what {
            Carried::Files(paths) => self.type_paths(&paths, window, cx),
            // Quoted just as a path is.
            Carried::Address(address) => self.type_paths(&[address.into()], window, cx),
        }
    }
}

impl TakesDrops for PreviewPanel {
    const TAKES: &'static [CarriedKind] = &[CarriedKind::Files];

    fn take_drop(&mut self, dropped: Dropped, _window: &mut Window, cx: &mut Context<Self>) {
        if let Carried::Files(paths) = dropped.what
            && let Some(path) = paths.into_iter().next()
        {
            self.show(path, cx);
        }
    }
}

impl TakesDrops for PlacesPanel {
    const TAKES: &'static [CarriedKind] = &[CarriedKind::Files];

    fn take_drop(&mut self, dropped: Dropped, window: &mut Window, cx: &mut Context<Self>) {
        let Carried::Files(paths) = dropped.what else {
            return;
        };
        match dropped.from {
            Origin::Places => self.move_place(&paths, window, cx),
            _ => self.add(paths, window, cx),
        }
    }
}
