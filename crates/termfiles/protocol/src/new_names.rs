//! New names for what would land on a name already taken: `[name-taken]`'s
//! `new-name`, a pattern of `{name}`, `{number}` and `{extension}`.
//!
//! A name is cut into its name and its extension the way a person would
//! read it: `report.txt` is `report` and `.txt`, `photos.tar.gz` is
//! `photos` and `.tar.gz` (an archive's whole ending), and a folder, or a
//! name starting with its only `.` (`.bashrc`), has no extension. So the
//! default pattern, `{name} ({number}){extension}`, gives `report (2).txt`
//! and `photos (2).tar.gz`. The numbers start at 2: the one taken is the
//! first.

use std::path::{Path, PathBuf};

/// The pattern a new name is made from. Holds `{number}`, so each number
/// gives another name; and no `/`, so each is a name in the same folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamePattern {
    parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Text(String),
    Name,
    Number,
    Extension,
}

impl Default for NamePattern {
    fn default() -> Self {
        Self::parse(DEFAULT_PATTERN).expect("the default pattern parses")
    }
}

/// `new-name`'s default.
pub const DEFAULT_PATTERN: &str = "{name} ({number}){extension}";

impl NamePattern {
    /// Read a pattern, or say what is wrong with it. `{{` and `}}` are a
    /// brace of their own.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut parts = Vec::new();
        let mut literal = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '{' if chars.peek() == Some(&'{') => {
                    chars.next();
                    literal.push('{');
                }
                '}' if chars.peek() == Some(&'}') => {
                    chars.next();
                    literal.push('}');
                }
                '{' => {
                    let mut word = String::new();
                    loop {
                        match chars.next() {
                            Some('}') => break,
                            Some(c) => word.push(c),
                            None => return Err(format!("“{{{word}” is not closed with }}")),
                        }
                    }
                    let part = match word.as_str() {
                        "name" => Part::Name,
                        "number" => Part::Number,
                        "extension" => Part::Extension,
                        other => {
                            return Err(format!(
                                "{{{other}}} is not one of {{name}}, {{number}} and {{extension}}"
                            ));
                        }
                    };
                    if !literal.is_empty() {
                        parts.push(Part::Text(std::mem::take(&mut literal)));
                    }
                    parts.push(part);
                }
                '}' => return Err("a } with no { before it (write }} for one)".into()),
                '/' => return Err("a name has no / in it".into()),
                c => literal.push(c),
            }
        }
        if !literal.is_empty() {
            parts.push(Part::Text(literal));
        }
        if !parts.contains(&Part::Number) {
            return Err("it needs {number}, to give another name each time".into());
        }
        Ok(Self { parts })
    }

    /// The name number `n` gives for `name` (a folder's, if `is_dir`).
    pub fn apply(&self, name: &str, is_dir: bool, n: usize) -> String {
        let (stem, extension) = split_name(name, is_dir);
        self.parts
            .iter()
            .map(|part| match part {
                Part::Text(text) => text.clone(),
                Part::Name => stem.to_string(),
                Part::Number => n.to_string(),
                Part::Extension => extension.to_string(),
            })
            .collect()
    }

    /// The first free path the pattern gives for `wanted`'s name, in its
    /// folder, `taken` saying which are not.
    pub fn free(&self, wanted: &Path, is_dir: bool, taken: impl Fn(&Path) -> bool) -> PathBuf {
        let name = wanted.file_name().unwrap_or_default().to_string_lossy();
        (2..)
            .map(|n| wanted.with_file_name(self.apply(&name, is_dir, n)))
            .find(|path| !taken(path))
            .expect("some number is free")
    }
}

/// `name` as its name and its extension (with its `.`); see the module.
pub fn split_name(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    let stem = crate::archive_names::archive_stem(Path::new(name));
    if stem.len() < name.len() && !stem.is_empty() {
        return name.split_at(stem.len());
    }
    (name, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_extensions_as_a_person_reads_them() {
        assert_eq!(split_name("report.txt", false), ("report", ".txt"));
        assert_eq!(split_name("photos.tar.gz", false), ("photos", ".tar.gz"));
        assert_eq!(split_name("v1.2", true), ("v1.2", ""), "a folder");
        assert_eq!(split_name(".bashrc", false), (".bashrc", ""));
        assert_eq!(split_name(".config.toml", false), (".config", ".toml"));
        assert_eq!(split_name("Makefile", false), ("Makefile", ""));
    }

    #[test]
    fn the_default_numbers_before_the_extension() {
        let pattern = NamePattern::default();
        assert_eq!(pattern.apply("report.txt", false, 2), "report (2).txt");
        assert_eq!(
            pattern.apply("photos.tar.gz", false, 3),
            "photos (3).tar.gz"
        );
        assert_eq!(pattern.apply("docs", true, 2), "docs (2)");
    }

    #[test]
    fn a_pattern_of_its_own() {
        let pattern = NamePattern::parse("{name}_copy{number}{extension}").unwrap();
        assert_eq!(pattern.apply("a.txt", false, 2), "a_copy2.txt");
        let braces = NamePattern::parse("{{{name}}}-{number}").unwrap();
        assert_eq!(braces.apply("a.txt", false, 4), "{a}-4");
    }

    #[test]
    fn what_a_pattern_cannot_be() {
        for (text, says) in [
            ("{name} copy{extension}", "{number}"),
            ("{name}/{number}", "/"),
            ("{name} ({n})", "{n}"),
            ("{name", "not closed"),
            ("{number}}", "no {"),
        ] {
            let err = NamePattern::parse(text).unwrap_err();
            assert!(err.contains(says), "{text}: {err}");
        }
    }

    #[test]
    fn the_first_free_number() {
        let taken = |path: &Path| {
            let name = path.file_name().unwrap().to_string_lossy();
            name == "a (2).txt" || name == "a (3).txt"
        };
        let free = NamePattern::default().free(Path::new("/x/a.txt"), false, taken);
        assert_eq!(free, Path::new("/x/a (4).txt"));
    }
}
