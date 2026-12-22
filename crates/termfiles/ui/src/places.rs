//! The folders a places pane lists (see `panels::places`), as the core
//! says them, in a gpui global, beside the settings: every places pane shows
//! the same.

use gpui::{App, Global};
use termfiles_protocol::work::Command;

pub use termfiles_protocol::places::{Edit, Listed, Place};

/// The places installed.
struct Installed(Listed);

impl Global for Installed {}

/// The places to list; none where none were installed (a test that does
/// not ask for them).
pub fn get(cx: &App) -> &[Place] {
    cx.try_global::<Installed>()
        .map_or(&[], |installed| &installed.0.places)
}

/// Whether the places were edited in the window, and so can be reset to
/// those the config file says.
pub fn edited(cx: &App) -> bool {
    cx.try_global::<Installed>()
        .is_some_and(|installed| installed.0.edited)
}

/// List `listed` in every places pane.
pub fn install(cx: &mut App, listed: Listed) {
    cx.set_global(Installed(listed));
    cx.refresh_windows();
}

/// Have the core do `edit`, and list what comes of it; or why it was not
/// done.
pub fn edit(edit: Edit, cx: &mut App) -> Result<(), String> {
    let core = crate::work::Core::get(cx);
    let listed = core.ask(|answer| Command::EditPlaces(edit, answer))?;
    install(cx, listed);
    Ok(())
}
