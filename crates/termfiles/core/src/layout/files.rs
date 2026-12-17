//! Layout files: the directory they are in, finding one by name or path,
//! listing them, and writing one back.

use std::path::{Path, PathBuf};

use termfiles_files_core::{expand_user_path, home_dir};
use termfiles_protocol::IsIcon;

use super::*;

/// Where layouts live: `$XDG_CONFIG_HOME/termfiles/layouts`.
pub fn layouts_dir() -> Option<PathBuf> {
    settings::config_dir().map(|dir| dir.join("layouts"))
}

/// A layout's name must be a plain file name, not a path.
fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) {
        Err(format!(
            "{name:?} is not a layout name: it has to be a plain name, like `terminal`"
        ))
    } else {
        Ok(())
    }
}

fn read(path: &Path, is_icon: IsIcon) -> Result<(Layout, Source), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    let layout = Layout::parse(&text, is_icon, home_dir().as_deref())
        .map_err(|err| format!("{}: {err}", path.display()))?;
    let source = Source {
        path: Some(path.to_owned()),
        text,
    };
    Ok((layout, source))
}

/// The layout to start with, and where it came from.
///
/// `name` is a layout's name, or a path to a layout file when it has a `/`
/// in it (`./mine.toml`, `~/layouts/x.toml`) — a name cannot, so the two
/// never meet. Either one has to exist and be valid. With neither,
/// `default.toml` is used if there is one (and has to be valid too: it is
/// still the user's), and the built-in layout otherwise. An icon is checked
/// by `is_icon`.
pub fn resolve(
    name: Option<&str>,
    dir: Option<&Path>,
    is_icon: IsIcon,
) -> Result<(Layout, Source), String> {
    match name {
        Some(path) if path.contains('/') => {
            // `~` for a path the shell did not expand, as when it was quoted.
            let path = expand_user_path(path, home_dir().as_deref());
            if !path.is_file() {
                return Err(format!("there is no layout file at {}", path.display()));
            }
            read(&path, is_icon)
        }
        Some(name) => {
            check_name(name)?;
            let dir = dir.ok_or("no config directory: set XDG_CONFIG_HOME or HOME")?;
            let path = dir.join(format!("{name}.toml"));
            if !path.is_file() {
                return Err(format!(
                    "there is no layout named {name:?} (looked for {})",
                    path.display()
                ));
            }
            read(&path, is_icon)
        }
        None => match dir.map(|dir| dir.join("default.toml")) {
            Some(path) if path.is_file() => read(&path, is_icon),
            path => Ok((
                Layout::parse(BUILTIN, is_icon, home_dir().as_deref())
                    .expect("the built-in layout is valid"),
                Source {
                    path,
                    text: BUILTIN.trim_start().to_string(),
                },
            )),
        },
    }
}

/// The names of the layouts there are, sorted.
pub fn list(dir: &Path) -> Result<Vec<String>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("cannot read {}: {err}", dir.display())),
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml") && path.is_file())
        .filter_map(|path| Some(path.file_stem()?.to_str()?.to_owned()))
        .collect();
    names.sort();
    Ok(names)
}

/// The file a layout named `name` is saved to, in `dir`.
pub fn path_for_name(dir: &Path, name: &str) -> Result<PathBuf, String> {
    check_name(name)?;
    Ok(dir.join(format!("{name}.toml")))
}

/// Write a layout file, replacing what is there in one step: a crash halfway
/// leaves the old file, not half of the new one.
pub fn write(path: &Path, text: &str) -> Result<(), String> {
    let fail = |err: std::io::Error| format!("cannot write {}: {err}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let temp = path.with_file_name(format!(".{name}.saving"));
    std::fs::write(&temp, text).map_err(fail)?;
    std::fs::rename(&temp, path).map_err(|err| {
        let _ = std::fs::remove_file(&temp);
        fail(err)
    })
}
