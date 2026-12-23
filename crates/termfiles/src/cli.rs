//! The command line: what `termfiles` was asked to do, read from its
//! arguments, and the usage it prints.

use std::path::PathBuf;

use termfiles_protocol::picking::PickRequest;

pub const USAGE: &str = "\
usage: termfiles [--layout <name>|<path>] [--config <path>] [--hidden] [--reveal] [<path>]
       termfiles [--layout <name>|<path>] [--config <path>] [--hidden] <path>...
       termfiles layout list
       termfiles layout check <name>|<path>...
       termfiles config check <path>
       termfiles file-manager serve
       termfiles msg [--to <layout>|<pid>] <message>...
       termfiles msg list
       termfiles pick [--multiple] [--directory] [--save] [--output <file>]
                      [--layout <name>|<path>] [--config <path>] [<path>]

  -l, --layout <name>  start with <config>/termfiles/layouts/<name>.toml
  -l, --layout <path>  start with the layout file at <path> (anything with a /)
  -c, --config <path>  read settings from <path> instead of
                       <config>/termfiles/config.toml
      --hidden         start with no window, until `msg show` or `msg toggle`
  <path>               start in this folder, or with the cursor on this
                       file in its folder (a folder named `layout` or
                       `config` is `./layout`)
  -r, --reveal         start in the folder <path> is in, the cursor on it,
                       a folder too
  <path>...            with a layout naming `args`, the paths it takes,
                       each to the panes that name it (\"$args.N\")
  -h, --help           print this

  layout list          print the names of the layouts there are
  layout check         check layouts as a start would, keymap rows and all,
                       saying what is wrong; exit 1 if anything is
  config check         the same for a config file
  file-manager serve   answer for the desktop's file manager over D-Bus
                       (org.freedesktop.FileManager1), opening a window
                       for each folder or item it is asked to show
  msg <message>...     send a message to the running termfiles, or with
                       -t/--to to the one running that layout or pid:
                         action <name> [args]
                                             run an action, as a key would;
                                             args as a keymap row's:
                                             '{ pane = \"shell\" }'
                         save-layout [name]  save the layout (as <name>)
                         hide                hide the window, its shells
                                             running on
                         show                show it again
                         toggle              hide it, or show it if hidden
                         close               close the window
                         info                its pid, layout and app id
  msg list             print the termfiles running: pid, layout, app id
  pick [<path>]        choose files in a window, and print their paths, a
                       line each, or write them to --output; exit 1 with
                       none chosen. <path> is where to start (or to save,
                       the name offered):
                         -m, --multiple   more than one
                         -d, --directory  folders, not files
                         -s, --save       a place to save to
                         -o, --output     the file to write the paths to

With no --layout, the config's [layouts.default] names the layout (start, and for
pick, [layouts.default.pick]'s save, directory, multiple and
multiple-directory, any left out being its any). Else default.toml is used if there is one,
and a file pane beside a terminal otherwise; pick opens a file pane of
its own.";

/// What the command line asked for.
#[derive(Debug, PartialEq, Eq)]
pub enum Invocation {
    /// Open the window: no subcommand.
    Run {
        /// A layout's name, or a path to a layout file.
        layout: Option<String>,
        /// A config file to read instead of the usual one.
        config: Option<PathBuf>,
        /// The paths given, as written: one, a folder to start in or a file to
        /// start beside, or as many as the layout's `args` names.
        paths: Vec<PathBuf>,
        /// Whether the one path is shown in the folder it is in, a folder too.
        reveal: bool,
        /// Whether the window waits to be shown by a message.
        hidden: bool,
    },
    /// `layout list`
    ListLayouts,
    /// `layout check <name>|<path>...`
    CheckLayouts(Vec<String>),
    /// `config check <path>`
    CheckConfig(PathBuf),
    /// `file-manager serve`
    ServeFileManager,
    /// `msg [--to <target>] <message>...`
    Msg {
        /// A layout name or a pid; `None` for the only one running.
        to: Option<String>,
        message: Vec<String>,
    },
    /// `msg list`
    ListInstances,
    /// `pick [options] [<path>]`
    Pick {
        request: PickRequest,
        /// A layout's name, or a path to a layout file, in place of a file
        /// pane of its own.
        layout: Option<String>,
        config: Option<PathBuf>,
    },
    Help,
}

/// `msg`'s own arguments: `--to` first, then the message. Everything after
/// the first word that is not `--to` is the message, as it is, so a message
/// can carry words that look like options.
fn parse_msg(mut args: impl Iterator<Item = String>) -> Result<Invocation, String> {
    let mut to = None;
    let mut message = Vec::new();
    while let Some(arg) = args.next() {
        if let Some(target) = arg.strip_prefix("--to=") {
            to = Some(target.to_string());
        } else if arg == "--to" || arg == "-t" {
            to = Some(args.next().ok_or("--to needs a layout name or a pid")?);
        } else if arg == "-h" || arg == "--help" {
            return Ok(Invocation::Help);
        } else {
            message.push(arg);
            message.extend(args.by_ref());
        }
    }
    match message.first().map(String::as_str) {
        None => Err("`msg` needs a message, like `msg action workspace::NewTerminal`".into()),
        Some("list") if message.len() == 1 && to.is_none() => Ok(Invocation::ListInstances),
        Some("list") => Err("`msg list` takes nothing else".into()),
        Some(_) => Ok(Invocation::Msg { to, message }),
    }
}

/// `termfiles pick`'s options and the path to start at.
fn parse_pick(mut args: impl Iterator<Item = String>) -> Result<Invocation, String> {
    let mut request = PickRequest::default();
    let mut layout = None;
    let mut config = None;
    while let Some(arg) = args.next() {
        let (flag, inline) = split_flag(&arg);
        let mut value = |what: &str| {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or_else(|| format!("{flag} needs {what}"))
        };
        match flag {
            "-h" | "--help" => return Ok(Invocation::Help),
            "-m" | "--multiple" => request.multiple = true,
            "-d" | "--directory" => request.directory = true,
            "-s" | "--save" => request.save = true,
            "-o" | "--output" => request.output = Some(PathBuf::from(value("a file")?)),
            "-l" | "--layout" => layout = Some(value("a layout name or path")?),
            "-c" | "--config" => config = Some(PathBuf::from(value("a path")?)),
            _ if !arg.starts_with('-') || arg == "-" => {
                if request.path.is_some() {
                    return Err("`pick` takes one path to start at".into());
                }
                request.path = Some(PathBuf::from(arg));
            }
            _ => return Err(format!("unknown argument {arg:?}")),
        }
    }
    if request.save && request.directory {
        return Err("`pick` saves a file: --save and --directory do not go together".into());
    }
    Ok(Invocation::Pick {
        request,
        layout,
        config,
    })
}

/// An option, written `--name=value` or `--name value` alike: its name,
/// and the value written in it, if it was.
fn split_flag(arg: &str) -> (&str, Option<String>) {
    match arg.split_once('=') {
        Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_string())),
        _ => (arg, None),
    }
}

/// Read the command line: a subcommand (`<noun> <verb>`, so each noun has
/// room for more verbs), or the options to open a window with.
pub fn parse_args(args: impl Iterator<Item = String>) -> Result<Invocation, String> {
    let mut args = args.peekable();
    if args.peek().is_some_and(|first| first == "msg") {
        args.next();
        return parse_msg(args);
    }
    if args.peek().is_some_and(|first| first == "pick") {
        args.next();
        return parse_pick(args);
    }
    // Any other first word is a path to start at.
    if args
        .peek()
        .is_some_and(|first| ["layout", "config", "file-manager"].contains(&first.as_str()))
    {
        let noun = args.next().unwrap_or_default();
        let verb = args.next();
        let mut rest: Vec<String> = args.by_ref().collect();
        if rest.iter().any(|arg| arg == "-h" || arg == "--help") {
            return Ok(Invocation::Help);
        }
        let command = match (noun.as_str(), verb.as_deref()) {
            ("layout", Some("list")) => Invocation::ListLayouts,
            ("layout", Some("check")) if rest.is_empty() => {
                return Err("`layout check` needs a layout's name or path".into());
            }
            ("layout", Some("check")) => return Ok(Invocation::CheckLayouts(rest)),
            ("layout", Some(verb)) => return Err(format!("`layout` has no subcommand {verb:?}")),
            ("layout", None) => return Err("`layout` needs a subcommand: list or check".into()),
            ("config", Some("check")) if rest.len() == 1 => {
                return Ok(Invocation::CheckConfig(PathBuf::from(rest.remove(0))));
            }
            ("config", Some("check")) => {
                return Err("`config check` takes one config file's path".into());
            }
            ("config", Some(verb)) => return Err(format!("`config` has no subcommand {verb:?}")),
            ("config", None) => return Err("`config` needs a subcommand: check".into()),
            ("file-manager", Some("serve")) => Invocation::ServeFileManager,
            ("file-manager", Some(verb)) => {
                return Err(format!("`file-manager` has no subcommand {verb:?}"));
            }
            ("file-manager", None) => {
                return Err("`file-manager` needs a subcommand: serve".into());
            }
            (noun, _) => return Err(format!("unknown subcommand {noun:?}")),
        };
        let mut args = rest.into_iter();
        return match args.next() {
            Some(arg) if arg == "-h" || arg == "--help" => Ok(Invocation::Help),
            Some(arg) => Err(format!(
                "`{noun} {}` takes no {arg:?}",
                verb.unwrap_or_default()
            )),
            None => Ok(command),
        };
    }

    let mut layout = None;
    let mut config = None;
    let mut paths = Vec::new();
    let mut reveal = false;
    let mut hidden = false;
    while let Some(arg) = args.next() {
        let (flag, inline) = split_flag(&arg);
        let mut value = |what: &str| {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or_else(|| format!("{flag} needs {what}"))
        };
        match flag {
            "-h" | "--help" => return Ok(Invocation::Help),
            "-l" | "--layout" => layout = Some(value("a layout name or path")?),
            "-c" | "--config" => config = Some(PathBuf::from(value("a path")?)),
            "-r" | "--reveal" => reveal = true,
            "--hidden" => hidden = true,
            _ if !arg.starts_with('-') => paths.push(PathBuf::from(arg)),
            _ => return Err(format!("unknown argument {arg:?}")),
        }
    }
    match (reveal, paths.len()) {
        (true, 0) => return Err("--reveal needs a path to show".into()),
        (true, 2..) => return Err("--reveal shows one path".into()),
        _ => {}
    }
    Ok(Invocation::Run {
        layout,
        config,
        paths,
        reveal,
        hidden,
    })
}

#[cfg(test)]
mod tests {
    use super::{Invocation, parse_args};
    use std::path::PathBuf;
    use termfiles_protocol::picking::PickRequest;

    fn parse(args: &[&str]) -> Result<Invocation, String> {
        parse_args(args.iter().map(|arg| arg.to_string()))
    }

    fn run(layout: Option<&str>, config: Option<&str>) -> Result<Invocation, String> {
        Ok(Invocation::Run {
            layout: layout.map(str::to_owned),
            config: config.map(PathBuf::from),
            paths: Vec::new(),
            reveal: false,
            hidden: false,
        })
    }

    #[test]
    fn the_command_line_is_read() {
        assert_eq!(parse(&[]), run(None, None));
        let named = run(Some("terminal"), None);
        assert_eq!(parse(&["--layout", "terminal"]), named);
        assert_eq!(parse(&["-l", "terminal"]), named);
        assert_eq!(parse(&["--layout=terminal"]), named);
        assert_eq!(
            parse(&["-l", "./mine.toml"]),
            run(Some("./mine.toml"), None)
        );
        assert_eq!(
            parse(&["--config", "/etc/tf.toml"]),
            run(None, Some("/etc/tf.toml"))
        );
        assert_eq!(
            parse(&["-c", "/etc/tf.toml"]),
            run(None, Some("/etc/tf.toml"))
        );
        assert_eq!(
            parse(&["--config=/etc/tf.toml"]),
            run(None, Some("/etc/tf.toml"))
        );
        assert_eq!(
            parse(&["-c", "a.toml", "-l", "terminal"]),
            run(Some("terminal"), Some("a.toml"))
        );
        assert_eq!(parse(&["-h"]), Ok(Invocation::Help));
    }

    #[test]
    fn a_start_may_be_hidden_but_not_a_pick() {
        let Ok(Invocation::Run { hidden, layout, .. }) = parse(&["--hidden", "-l", "x"]) else {
            panic!("a start");
        };
        assert!(hidden);
        assert_eq!(layout.as_deref(), Some("x"));
        assert!(
            parse(&["pick", "--hidden"]).is_err(),
            "a program waits for it"
        );
    }

    #[test]
    fn a_subcommand_is_read() {
        assert_eq!(parse(&["layout", "list"]), Ok(Invocation::ListLayouts));
        assert_eq!(parse(&["layout", "list", "--help"]), Ok(Invocation::Help));
        assert_eq!(
            parse(&["layout", "check", "work", "./mine.toml"]),
            Ok(Invocation::CheckLayouts(vec![
                "work".into(),
                "./mine.toml".into()
            ]))
        );
        assert_eq!(
            parse(&["config", "check", "/etc/x.toml"]),
            Ok(Invocation::CheckConfig("/etc/x.toml".into()))
        );
    }

    #[test]
    fn a_message_is_read() {
        let msg = |to: Option<&str>, words: &[&str]| {
            Ok(Invocation::Msg {
                to: to.map(str::to_owned),
                message: words.iter().map(|word| word.to_string()).collect(),
            })
        };
        assert_eq!(
            parse(&["msg", "action", "workspace::NewTerminal"]),
            msg(None, &["action", "workspace::NewTerminal"])
        );
        assert_eq!(
            parse(&["msg", "--to", "dropdown", "close"]),
            msg(Some("dropdown"), &["close"])
        );
        assert_eq!(
            parse(&["msg", "-t", "42", "close"]),
            msg(Some("42"), &["close"])
        );
        assert_eq!(
            parse(&["msg", "--to=dropdown", "close"]),
            msg(Some("dropdown"), &["close"])
        );
        assert_eq!(
            parse(&["msg", "save-layout", "--to"]),
            msg(None, &["save-layout", "--to"]),
            "after the first word, everything is the message"
        );
        assert_eq!(parse(&["msg", "list"]), Ok(Invocation::ListInstances));
        assert!(parse(&["msg"]).is_err());
        assert!(parse(&["msg", "--to"]).is_err());
        assert!(parse(&["msg", "--to", "x", "list"]).is_err());
    }

    #[test]
    fn a_bad_command_line_is_refused() {
        assert!(parse(&["--layout"]).is_err(), "a name is required");
        assert!(parse(&["--config"]).is_err(), "a path is required");
        assert!(parse(&["--colour"]).is_err());
        assert!(parse(&["--colour=red"]).is_err());
        assert!(
            parse(&["--list-layouts"]).is_err(),
            "the option it replaced"
        );
    }

    #[test]
    fn a_bad_subcommand_is_refused() {
        let error = |args: &[&str]| parse(args).expect_err("refused");
        assert!(error(&["layout"]).contains("needs a subcommand"));
        assert!(error(&["layout", "delete"]).contains("no subcommand"));
        assert!(error(&["layout", "check"]).contains("needs a layout"));
        assert!(error(&["config", "check"]).contains("takes one"));
        assert!(error(&["config", "check", "a", "b"]).contains("takes one"));
        assert!(error(&["config"]).contains("needs a subcommand"));
        assert!(error(&["layout", "list", "-l", "x"]).contains("takes no"));
        assert_eq!(
            parse(&["-l", "x", "layout", "list"]),
            Ok(Invocation::Run {
                layout: Some("x".into()),
                config: None,
                paths: vec![PathBuf::from("layout"), PathBuf::from("list")],
                reveal: false,
                hidden: false,
            }),
            "a subcommand after an option is two paths"
        );
    }

    #[test]
    fn a_path_to_start_at_is_read() {
        let at = |layout: Option<&str>, path: &str| {
            Ok(Invocation::Run {
                layout: layout.map(str::to_owned),
                config: None,
                paths: vec![PathBuf::from(path)],
                reveal: false,
                hidden: false,
            })
        };
        assert_eq!(parse(&["/tmp"]), at(None, "/tmp"));
        assert_eq!(
            parse(&["-l", "work", "notes.md"]),
            at(Some("work"), "notes.md")
        );
        assert_eq!(
            parse(&["notes.md", "-l", "work"]),
            at(Some("work"), "notes.md")
        );
        assert_eq!(
            parse(&["layouts"]),
            at(None, "layouts"),
            "a word that is no subcommand is a path"
        );
        assert_eq!(parse(&["./layout"]), at(None, "./layout"));
        assert_eq!(
            parse(&["-l", "two", "/tmp", "/var"]),
            Ok(Invocation::Run {
                layout: Some("two".into()),
                config: None,
                paths: vec![PathBuf::from("/tmp"), PathBuf::from("/var")],
                reveal: false,
                hidden: false,
            }),
            "as many as a layout's `args` take; the layout checks how many"
        );
        let error = parse(&["-r", "/tmp", "/var"]).expect_err("refused");
        assert!(error.contains("one path"), "{error}");
    }

    #[test]
    fn pick_takes_what_to_choose_and_where_to_start() {
        assert_eq!(
            parse(&["pick", "-m", "--output", "/tmp/out", "~/docs"]),
            Ok(Invocation::Pick {
                request: PickRequest {
                    multiple: true,
                    output: Some(PathBuf::from("/tmp/out")),
                    path: Some(PathBuf::from("~/docs")),
                    ..PickRequest::default()
                },
                layout: None,
                config: None,
            })
        );
        assert_eq!(
            parse(&["pick", "--save", "--output=/tmp/out", "-l", "side"]),
            Ok(Invocation::Pick {
                request: PickRequest {
                    save: true,
                    output: Some(PathBuf::from("/tmp/out")),
                    ..PickRequest::default()
                },
                layout: Some("side".into()),
                config: None,
            })
        );
        assert!(parse(&["pick", "a", "b"]).is_err(), "one path");
        assert!(parse(&["pick", "--save", "--directory"]).is_err());
        assert!(parse(&["pick", "--nope"]).is_err());
        assert_eq!(parse(&["pick", "--help"]), Ok(Invocation::Help));
    }
}
