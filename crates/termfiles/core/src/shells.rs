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

use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub use termfiles_protocol::shells::{CD_KEY, Start};

/// A shell termfiles has a script for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shell {
    Nushell,
    Bash,
    Zsh,
    Fish,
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
            Self::Nushell => (
                "termfiles.nu",
                include_str!("../../../../shell/termfiles.nu"),
            ),
            Self::Bash => (
                "termfiles.bash",
                include_str!("../../../../shell/termfiles.bash"),
            ),
            Self::Zsh => (
                "termfiles.zsh",
                include_str!("../../../../shell/termfiles.zsh"),
            ),
            Self::Fish => (
                "termfiles.fish",
                include_str!("../../../../shell/termfiles.fish"),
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
                format!("source {}", posix_string(script.display())),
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
/// terminal: each quoted as that shell needs (see `quote_path`) and
/// followed by a space, ready for the next word.
pub fn typed_paths(program: &str, paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| quoted(program, &path.display().to_string()) + " ")
        .collect()
}

/// `text` as `program` would read it typed on its command line: as it is
/// when nothing in it means anything to a shell, else quoted the way that
/// shell quotes (a shell termfiles does not know is taken to be POSIX).
fn quoted(program: &str, text: &str) -> String {
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || "/._-+,:@%".contains(c));
    if plain {
        text.to_owned()
    } else if Shell::of(program) == Some(Shell::Nushell) {
        nu_string(text)
    } else {
        posix_string(text)
    }
}

/// nushell's config: the user's config, if there is one, then the script.
fn nushell_config(script: &Path, user: Option<&Path>) -> String {
    let mut text =
        String::from("# Written by termfiles for the nushell it starts; see its README.\n");
    if let Some(user) = user {
        text.push_str(&format!("source {}\n", nu_string(user.display())));
    }
    text.push_str(&format!("source {}\n", nu_string(script.display())));
    text
}

/// bash's rc file: the user's `~/.bashrc`, if there is one (which bash would
/// have read itself without `--rcfile`), then the script.
fn bash_rc(script: &Path) -> String {
    format!(
        "# Written by termfiles for the bash it starts; see its README.\n\
         [ -f ~/.bashrc ] && . ~/.bashrc\n\
         . {}\n",
        posix_string(script.display())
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
        Some(user) => format!("ZDOTDIR={}\n", posix_string(user.display())),
        None => "unset ZDOTDIR\n".into(),
    };
    let zshenv = format!(
        "{header}{restore}\
         [[ -f ${{ZDOTDIR:-$HOME}}/.zshenv ]] && source ${{ZDOTDIR:-$HOME}}/.zshenv\n\
         [[ -v ZDOTDIR ]] && termfiles_zdotdir=$ZDOTDIR\n\
         ZDOTDIR={}\n",
        posix_string(ours.display())
    );
    let zshrc = format!(
        "{header}\
         if [[ -v termfiles_zdotdir ]]; then ZDOTDIR=$termfiles_zdotdir; else unset ZDOTDIR; fi\n\
         unset termfiles_zdotdir\n\
         [[ -f ${{ZDOTDIR:-$HOME}}/.zshrc ]] && source ${{ZDOTDIR:-$HOME}}/.zshrc\n\
         source {}\n",
        posix_string(script.display())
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
    let base = termfiles_files_core::config_home()?;
    Some(base.join("nushell").join("config.nu")).filter(|path| path.exists())
}

/// `text` as a nushell string literal: a raw string, so nothing in it is an
/// escape, long enough a delimiter that the text cannot end it.
fn nu_string(text: impl Display) -> String {
    let text = text.to_string();
    let mut hashes = String::from("#");
    while text.contains(&format!("'{hashes}")) {
        hashes.push('#');
    }
    format!("r{hashes}'{text}'{hashes}")
}

/// `text` single-quoted, for bash, zsh and fish, each `'` and `\` in it
/// written so as to close the quote, give it after a `\` and reopen.
///
/// The `\` is for fish, which takes `\'` inside single quotes as a `'`: a
/// text with the two together would end the quote there, and what follows
/// would be run. Outside quotes all three read them the same way.
fn posix_string(text: impl Display) -> String {
    let mut quoted = String::from("'");
    for c in text.to_string().chars() {
        if matches!(c, '\'' | '\\') {
            quoted.extend(["'\\", c.encode_utf8(&mut [0; 4]), "'"]);
        } else {
            quoted.push(c);
        }
    }
    quoted.push('\'');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_quoted_only_when_it_needs_to_be_and_as_its_shell_quotes() {
        assert_eq!(quoted("bash", "/tmp/a-b_c.txt"), "/tmp/a-b_c.txt");
        assert_eq!(quoted("zsh", "/tmp/a b"), "'/tmp/a b'");
        assert_eq!(quoted("/bin/sh", "/tmp/it's"), r"'/tmp/it'\''s'");
        assert_eq!(quoted("fish", "/tmp/$x"), "'/tmp/$x'");
        // fish would take the two together for a quote, and run the rest.
        assert_eq!(quoted("fish", r"\';rm x"), r"''\\''\'';rm x'");
        assert_eq!(quoted("nu", "/tmp/it's"), "r#'/tmp/it's'#");
    }

    #[test]
    fn dropped_paths_are_typed_each_followed_by_a_space() {
        let paths = [PathBuf::from("/a"), PathBuf::from("/b c")];
        assert_eq!(typed_paths("bash", &paths), "/a '/b c' ");
    }

    #[test]
    fn an_address_is_typed_so_that_no_shell_reads_into_it() {
        let address = "http://a.org/?b=$(id)&c;d";
        assert_eq!(quoted("bash", "http://a.org/b"), "http://a.org/b");
        assert_eq!(quoted("fish", address), format!("'{address}'"));
        assert_eq!(quoted("nu", address), format!("r#'{address}'#"));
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
        assert_eq!(nu_string("/a'#b"), "r##'/a'#b'##");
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

    use termfiles_terminal_core::Terminal as TerminalPane;
    use termfiles_terminal_protocol::Size;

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
        /// The shell to run: the flake's (see [`crate::test_programs`]).
        program: &'static str,
        /// The user's own config: each file's path under the home, and what
        /// is in it. It sets `USERCFG`, so its having run shows.
        user: &'static [(&'static str, &'static str)],
        /// A command printing `user=` and `USERCFG`.
        show_user: &'static str,
        /// What runs a program by its path: `^` in nushell.
        external: &'static str,
        /// A command printing `status=` and the last command's status.
        show_status: &'static str,
    }

    /// Run the shell as a terminal would, with a user config of the test's
    /// own, and check the protocol end to end: the user's config ran, the
    /// script ran after it, F17 moves the shell, and so does the file that
    /// says a move waits, before the prompt after a program, keeping the
    /// program's status for the prompt.
    fn follows_a_request(case: Case) {
        let Case {
            shell,
            program,
            user,
            show_user,
            external,
            show_status,
        } = case;
        // A program the shell waits on for a moment, and one that fails.
        let busy = format!("{external}{} 0.5", crate::test_programs::SLEEP);
        let fail = format!("{external}{} -c 'exit 1'", crate::test_programs::SH);
        // Built without the flake, a shell not on PATH is passed over.
        if !usable(shell, program) {
            eprintln!("{program} is not installed and usable; skipped");
            return;
        }
        let name = Path::new(program)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let dir = crate::scratch::TempDir::new(&name);
        let target = dir.join("a dir");
        std::fs::create_dir_all(&target).unwrap();
        // A home of its own, so the user's real config stays out of it.
        let home = dir.join("home");
        std::fs::create_dir_all(&home).unwrap();

        let log = dir.join("sent");
        // Where `take-cd` sends the shell: the directory the file `next` names.
        let next = dir.join("next");
        let go_next = |to: &Path| std::fs::write(&next, format!("{}\n", to.display())).unwrap();
        go_next(&target);
        let waiting = dir.join("waiting");
        let bin = dir.join("termfiles");
        std::fs::write(
            &bin,
            format!(
                "#!{}\necho \"$*\" >> '{}'\n[ \"$4\" = take-cd ] && read -r to < '{}' && echo \"$to\"\nexit 0\n",
                crate::test_programs::SH,
                log.display(),
                next.display()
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
            ("TERMFILES_CD_WAITING", waiting.as_os_str()),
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
        let asked = || sent().matches(" take-cd 7\n").count();
        assert_eq!(asked(), 1, "{program}: no prompt asks while nothing waits");

        // A move while a program runs: the file says it waits, and the shell
        // asks before its next prompt. termfiles takes the file away as it
        // answers, which the test does once the shell has gone.
        let later = dir.join("later");
        std::fs::create_dir(&later).unwrap();
        go_next(&later);
        pane.type_text(&format!("{busy}\r"));
        assert!(
            until(&mut pane, |pane| !pane.at_prompt()),
            "{program}: running {busy}"
        );
        std::fs::write(&waiting, "").unwrap();
        assert!(
            until(&mut pane, |pane| pane.cwd().as_deref()
                == Some(later.as_path())),
            "{program}: moved after the program; sent {:?}, screen:\n{}",
            sent(),
            screen(&pane)
        );
        std::fs::remove_file(&waiting).unwrap();

        // The prompt still has the status of the command before it.
        let last = dir.join("last");
        std::fs::create_dir(&last).unwrap();
        go_next(&last);
        std::fs::write(&waiting, "").unwrap();
        pane.type_text(&format!("{fail}\r"));
        assert!(
            until(&mut pane, |pane| pane.cwd().as_deref()
                == Some(last.as_path())),
            "{program}: moved after {fail}; screen:\n{}",
            screen(&pane)
        );
        std::fs::remove_file(&waiting).unwrap();
        pane.type_text(&format!("{show_status}\r"));
        assert!(
            until(&mut pane, |pane| screen(pane).contains("\nstatus=1")),
            "{program}: the status kept:\n{}",
            screen(&pane)
        );

        // The shell marks where its prompts start (OSC 133): back from the
        // end of an output longer than the screen is the prompt it ran from.
        let long = format!(
            "{external}{} -c 'i=0; while [ $i -lt 60 ]; do echo line$i; i=$((i+1)); done'",
            crate::test_programs::SH
        );
        pane.type_text(&format!("{long}\r"));
        assert!(
            until(&mut pane, |pane| pane.at_prompt()
                && screen(pane).contains("\nline59")),
            "{program}: ran the long command:\n{}",
            screen(&pane)
        );
        pane.scroll_to_prompt(-1);
        // The command is long enough to wrap onto the rows after the prompt.
        let top: String = screen(&pane).lines().take(3).map(str::trim_end).collect();
        assert!(
            top.contains("while"),
            "{program}: the prompt the long command ran from is at the top:\n{}",
            screen(&pane)
        );

        // The marks also set the command's output apart from the prompt
        // and what was typed at it.
        let lines: Vec<String> = (0..60).map(|i| format!("line{i}")).collect();
        assert_eq!(
            pane.last_output(),
            Some(lines.join("\n")),
            "{program}: the long command's output"
        );

        // And fold it into one line.
        pane.handle(termfiles_terminal_protocol::Command::FoldLastOutput);
        assert!(
            screen(&pane).contains("▸ 60 lines folded"),
            "{program}: the long command's output folded:\n{}",
            screen(&pane)
        );

        // As blocks, the command has a frame of its own, around its last
        // rows alone; so has the prompt after it.
        pane.handle(termfiles_terminal_protocol::Command::UnfoldAll);
        pane.handle(termfiles_terminal_protocol::Command::SetBlocks(Some(
            termfiles_terminal_protocol::Blocks {
                output_rows: 5,
                trims_prompts: true,
            },
        )));
        let at_the_prompt = |pane: &TerminalPane| {
            let screen = pane.screen();
            let screen = screen.lock().unwrap();
            let row = screen.cursor_cell.map(|(_, row)| i32::from(row));
            let last = screen.frames.last();
            row.zip(last)
                .is_some_and(|(row, last)| last.contains(row) && last.bottom - last.top < 5)
        };
        assert!(
            until(&mut pane, |pane| at_the_prompt(pane)),
            "{program}: the prompt in a frame of its own:\n{}",
            screen(&pane)
        );
        let shown = screen(&pane);
        {
            let screen = pane.screen();
            let screen = screen.lock().unwrap();
            let window = screen.windows.last().expect("a window on the output");
            assert_eq!(
                (window.rows, window.above, window.below),
                (5, 55, 0),
                "{program}:\n{shown}"
            );
            let around = |frame: &&termfiles_terminal_protocol::Frame| frame.contains(window.top);
            assert_eq!(
                screen.frames.iter().position(|frame| around(&frame)),
                screen.frames.len().checked_sub(2),
                "{program}: before the prompt:\n{shown}"
            );
        }

        // An output too long to keep all of leaves the commands before it.
        let top = |pane: &mut TerminalPane| {
            pane.scroll(-100_000);
            let top: Vec<String> = screen(pane).lines().take(10).map(str::to_owned).collect();
            pane.scroll(100_000);
            top
        };
        let before = top(&mut pane);
        pane.type_text(&format!("{}\r", long.replace("60", "30000")));
        assert!(
            until(&mut pane, |pane| pane.at_prompt()
                && screen(pane).contains("\nline29999")),
            "{program}: ran the longer command:\n{}",
            screen(&pane)
        );
        let left = pane.last_output().unwrap_or_default().lines().count();
        assert!(
            (9_990..20_500).contains(&left),
            "{program}: {left} lines left"
        );
        assert_eq!(top(&mut pane), before, "{program}: what came before");
        pane.scroll_to_prompt(-1);
        assert!(
            screen(&pane).contains(" lines dropped"),
            "{program}: says that lines were dropped:\n{}",
            screen(&pane)
        );

        // The shell goes before its directory does.
        drop(pane);
    }

    /// The user's config sets the key bindings wholesale, which would drop
    /// the script's F17 if it ran first.
    #[test]
    fn nushell_follows_a_request() {
        follows_a_request(Case {
            shell: Shell::Nushell,
            program: crate::test_programs::NU,
            user: &[(
                ".config/nushell/config.nu",
                "$env.USERCFG = 'ran'\n$env.config.keybindings = []\n",
            )],
            show_user: "print $\"user=($env.USERCFG)\"",
            external: "^",
            show_status: "print $\"status=($env.LAST_EXIT_CODE)\"",
        });
    }

    #[test]
    fn bash_follows_a_request() {
        follows_a_request(Case {
            shell: Shell::Bash,
            // The flake's is built with readline, as a dev shell's own
            // bash is not.
            program: crate::test_programs::BASH,
            user: &[(".bashrc", "USERCFG=ran\n")],
            show_user: "echo user=$USERCFG",
            external: "",
            show_status: "echo status=$?",
        });
    }

    /// The user's `.zshenv` moves their config elsewhere, as many do, and
    /// their `.zshrc` there resets the key bindings. The shell ends up with
    /// their `ZDOTDIR`, not termfiles'.
    #[test]
    fn zsh_follows_a_request() {
        follows_a_request(Case {
            shell: Shell::Zsh,
            program: crate::test_programs::ZSH,
            user: &[
                (".zshenv", "export ZDOTDIR=$HOME/zsh\n"),
                ("zsh/.zshrc", "USERCFG=ran\nbindkey -d\n"),
            ],
            show_user: "[[ $ZDOTDIR == $HOME/zsh ]] && echo user=$USERCFG",
            external: "",
            show_status: "echo status=$?",
        });
    }

    #[test]
    fn fish_follows_a_request() {
        follows_a_request(Case {
            shell: Shell::Fish,
            program: crate::test_programs::FISH,
            user: &[(".config/fish/config.fish", "set -g USERCFG ran\n")],
            show_user: "echo user=$USERCFG",
            external: "",
            show_status: "echo status=$status",
        });
    }
}
