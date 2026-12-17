//! `termfiles config check` and `termfiles layout check`: a file checked as
//! a start would check it, without starting, for a file made ahead of time
//! (by the flake's `lib`, at build time) to be refused then rather than when
//! termfiles next starts.
//!
//! The keymap rows are checked too, which a start can do only once the app
//! is up: an action is looked up among every one gpui knows of
//! ([`RegisteredActions`]), with no app. A config's rows are held to the
//! layout's standard here, refused rather than skipped, as a file being
//! checked is better told of each.

use std::path::Path;

use termfiles_core::layout;
use termfiles_ui::is_icon;
use termfiles_ui::keymap::{self, Binding, RegisteredActions};

/// What is wrong with the config file at `path`, each with where it is.
pub fn config(path: &Path) -> Vec<String> {
    let path = termfiles_files_core::expand_user_path(
        &path.to_string_lossy(),
        termfiles_files_core::home_dir().as_deref(),
    );
    if !path.is_file() {
        return vec![format!("there is no config file at {}", path.display())];
    }
    // Its own problems say the file already.
    let (settings, problems) = termfiles_core::settings::load(&path, is_icon);
    let at = path.display();
    problems
        .into_iter()
        .chain(keymap_problems(&settings.keymap).map(|problem| format!("{at}: {problem}")))
        .collect()
}

/// What is wrong with each of `layouts`, a name or a path as `--layout`
/// takes, each with where it is.
pub fn layouts(layouts: &[String]) -> Vec<String> {
    let dir = layout::layouts_dir();
    layouts
        .iter()
        .flat_map(|name| {
            match layout::resolve(Some(name), dir.as_deref(), is_icon) {
                // The message names the file already.
                Err(err) => vec![err],
                Ok((layout, source)) => {
                    let at = source
                        .path
                        .map_or_else(|| name.clone(), |path| path.display().to_string());
                    keymap_problems(&layout.keymap)
                        .map(|problem| format!("{at}: {problem}"))
                        .collect()
                }
            }
        })
        .collect()
}

/// The keymap rows of `rows` that cannot be bound, and why.
fn keymap_problems(rows: &[Binding]) -> impl Iterator<Item = String> + use<> {
    let (_, errors) = keymap::load(rows, &RegisteredActions::gather());
    errors.into_iter().map(|error| {
        format!(
            "keymap `{}` → `{}` in {}: {}",
            error.binding.keys,
            error.binding.runs(),
            error.binding.context,
            error.reason
        )
    })
}

/// Say each of `problems` and exit 1 if there are any; say nothing if not.
pub fn report(problems: &[String]) {
    if problems.is_empty() {
        return;
    }
    for problem in problems {
        eprintln!("termfiles: {problem}");
    }
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use crate::scratch::TempDir;

    #[test]
    fn a_config_is_checked_keymap_rows_and_all() {
        let dir = TempDir::new("check-config");
        let good = dir.join("good.toml");
        std::fs::write(
            &good,
            "[files]\nvim-keys = true\n\n[[keymap]]\nkeys = \"ctrl-w\"\naction = \"workspace::ClosePanel\"\ncontext = \"Workspace\"\nargs = { pane = \"shell\" }\n",
        )
        .unwrap();
        assert_eq!(super::config(&good), Vec::<String>::new());

        let bad = dir.join("bad.toml");
        std::fs::write(
            &bad,
            "[files]\nbogus = 1\n\n[[keymap]]\nkeys = \"ctrl-q\"\naction = \"workspace::NoSuch\"\ncontext = \"Workspace\"\n",
        )
        .unwrap();
        let problems = super::config(&bad);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].contains("`files.bogus`"), "{problems:?}");
        assert!(problems[1].contains("workspace::NoSuch"), "{problems:?}");

        let missing = super::config(&dir.join("none.toml"));
        assert!(
            missing[0].contains("there is no config file"),
            "{missing:?}"
        );
    }

    #[test]
    fn layouts_are_checked_each_by_its_path() {
        let dir = TempDir::new("check-layouts");
        let good = dir.join("good.toml");
        std::fs::write(&good, "version = 1\n[root]\ntabs = [{ files = {} }]\n").unwrap();
        let bad_keys = dir.join("keys.toml");
        std::fs::write(
            &bad_keys,
            "version = 1\n[root]\ntabs = [{ files = {} }]\n\n[[keymap]]\nkeys = \"ctrl-q\"\naction = \"files::NoSuch\"\ncontext = \"Files\"\n",
        )
        .unwrap();
        let not_a_layout = dir.join("config.toml");
        std::fs::write(&not_a_layout, "[files]\nvim-keys = true\n").unwrap();
        let path = |path: std::path::PathBuf| path.display().to_string();

        assert_eq!(super::layouts(&[path(good.clone())]), Vec::<String>::new());
        let problems = super::layouts(&[path(good), path(bad_keys), path(not_a_layout)]);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].contains("files::NoSuch"), "{problems:?}");
        assert!(
            problems[1].contains("unknown field `files`"),
            "{problems:?}"
        );
    }
}
