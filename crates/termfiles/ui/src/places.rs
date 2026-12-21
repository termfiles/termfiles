//! The folders a places pane lists (see `panels::places`), as the app's
//! joining crate had the core make them of the config file: in a gpui
//! global, beside the settings.

use gpui::{App, Global};

pub use termfiles_protocol::places::Place;

/// The places installed.
struct Installed(Vec<Place>);

impl Global for Installed {}

/// The places to list; none where none were installed (a test that does
/// not ask for them).
pub fn get(cx: &App) -> &[Place] {
    cx.try_global::<Installed>()
        .map_or(&[], |installed| &installed.0)
}

/// List `places` in every places pane.
pub fn install(cx: &mut App, places: Vec<Place>) {
    cx.set_global(Installed(places));
}
