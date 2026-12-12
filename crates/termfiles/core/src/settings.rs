//! The config file: where it is, and reading it (the settings themselves,
//! and reading their text, are `termfiles_protocol::settings`).

use std::path::{Path, PathBuf};

use termfiles_protocol::IsIcon;
use termfiles_protocol::settings::Settings;

/// termfiles' config directory: `$XDG_CONFIG_HOME/termfiles`, with
/// `~/.config` when that is unset (or not absolute, which the XDG spec says
/// to ignore). The config file and the layouts both live here.
pub fn config_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("termfiles"))
}

/// Where the config file lives: `config.toml` in [`config_dir`].
pub fn path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("config.toml"))
}

/// Read the config file, reporting every problem with it, an icon checked
/// by `is_icon`. A missing file is the defaults, and no problem.
pub fn load(path: &Path, is_icon: IsIcon) -> (Settings, Vec<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let (settings, problems) = Settings::parse(&text, is_icon);
            let problems = problems
                .into_iter()
                .map(|problem| format!("{}: {problem}", path.display()))
                .collect();
            (settings, problems)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (Settings::default(), Vec::new()),
        Err(err) => (
            Settings::default(),
            vec![format!("{}: cannot read it: {err}", path.display())],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_the_defaults_and_no_problem() {
        let dir = std::env::temp_dir().join("termfiles-settings-test-missing");
        let (settings, problems) = load(&dir.join("config.toml"), crate::test_icons);
        assert_eq!(settings, Settings::default());
        assert!(problems.is_empty());
    }
}
