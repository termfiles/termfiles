//! An application a file can be opened with, as the core finds it in the
//! desktop's `.desktop` entries, and the command that opens a file with
//! it.

use std::path::{Path, PathBuf};

/// An application a file can be opened with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopApp {
    /// The entry's desktop file id: `org.gnome.Loupe.desktop`.
    pub id: String,
    /// Its name, in the user's language where the entry has it.
    pub name: String,
    /// Its command, with field codes (`%f`) to fill in.
    pub exec: String,
    /// The types it says it opens.
    pub types: Vec<String>,
    /// Shown in menus (not `NoDisplay`): offered whether or not it is the
    /// default.
    pub listed: bool,
    /// It runs in a terminal (`Terminal=true`), which termfiles gives it.
    pub terminal: bool,
    /// The icon its entry names (`Icon=`).
    pub icon_name: Option<String>,
    /// The file of that icon, once the core has looked it up.
    pub icon: Option<PathBuf>,
}

/// The applications to offer for one file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choices {
    /// The file's type, if it could be told.
    pub file_type: Option<String>,
    /// The applications for its type, the default first.
    pub for_type: Vec<DesktopApp>,
    /// Whether the first of `for_type` is the desktop's default.
    pub has_default: bool,
    /// Every other application that opens a file, by name.
    pub others: Vec<DesktopApp>,
}

/// A string value with its escapes (`\s`, `\n`, `\t`, `\\`) undone.
pub fn unescape(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

impl DesktopApp {
    /// This application, run in a terminal.
    pub fn in_terminal(mut self) -> Self {
        self.terminal = true;
        self
    }

    /// An application as an entry would give it.
    pub fn new(id: &str, name: &str, exec: &str, types: &[&str]) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            exec: exec.into(),
            types: types.iter().map(|kind| kind.to_string()).collect(),
            listed: true,
            terminal: false,
            icon_name: None,
            icon: None,
        }
    }

    /// The command that opens `path` with this application, as program and
    /// arguments: the entry's `Exec`, split as the spec quotes it, with
    /// `%f`, `%F`, `%u` and `%U` the path and the other field codes dropped.
    pub fn command_for(&self, path: &Path) -> Result<Vec<String>, String> {
        let path = path.to_string_lossy();
        let mut argv = Vec::new();
        for word in split_exec(&unescape(&self.exec))? {
            match word.as_str() {
                "%f" | "%F" | "%u" | "%U" => argv.push(path.to_string()),
                "%i" | "%c" | "%k" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {}
                _ => {
                    let mut out = String::new();
                    let mut chars = word.chars();
                    while let Some(c) = chars.next() {
                        if c != '%' {
                            out.push(c);
                            continue;
                        }
                        match chars.next() {
                            Some('%') => out.push('%'),
                            Some('f' | 'F' | 'u' | 'U') => out.push_str(&path),
                            Some('c') => out.push_str(&self.name),
                            _ => {}
                        }
                    }
                    argv.push(out);
                }
            }
        }
        if argv.is_empty() {
            return Err(format!("{} has no command", self.name));
        }
        Ok(argv)
    }
}

/// `exec` split into words: on spaces, with double quotes holding a word
/// together and a backslash in them taking the next character as it is.
fn split_exec(exec: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => word.extend(chars.next()),
                        Some(c) => word.push(c),
                        None => return Err(format!("an unclosed quote in `{exec}`")),
                    }
                }
            }
            ' ' | '\t' => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            c => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Ok(words)
}
