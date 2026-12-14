//! The rule the crates are split by (AGENTS.md, "How the crates are
//! split"): a crate uses crates of its own kind and protocols, never one of
//! another kind, and only a UI, a joining crate or a tests crate uses gpui.
//!
//! Read from each crate's `Cargo.toml`, so a dependency added against the
//! rule fails here rather than in a review.

use std::path::{Path, PathBuf};

use toml::Table;

/// What a crate is, told by its name.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Protocol,
    Core,
    Ui,
    Joining,
    /// Tests of the whole, which no crate uses.
    Tests,
}

impl Kind {
    fn of(name: &str) -> Self {
        if name.ends_with("-protocol") {
            Self::Protocol
        } else if name.ends_with("-core") {
            Self::Core
        } else if name.ends_with("-ui") {
            Self::Ui
        } else if name.ends_with("-tests") {
            Self::Tests
        } else {
            Self::Joining
        }
    }

    /// Whether a crate of this kind may use one of `other`.
    fn may_use(self, other: Self) -> bool {
        match self {
            _ if other == Self::Tests => false,
            Self::Joining | Self::Tests => true,
            _ => other == Self::Protocol || other == self,
        }
    }

    /// Whether a crate of this kind may use gpui.
    fn may_draw(self) -> bool {
        matches!(self, Self::Ui | Self::Joining | Self::Tests)
    }
}

/// The crates of gpui, by their keys in a `Cargo.toml`.
const GPUI: [&str; 3] = ["gpui", "gpui_platform", "gpui-kit"];

struct Crate {
    name: String,
    dir: PathBuf,
    manifest: Table,
}

fn read(path: &Path) -> Table {
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    text.parse()
        .unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

fn workspace() -> Vec<Crate> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = read(&root.join("Cargo.toml"));
    let members = manifest["workspace"]["members"]
        .as_array()
        .expect("workspace.members");
    members
        .iter()
        .map(|member| {
            let dir = root.join(member.as_str().expect("a member is a path"));
            let manifest = read(&dir.join("Cargo.toml"));
            let name = manifest["package"]["name"]
                .as_str()
                .expect("package.name")
                .to_owned();
            Crate {
                name,
                dir,
                manifest,
            }
        })
        .collect()
}

/// Each dependency of `krate`'s, build and test alike, by its key.
fn dependencies(krate: &Crate) -> Vec<String> {
    ["dependencies", "dev-dependencies", "build-dependencies"]
        .iter()
        .filter_map(|table| krate.manifest.get(*table)?.as_table())
        .flat_map(|table| table.keys().cloned())
        .collect()
}

#[test]
fn each_crate_uses_only_what_its_kind_may() {
    let crates = workspace();
    let names: Vec<&str> = crates.iter().map(|it| it.name.as_str()).collect();
    let mut wrong = Vec::new();
    for krate in &crates {
        let kind = Kind::of(&krate.name);
        for dependency in dependencies(krate) {
            if names.contains(&dependency.as_str()) {
                let other = Kind::of(&dependency);
                if !kind.may_use(other) {
                    wrong.push(format!(
                        "{} ({kind:?}) uses {dependency} ({other:?})",
                        krate.name
                    ));
                }
            } else if GPUI.contains(&dependency.as_str()) && !kind.may_draw() {
                wrong.push(format!("{} ({kind:?}) uses {dependency}", krate.name));
            }
        }
    }
    assert!(wrong.is_empty(), "against the rule:\n{}", wrong.join("\n"));
}

#[test]
fn each_ui_refuses_changing_files_and_running_programs() {
    let crates = workspace();
    let missing: Vec<&str> = crates
        .iter()
        .filter(|it| Kind::of(&it.name) == Kind::Ui && !it.dir.join("clippy.toml").exists())
        .map(|it| it.name.as_str())
        .collect();
    assert!(missing.is_empty(), "no clippy.toml: {missing:?}");
}

/// The `testing` feature of `termfiles-ui` opens its panels to the window's
/// tests. Asked for anywhere else, or as more than a test's dependency, it
/// would be on in the app too.
#[test]
fn only_tests_turn_on_testing() {
    let mut wrong = Vec::new();
    for krate in &workspace() {
        for (table, dependencies) in &krate.manifest {
            let Some(dependencies) = dependencies.as_table() else {
                continue;
            };
            let allowed = Kind::of(&krate.name) == Kind::Tests && table == "dev-dependencies";
            for (dependency, asked) in dependencies {
                let testing = asked
                    .get("features")
                    .and_then(|features| features.as_array())
                    .is_some_and(|all| all.iter().any(|it| it.as_str() == Some("testing")));
                if testing && !allowed {
                    wrong.push(format!("{}: {table}.{dependency}", krate.name));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "turns on `testing`: {wrong:?}");
}

#[test]
fn kinds_are_told_by_name() {
    assert_eq!(Kind::of("termfiles-files-protocol"), Kind::Protocol);
    assert_eq!(Kind::of("termfiles-core"), Kind::Core);
    assert_eq!(Kind::of("termfiles-preview-ui"), Kind::Ui);
    assert_eq!(Kind::of("termfiles"), Kind::Joining);
    assert_eq!(Kind::of("termfiles-tests"), Kind::Tests);
    assert!(Kind::Ui.may_use(Kind::Protocol));
    assert!(!Kind::Ui.may_use(Kind::Core));
    assert!(!Kind::Core.may_use(Kind::Ui));
    assert!(Kind::Joining.may_use(Kind::Core));
    assert!(Kind::Tests.may_use(Kind::Ui));
    assert!(!Kind::Joining.may_use(Kind::Tests));
}
