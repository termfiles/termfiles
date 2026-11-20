//! Starting a shell with termfiles' script, so its linked panes can move it.
//!
//! nushell, bash, zsh and fish each have a script in `shell/`, built into the
//! binary, implementing the protocol in `panels::link::ShellCd`. A terminal
//! running one of them starts it so that the script runs, without the user's
//! own config having to change. Each runs the user's config first and the
//! script last, the one order fish allows:
//!
//! - nushell: `--config` naming a config that sources the user's `config.nu`
//!   and then the script.
//! - bash: `--rcfile` naming an rc file that sources the user's `~/.bashrc`
//!   and then the script.
//! - zsh: `ZDOTDIR` pointing at a `.zshenv` and `.zshrc` of termfiles', which
//!   read the user's as zsh would have, put `ZDOTDIR` back, and then source
//!   the script. A login zsh would miss the user's `.zprofile` and `.zlogin`;
//!   a terminal's is not one.
//! - fish: `--init-command` sourcing the script, which fish runs after the
//!   user's config.
//!
//! Last also means a config that sets the key bindings wholesale at startup
//! cannot undo the script's.
//!
//! The files are written on a shell's first use in a run, to termfiles'
//! runtime directory, under fixed names, so a run overwrites what an earlier
//! one left instead of adding to it. Without a runtime directory nothing is
//! written and the shell starts as usual: a link could not reach it anyway.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The key that makes a shell running its script ask for a waiting directory:
/// F17 (`CSI 34 ~`), which each script binds. Nothing types it by accident.
pub const CD_KEY: &str = "\x1b[34~";

/// A shell termfiles has a script for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shell {
    Nushell,
    Bash,
    Zsh,
    Fish,
}

/// How to start a program: its arguments, and the environment variables it
/// needs beyond what it inherits.
#[derive(Clone, Debug, Default)]
pub struct Start {
    pub args: Vec<String>,
    pub env: Vec<(&'static str, OsString)>,
}

/// Where the user's own config is, for the shells whose config termfiles
/// reads in place of the shell itself.
#[derive(Debug, Default)]
struct UserConfig {
    /// The user's `config.nu`, if there is one.
    nushell: Option<PathBuf>,
    /// The `ZDOTDIR` termfiles was given, if any.
    zdotdir: Option<PathBuf>,
}

impl UserConfig {
    fn find() -> Self {
        Self {
            nushell: nushell_user_config(),
            zdotdir: std::env::var_os("ZDOTDIR")
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from),
        }
    }
}

impl Shell {
    const ALL: [Shell; 4] = [Shell::Nushell, Shell::Bash, Shell::Zsh, Shell::Fish];

    /// The shell `program` is, by its file name: `nu`, `bash`, `zsh`, `fish`.
    fn of(program: &str) -> Option<Self> {
        let name = Path::new(program).file_name()?.to_str()?;
        match name {
            "nu" => Some(Self::Nushell),
            "bash" => Some(Self::Bash),
            "zsh" => Some(Self::Zsh),
            "fish" => Some(Self::Fish),
            _ => None,
        }
    }

    /// The script, as `shell/` has it, and the name it is written under.
    fn script(self) -> (&'static str, &'static str) {
        match self {
            Self::Nushell => ("termfiles.nu", include_str!("../../../shell/termfiles.nu")),
            Self::Bash => (
                "termfiles.bash",
                include_str!("../../../shell/termfiles.bash"),
            ),
            Self::Zsh => (
                "termfiles.zsh",
                include_str!("../../../shell/termfiles.zsh"),
            ),
            Self::Fish => (
                "termfiles.fish",
                include_str!("../../../shell/termfiles.fish"),
            ),
        }
    }

    /// Write what this shell needs into `dir`, and how to start it so that it
    /// runs `user`'s config and then the script.
    fn prepare(self, dir: &Path, user: &UserConfig) -> std::io::Result<Start> {
        std::fs::create_dir_all(dir)?;
        let (name, text) = self.script();
        let script = dir.join(name);
        std::fs::write(&script, text)?;
        let with_args = |args: Vec<String>| Start {
            args,
            env: Vec::new(),
        };
        Ok(match self {
            Self::Nushell => {
                let config = dir.join("config.nu");
                std::fs::write(&config, nushell_config(&script, user.nushell.as_deref()))?;
                with_args(vec!["--config".into(), config.display().to_string()])
            }
            Self::Bash => {
                let rc = dir.join("bashrc");
                std::fs::write(&rc, bash_rc(&script))?;
                with_args(vec!["--rcfile".into(), rc.display().to_string()])
            }
            Self::Zsh => {
                let zdotdir = dir.join("zsh");
                std::fs::create_dir_all(&zdotdir)?;
                let (zshenv, zshrc) = zsh_startup(&zdotdir, &script, user.zdotdir.as_deref());
                std::fs::write(zdotdir.join(".zshenv"), zshenv)?;
                std::fs::write(zdotdir.join(".zshrc"), zshrc)?;
                Start {
                    args: Vec::new(),
                    env: vec![("ZDOTDIR", zdotdir.into_os_string())],
                }
            }
            Self::Fish => with_args(vec![
                "--init-command".into(),
                format!("source {}", posix_string(&script)),
            ]),
        })
    }
}

/// How to start `program`: a shell termfiles has a script for, so that it
/// runs it; anything else, as it is.
pub fn start_for(program: &str) -> Start {
    static STARTS: [OnceLock<Start>; 4] = [const { OnceLock::new() }; 4];
    let Some(shell) = Shell::of(program) else {
        return Start::default();
    };
    let slot = Shell::ALL
        .iter()
        .position(|each| *each == shell)
        .unwrap_or_default();
    STARTS[slot]
        .get_or_init(|| {
            let Some(dir) = crate::ipc::socket_dir() else {
                return Start::default();
            };
            shell
                .prepare(&dir.join("shells"), &UserConfig::find())
                .inspect_err(|err| {
                    log::warn!("cannot prepare {shell:?} in {}: {err}", dir.display())
                })
                .unwrap_or_default()
        })
        .clone()
}

/// `paths` as typed on `program`'s command line for files dropped on its
/// terminal: each quoted as that shell needs (see [`quote_path`]) and
/// followed by a space, ready for the next word.
pub fn typed_paths(program: &str, paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| quote_path(program, path) + " ")
        .collect()
}

/// `path` as `program` would read it typed on its command line: as it is
/// when nothing in it means anything to a shell, else quoted the way that
/// shell quotes (a shell termfiles does not know is taken to be POSIX).
fn quote_path(program: &str, path: &Path) -> String {
    let text = path.display().to_string();
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || "/._-+,:@%".contains(c));
    if plain {
        text
    } else if Shell::of(program) == Some(Shell::Nushell) {
        nu_string(path)
    } else {
        posix_string(path)
    }
}

/// nushell's config: the user's config, if there is one, then the script.
fn nushell_config(script: &Path, user: Option<&Path>) -> String {
    let mut text =
        String::from("# Written by termfiles for the nushell it starts; see its README.\n");
    if let Some(user) = user {
        text.push_str(&format!("source {}\n", nu_string(user)));
    }
    text.push_str(&format!("source {}\n", nu_string(script)));
    text
}

/// bash's rc file: the user's `~/.bashrc`, if there is one (which bash would
/// have read itself without `--rcfile`), then the script.
fn bash_rc(script: &Path) -> String {
    format!(
        "# Written by termfiles for the bash it starts; see its README.\n\
         [ -f ~/.bashrc ] && . ~/.bashrc\n\
         . {}\n",
        posix_string(script)
    )
}

/// zsh's `.zshenv` and `.zshrc`, in `ours`, where `ZDOTDIR` points.
///
/// zsh reads both from `ZDOTDIR`. The `.zshenv` puts back the user's
/// `ZDOTDIR` (`user`, or none, meaning the home), reads their `.zshenv`, which
/// may set `ZDOTDIR` itself, then remembers the result and points zsh at
/// `ours` again. The `.zshrc` puts the remembered `ZDOTDIR` back, so the shell
/// and what it starts see the user's, and reads their `.zshrc` and then the
/// script.
fn zsh_startup(ours: &Path, script: &Path, user: Option<&Path>) -> (String, String) {
    let header = "# Written by termfiles for the zsh it starts; see its README.\n";
    let restore = match user {
        Some(user) => format!("ZDOTDIR={}\n", posix_string(user)),
        None => "unset ZDOTDIR\n".into(),
    };
    let zshenv = format!(
        "{header}{restore}\
         [[ -f ${{ZDOTDIR:-$HOME}}/.zshenv ]] && source ${{ZDOTDIR:-$HOME}}/.zshenv\n\
         [[ -v ZDOTDIR ]] && termfiles_zdotdir=$ZDOTDIR\n\
         ZDOTDIR={}\n",
        posix_string(ours)
    );
    let zshrc = format!(
        "{header}\
         if [[ -v termfiles_zdotdir ]]; then ZDOTDIR=$termfiles_zdotdir; else unset ZDOTDIR; fi\n\
         unset termfiles_zdotdir\n\
         [[ -f ${{ZDOTDIR:-$HOME}}/.zshrc ]] && source ${{ZDOTDIR:-$HOME}}/.zshrc\n\
         source {}\n",
        posix_string(script)
    );
    (zshenv, zshrc)
}

/// The user's `config.nu`, where nushell looks for it, if it is there:
/// `$XDG_CONFIG_HOME/nushell/config.nu`, else `~/.config/nushell/config.nu`.
///
/// The path is kept as it is, not resolved, so a config managed as a link
/// (home-manager's, into the Nix store) is followed to wherever it points at
/// the time.
fn nushell_user_config() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| termfiles_files::home_dir().map(|home| home.join(".config")))?;
    Some(base.join("nushell").join("config.nu")).filter(|path| path.exists())
}

/// `path` as a nushell string literal: a raw string, so nothing in it is an
/// escape, long enough a delimiter that the path cannot end it.
fn nu_string(path: &Path) -> String {
    let path = path.display().to_string();
    let mut hashes = String::from("#");
    while path.contains(&format!("'{hashes}")) {
        hashes.push('#');
    }
    format!("r{hashes}'{path}'{hashes}")
}

/// `path` single-quoted, for bash, zsh and fish, each `'` in it written so as to
/// close the quote, give the `'` and reopen.
///
/// fish also takes `\'` inside single quotes, but it reads `'\''` the same
/// way as bash, so one form serves both.
fn posix_string(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_quoted_only_when_it_needs_to_be_and_as_its_shell_quotes() {
        assert_eq!(
            quote_path("bash", Path::new("/tmp/a-b_c.txt")),
            "/tmp/a-b_c.txt"
        );
        assert_eq!(quote_path("zsh", Path::new("/tmp/a b")), "'/tmp/a b'");
        assert_eq!(
            quote_path("/bin/sh", Path::new("/tmp/it's")),
            r"'/tmp/it'\''s'"
        );
        assert_eq!(quote_path("fish", Path::new("/tmp/$x")), "'/tmp/$x'");
        assert_eq!(quote_path("nu", Path::new("/tmp/it's")), "r#'/tmp/it's'#");
    }

    #[test]
    fn dropped_paths_are_typed_each_followed_by_a_space() {
        let paths = [PathBuf::from("/a"), PathBuf::from("/b c")];
        assert_eq!(typed_paths("bash", &paths), "/a '/b c' ");
    }

    #[test]
    fn a_shell_is_known_by_its_file_name() {
        assert_eq!(Shell::of("nu"), Some(Shell::Nushell));
        assert_eq!(
            Shell::of("/run/current-system/sw/bin/bash"),
            Some(Shell::Bash)
        );
        assert_eq!(Shell::of("/usr/bin/fish"), Some(Shell::Fish));
        assert_eq!(Shell::of("zsh"), Some(Shell::Zsh));
        assert_eq!(Shell::of("/bin/sh"), None);
        assert_eq!(Shell::of("nushell-wrapper"), None);
        let start = start_for("/bin/sh");
        assert!(start.args.is_empty() && start.env.is_empty());
    }

    /// The user's config comes first, then the script, each as a literal
    /// nothing in the path can break out of.
    #[test]
    fn the_configs_source_the_users_then_the_script() {
        let text = nushell_config(
            Path::new("/run/termfiles/shells/termfiles.nu"),
            Some(Path::new("/home/me/it's here/config.nu")),
        );
        let sources: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("source"))
            .collect();
        assert_eq!(
            sources,
            [
                "source r#'/home/me/it's here/config.nu'#",
                "source r#'/run/termfiles/shells/termfiles.nu'#",
            ]
        );
        assert_eq!(nu_string(Path::new("/a'#b")), "r##'/a'#b'##");
        assert!(!nushell_config(Path::new("/s.nu"), None).contains("config.nu"));

        let rc = bash_rc(Path::new("/it's/termfiles.bash"));
        let lines: Vec<&str> = rc.lines().skip(1).collect();
        assert_eq!(
            lines,
            [
                "[ -f ~/.bashrc ] && . ~/.bashrc",
                r". '/it'\''s/termfiles.bash'",
            ]
        );
    }
}

/// Each shell, started as a terminal starts it, through a real pty: it says
/// it takes part, and F17 moves it to where `take-cd` says, keeping what is
/// typed on the line. `TERMFILES_BIN` is a stand-in that records what it was
/// sent and answers `take-cd`, so this covers the scripts and the key, not
/// the socket (which `ipc`'s tests do). A shell that is not installed is
/// skipped.
#[cfg(all(test, target_os = "linux"))]
mod real_shells {
    use std::time::{Duration, Instant};

    use termfiles_terminal::Size;
    use termfiles_terminal::pane::TerminalPane;

    use super::*;

    fn screen(pane: &TerminalPane) -> String {
        let screen = pane.screen();
        let screen = screen.lock().expect("screen lock");
        (0..screen.rows)
            .map(|row| {
                screen
                    .row(row)
                    .iter()
                    .map(|cell| cell.text_or_space())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn until(pane: &mut TerminalPane, done: impl Fn(&TerminalPane) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            pane.pump();
            if done(pane) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    /// Whether `program` runs, and for bash, has readline (`bind`), without
    /// which it does not take part.
    fn usable(shell: Shell, program: &str) -> bool {
        let mut command = std::process::Command::new(program);
        match shell {
            Shell::Bash => command.args(["-c", "type bind"]),
            _ => command.arg("--version"),
        };
        command.output().is_ok_and(|output| output.status.success())
    }

    /// How a test talks to one shell.
    struct Case {
        shell: Shell,
        /// Where to find it, the first usable one taken.
        candidates: &'static [&'static str],
        /// The user's own config: each file's path under the home, and what
        /// is in it. It sets `USERCFG`, so its having run shows.
        user: &'static [(&'static str, &'static str)],
        /// A command printing `user=` and `USERCFG`.
        show_user: &'static str,
    }

    /// Run the shell as a terminal would, with a user config of the test's
    /// own, and check the protocol end to end: the user's config ran, the
    /// script ran after it, and F17 moves the shell.
    fn follows_a_request(case: Case) {
        let Case {
            shell,
            candidates,
            user,
            show_user,
        } = case;
        let Some(program) = candidates
            .iter()
            .copied()
            .find(|program| usable(shell, program))
        else {
            eprintln!("none of {candidates:?} is installed and usable; skipped");
            return;
        };
        let name = Path::new(program)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let dir = std::env::temp_dir().join(format!("termfiles-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let target = dir.join("a dir");
        std::fs::create_dir_all(&target).unwrap();
        // A home of its own, so the user's real config stays out of it.
        let home = dir.join("home");
        std::fs::create_dir_all(&home).unwrap();

        let log = dir.join("sent");
        let bin = dir.join("termfiles");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\n[ \"$4\" = take-cd ] && echo '{}'\nexit 0\n",
                log.display(),
                target.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let sent = || std::fs::read_to_string(&log).unwrap_or_default();

        for (path, text) in user {
            let path = home.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
        }
        let start = shell
            .prepare(
                &dir.join("shells"),
                &UserConfig {
                    nushell: Some(home.join(".config/nushell/config.nu")),
                    zdotdir: None,
                },
            )
            .unwrap();
        let config_home = home.join(".config");
        let mut env = vec![
            ("HOME", home.as_os_str()),
            ("XDG_CONFIG_HOME", config_home.as_os_str()),
            ("TERMFILES_BIN", bin.as_os_str()),
            ("TERMFILES_TO", "1234".as_ref()),
            ("TERMFILES_TERMINAL", "7".as_ref()),
        ];
        env.extend(
            start
                .env
                .iter()
                .map(|(name, value)| (*name, value.as_os_str())),
        );
        let mut pane =
            TerminalPane::with_env(program, &start.args, Some(&dir), &env, Size::default())
                .unwrap();
        assert!(
            until(&mut pane, TerminalPane::at_prompt),
            "{program}: a prompt; screen:\n{}",
            screen(&pane)
        );
        assert!(
            until(&mut pane, |_| sent()
                .contains("msg --to 1234 shell-ready 7\n")),
            "{program}: it said it takes part; sent {:?}",
            sent()
        );

        pane.type_text(&format!("{show_user}\r"));
        assert!(
            until(&mut pane, |pane| screen(pane).contains("\nuser=ran")),
            "{program}: the user's config ran:\n{}",
            screen(&pane)
        );

        pane.type_text("echo kept");
        pane.type_text(CD_KEY);
        assert!(
            until(&mut pane, |pane| pane.cwd().as_deref()
                == Some(target.as_path())),
            "{program}: moved; sent {:?}, screen:\n{}",
            sent(),
            screen(&pane)
        );
        pane.type_text("\r");
        assert!(
            until(&mut pane, |pane| screen(pane).contains("\nkept")),
            "{program}: what was typed is still there:\n{}",
            screen(&pane)
        );

        drop(pane);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The user's config sets the key bindings wholesale, which would drop
    /// the script's F17 if it ran first.
    #[test]
    fn nushell_follows_a_request() {
        follows_a_request(Case {
            shell: Shell::Nushell,
            candidates: &["nu"],
            user: &[(
                ".config/nushell/config.nu",
                "$env.USERCFG = 'ran'\n$env.config.keybindings = []\n",
            )],
            show_user: "print $\"user=($env.USERCFG)\"",
        });
    }

    #[test]
    fn bash_follows_a_request() {
        follows_a_request(Case {
            shell: Shell::Bash,
            // The system's bash before the one on PATH, which under a Nix
            // dev shell is built without readline.
            candidates: &["/run/current-system/sw/bin/bash", "/usr/bin/bash", "bash"],
            user: &[(".bashrc", "USERCFG=ran\n")],
            show_user: "echo user=$USERCFG",
        });
    }

    /// The user's `.zshenv` moves their config elsewhere, as many do, and
    /// their `.zshrc` there resets the key bindings. The shell ends up with
    /// their `ZDOTDIR`, not termfiles'.
    #[test]
    fn zsh_follows_a_request() {
        follows_a_request(Case {
            shell: Shell::Zsh,
            candidates: &["zsh"],
            user: &[
                (".zshenv", "export ZDOTDIR=$HOME/zsh\n"),
                ("zsh/.zshrc", "USERCFG=ran\nbindkey -d\n"),
            ],
            show_user: "[[ $ZDOTDIR == $HOME/zsh ]] && echo user=$USERCFG",
        });
    }

    #[test]
    fn fish_follows_a_request() {
        follows_a_request(Case {
            shell: Shell::Fish,
            candidates: &["fish"],
            user: &[(".config/fish/config.fish", "set -g USERCFG ran\n")],
            show_user: "echo user=$USERCFG",
        });
    }
}
