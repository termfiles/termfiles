//! `termfiles pick`: termfiles as a file chooser, for a script, an editor,
//! or a desktop portal (xdg-desktop-portal-termfilechooser runs a wrapper,
//! `shell/termfilechooser-wrapper.sh`, that runs this).
//!
//! The window opens on a file pane, with a bar above it saying what is
//! being chosen; what is chosen is written out, a path a line, and the
//! window closes. A window closed without choosing writes nothing, and
//! `termfiles pick` exits 1. See `panels::picker` for the window's part.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// What `termfiles pick` was asked to choose.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickRequest {
    /// More than one may be chosen.
    pub multiple: bool,
    /// Folders are chosen, not files.
    pub directory: bool,
    /// A place to save to: a folder and a name, which need not exist.
    pub save: bool,
    /// Where the choice is written; standard output when `None`.
    pub output: Option<PathBuf>,
    /// Where to start: a folder, or a file (its folder, and to save, the name
    /// offered).
    pub path: Option<PathBuf>,
}

impl PickRequest {
    /// The folder the file pane starts in: `path` if it is one, its folder
    /// if it is a file or a name to save, or else the working directory.
    pub fn start_dir(&self) -> PathBuf {
        let here = || std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        let Some(path) = &self.path else {
            return here();
        };
        let path = std::path::absolute(path).unwrap_or_else(|_| path.clone());
        if path.is_dir() {
            return path;
        }
        path.parent()
            .filter(|dir| dir.is_dir())
            .map_or_else(here, Path::to_path_buf)
    }

    /// The name offered to save as: `path`'s, when it is not a folder.
    pub fn offered_name(&self) -> String {
        self.path
            .as_ref()
            .filter(|path| !path.is_dir())
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// What the bar says is being chosen.
    pub fn prompt(&self) -> &'static str {
        match (self.save, self.directory, self.multiple) {
            (true, _, _) => "Save as",
            (false, true, true) => "Choose folders",
            (false, true, false) => "Choose a folder",
            (false, false, true) => "Choose files",
            (false, false, false) => "Choose a file",
        }
    }

    /// The layout `pick` opens with when none is named: one file pane in
    /// [`Self::start_dir`], under an app id of its own, for a compositor to
    /// float it by. A pick of many has a chosen pane to its right, listing
    /// what was added.
    pub fn layout_text(&self) -> String {
        let dir = toml::Value::String(self.start_dir().to_string_lossy().into_owned());
        let files = format!("tabs = [{{ files = {{ dir = {dir} }} }}]");
        let root = if self.multiple && !self.save {
            format!(
                "split = \"horizontal\"\nchildren = [\n  {{ {files} }},\n  {{ size = \"30%\", tabs = [{{ chosen = {{}} }}] }},\n]"
            )
        } else {
            files
        };
        format!("version = 1\napp-id = \"termfiles-picker\"\n\n[root]\n{root}\n")
    }
}

/// Whether something was chosen, for the exit status once the window has
/// gone.
static CHOSEN: AtomicBool = AtomicBool::new(false);

/// Write `paths`, a line each, to `output` or standard output, and note
/// that something was chosen.
pub fn write_choice(output: Option<&Path>, paths: &[PathBuf]) -> std::io::Result<()> {
    let mut text = String::new();
    for path in paths {
        text.push_str(&path.to_string_lossy());
        text.push('\n');
    }
    match output {
        Some(output) => std::fs::write(output, text)?,
        None => {
            let mut out = std::io::stdout().lock();
            out.write_all(text.as_bytes())?;
            out.flush()?;
        }
    }
    CHOSEN.store(true, Ordering::SeqCst);
    Ok(())
}

/// Whether [`write_choice`] has written a choice.
pub fn chosen() -> bool {
    CHOSEN.load(Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::TempDir;

    #[test]
    fn it_starts_in_the_folder_given_or_the_one_a_file_is_in() {
        let dir = TempDir::new("pick-start");
        std::fs::write(dir.join("note"), "").unwrap();
        let at = |path: Option<PathBuf>| PickRequest {
            path,
            ..PickRequest::default()
        };
        assert_eq!(at(Some(dir.join("."))).start_dir(), dir.join("."));
        assert_eq!(at(Some(dir.join("note"))).start_dir(), dir.join(""));
        let save = PickRequest {
            save: true,
            ..at(Some(dir.join("new name.txt")))
        };
        assert_eq!(save.start_dir(), dir.join(""), "a name not made yet");
        assert_eq!(save.offered_name(), "new name.txt");
        assert_eq!(at(Some(dir.join("."))).offered_name(), "");
    }

    #[test]
    fn its_layout_is_one_file_pane_where_it_starts() {
        let dir = TempDir::new("pick-layout");
        let request = PickRequest {
            path: Some(dir.join("")),
            ..PickRequest::default()
        };
        let layout =
            termfiles_protocol::layout::Layout::parse(&request.layout_text(), crate::test_icons)
                .unwrap();
        assert_eq!(layout.app_id, "termfiles-picker");
        let termfiles_protocol::layout::Node::Tabs(group) = layout.root else {
            panic!("one group");
        };
        assert!(matches!(
            &group.tabs[0].pane,
            termfiles_protocol::layout::Pane::Files { dir, .. } if dir.start(&[]) == request.start_dir()
        ));
    }

    #[test]
    fn a_pick_of_many_has_a_chosen_pane_beside_its_file_pane() {
        let request = PickRequest {
            multiple: true,
            ..PickRequest::default()
        };
        let layout =
            termfiles_protocol::layout::Layout::parse(&request.layout_text(), crate::test_icons)
                .unwrap();
        let termfiles_protocol::layout::Node::Split { children, .. } = layout.root else {
            panic!("a split");
        };
        let panes: Vec<_> = children
            .iter()
            .map(|(_, node)| match node {
                termfiles_protocol::layout::Node::Tabs(group) => group.tabs[0].pane.clone(),
                termfiles_protocol::layout::Node::Split { .. } => panic!("two groups"),
            })
            .collect();
        assert!(matches!(
            panes[0],
            termfiles_protocol::layout::Pane::Files { .. }
        ));
        assert_eq!(panes[1], termfiles_protocol::layout::Pane::Chosen);
    }

    #[test]
    fn a_choice_is_written_a_path_a_line() {
        let dir = TempDir::new("pick-write");
        let out = dir.join("out");
        write_choice(Some(&out), &[dir.join("a"), dir.join("b c")]).unwrap();
        let text = std::fs::read_to_string(out).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.ends_with("b c\n"), "{text}");
        assert!(chosen());
    }
}
