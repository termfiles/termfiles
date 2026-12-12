//! The settings as the app holds them: in a gpui global, read where they
//! are used, so a later reload only has to replace the global and repaint.
//! What they are, and reading the config file, are the protocol's and the
//! core's.

use std::sync::LazyLock;

use gpui::{App, Global};

pub use termfiles_protocol::settings::*;

/// The settings installed.
struct Installed(Settings);

impl Global for Installed {}

/// The defaults, for a context that has no settings installed (a test).
static DEFAULT: LazyLock<Settings> = LazyLock::new(Settings::default);

/// The settings in effect.
pub fn get(cx: &App) -> &Settings {
    cx.try_global::<Installed>()
        .map_or(&DEFAULT, |installed| &installed.0)
}

/// Put `settings` in effect.
pub fn install(cx: &mut App, settings: Settings) {
    cx.set_global(Installed(settings));
}
