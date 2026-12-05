//! termfiles — a file manager with a terminal built into it.
//!
//! The panes are a file listing and one or more shells, each kind a
//! self-contained crate ([`termfiles_files`], [`termfiles_terminal`]) that the
//! dock arranges. This crate owns the window, the dock, and the keys.

use std::path::PathBuf;

use settings::Settings;

mod actions;
mod app;
mod app_icon;
mod apps;
mod archives;
mod checking;
mod icons;
mod ipc;
mod keymap;
mod layout;
mod new_names;
mod opener;
mod palette;
mod panels;
mod picking;
#[cfg(test)]
mod scratch;
mod settings;
mod shells;
mod shortcut;
#[cfg(test)]
mod test_programs;

const USAGE: &str = "\
usage: termfiles [--layout <name>|<path>] [--config <path>]
       termfiles layout list
       termfiles layout check <name>|<path>...
       termfiles config check <path>
       termfiles msg [--to <layout>|<pid>] <message>...
       termfiles msg list
       termfiles pick [--multiple] [--directory] [--save] [--output <file>]
                      [--layout <name>|<path>] [--config <path>] [<path>]

  -l, --layout <name>  start with <config>/termfiles/layouts/<name>.toml
  -l, --layout <path>  start with the layout file at <path> (anything with a /)
  -c, --config <path>  read settings from <path> instead of
                       <config>/termfiles/config.toml
  -h, --help           print this

  layout list          print the names of the layouts there are
  layout check         check layouts as a start would, keymap rows and all,
                       saying what is wrong; exit 1 if anything is
  config check         the same for a config file
  msg <message>...     send a message to the running termfiles, or with
                       -t/--to to the one running that layout or pid:
                         action <name> [args]
                                             run an action, as a key would;
                                             args as a keymap row's:
                                             '{ pane = \"shell\" }'
                         save-layout [name]  save the layout (as <name>)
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
pick, pick-save, pick-directory, pick-multiple, pick-multiple-directory,
any left out being pick's). Else default.toml is used if there is one,
and a file pane beside a terminal otherwise; pick opens a file pane of
its own.";

/// What the command line asked for.
#[derive(Debug, PartialEq, Eq)]
enum Invocation {
    /// Open the window: no subcommand.
    Run {
        /// A layout's name, or a path to a layout file.
        layout: Option<String>,
        /// A config file to read instead of the usual one.
        config: Option<PathBuf>,
    },
    /// `layout list`
    ListLayouts,
    /// `layout check <name>|<path>...`
    CheckLayouts(Vec<String>),
    /// `config check <path>`
    CheckConfig(PathBuf),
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
        request: picking::PickRequest,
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
    let mut request = picking::PickRequest::default();
    let mut layout = None;
    let mut config = None;
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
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

/// `termfiles msg`: send, print the reply, and exit 0 for a message that
/// worked and 1 for one that did not.
fn send_message(to: Option<&str>, message: &[String]) {
    let dir = ipc::socket_dir().unwrap_or_else(|| fail("XDG_RUNTIME_DIR is not set"));
    let instances = ipc::instances(&dir);
    let instance = ipc::pick(&instances, to).unwrap_or_else(|err| fail(&err));
    match ipc::send(&instance.socket, message) {
        Ok(Ok(output)) => {
            if !output.is_empty() {
                println!("{output}");
            }
        }
        Ok(Err(err)) => fail(&err),
        Err(err) => fail(&format!(
            "could not reach termfiles {}: {err}",
            instance.info.pid
        )),
    }
}

/// Read the command line: a subcommand (`<noun> <verb>`, so each noun has
/// room for more verbs), or the options to open a window with.
fn parse_args(args: impl Iterator<Item = String>) -> Result<Invocation, String> {
    let mut args = args.peekable();
    if args.peek().is_some_and(|first| first == "msg") {
        args.next();
        return parse_msg(args);
    }
    if args.peek().is_some_and(|first| first == "pick") {
        args.next();
        return parse_pick(args);
    }
    if args.peek().is_some_and(|first| !first.starts_with('-')) {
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
    while let Some(arg) = args.next() {
        // `--name=value` and `--name value` alike.
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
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
            _ if !arg.starts_with('-') => {
                return Err(format!(
                    "{arg:?} is not an option; a subcommand comes first, before any option"
                ));
            }
            _ => return Err(format!("unknown argument {arg:?}")),
        }
    }
    Ok(Invocation::Run { layout, config })
}

fn main() {
    env_logger::init();

    let layout = match parse_args(std::env::args().skip(1)) {
        Ok(Invocation::Help) => {
            println!("{USAGE}");
            return;
        }
        Ok(Invocation::ListLayouts) => {
            let names = layout::layouts_dir()
                .ok_or_else(|| "no config directory: set XDG_CONFIG_HOME or HOME".to_string())
                .and_then(|dir| layout::list(&dir));
            match names {
                Ok(names) => names.iter().for_each(|name| println!("{name}")),
                Err(err) => fail(&err),
            }
            return;
        }
        Ok(Invocation::CheckLayouts(layouts)) => {
            let problems = checking::layouts(&layouts);
            checking::report(&problems);
            return;
        }
        Ok(Invocation::CheckConfig(path)) => {
            let problems = checking::config(&path);
            checking::report(&problems);
            return;
        }
        Ok(Invocation::Msg { to, message }) => {
            send_message(to.as_deref(), &message);
            return;
        }
        Ok(Invocation::ListInstances) => {
            let dir = ipc::socket_dir().unwrap_or_else(|| fail("XDG_RUNTIME_DIR is not set"));
            for instance in ipc::instances(&dir) {
                let info = instance.info;
                println!("{}\t{}\t{}", info.pid, info.layout, info.app_id);
            }
            return;
        }
        Ok(Invocation::Run { layout, config }) => (layout, config, None),
        Ok(Invocation::Pick {
            request,
            layout,
            config,
        }) => (layout, config, Some(request)),
        Err(err) => {
            eprintln!("termfiles: {err}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    let (layout, config, picking) = layout;
    // Decided before the window opens: a layout or a config file that was
    // asked for and cannot be used ends the run, rather than starting with
    // something else.
    // The config first, as it says which layout to open when none is
    // named.
    let config = config.map(|path| {
        // `~` for a path the shell did not expand, as when it was quoted.
        let path = termfiles_files::expand_user_path(&path.to_string_lossy());
        if !path.is_file() {
            fail(&format!("there is no config file at {}", path.display()));
        }
        path
    });
    // Before the window: a config file with anything wrong in it stops the
    // run, every problem said, rather than starting with some of it, or none
    // (a file that is not TOML at all applies nothing).
    let (settings, problems) = config
        .or_else(Settings::path)
        .map(|path| Settings::load(&path))
        .unwrap_or_default();
    if !problems.is_empty() {
        for problem in &problems {
            eprintln!("termfiles: {problem}");
        }
        fail("the config file has to be fixed before termfiles starts");
    }
    // `pick` opens on a file pane of its own, unless a layout is named
    // (`--layout`, or the config's `[layouts.default]` for its kind).
    let configured = match &picking {
        Some(request) => {
            settings
                .layouts
                .default
                .for_pick(request.multiple, request.directory, request.save)
        }
        None => settings
            .layouts
            .default
            .start
            .as_deref()
            .map(|name| ("start", name)),
    };
    let (layout, source) = match (&picking, &layout, configured) {
        (_, None, Some((key, name))) => {
            layout::resolve(Some(name), layout::layouts_dir().as_deref()).unwrap_or_else(|err| {
                fail(&format!("`layouts.default.{key}` in the config: {err}"))
            })
        }
        (Some(request), None, None) => (
            layout::Layout::parse(&request.layout_text()).unwrap_or_else(|err| fail(&err)),
            layout::Source {
                path: None,
                text: request.layout_text(),
            },
        ),
        (_, layout, _) => layout::resolve(layout.as_deref(), layout::layouts_dir().as_deref())
            .unwrap_or_else(|err| fail(&err)),
    };
    // Layer shell is a Wayland protocol. gpui picks X11 without a Wayland
    // display, and its X11 backend opens an ordinary window for a layer
    // surface instead of refusing, so the check is made here.
    if layout.layer_shell.is_some() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        fail("the layout asks for a layer-shell window, which needs a Wayland session");
    }

    // `gpui_platform::application()` (the `gpui-pre-platform` crate) is what
    // builds the Linux platform and picks Wayland/X11; gpui-pre's `Application`
    // has no `new()`. gpui-kit ships its own wrapper (`gpui_kit::application()`)
    // that does the same, but calling the platform crate directly keeps the app
    // usable if the dock is ever dropped.
    //
    // `with_assets` is what makes the kit's icons draw at all: an `IconName`
    // resolves to a path, and without a source nothing answers, so every one —
    // the dock's own ellipsis and zoom glyphs included — renders blank. Every
    // Lucide icon is embedded (`AllAssets`, about 1 MB more than the kit's own
    // 101), so a layout can name any for a group's button in the bar
    // (`panels::bar`).
    gpui_platform::application()
        .with_assets(gpui_kit::assets::AllAssets::new(""))
        .run(move |cx| app::open(layout, source, settings, picking_run(picking), cx));
    // The window has gone. `pick` says by its status whether it chose.
    if picked_nothing() {
        std::process::exit(1);
    }
}

/// The request `pick` runs with, noted for [`picked_nothing`].
fn picking_run(picking: Option<picking::PickRequest>) -> Option<picking::PickRequest> {
    PICKING.store(picking.is_some(), std::sync::atomic::Ordering::SeqCst);
    picking
}

/// Whether this was `pick`, and nothing was chosen.
fn picked_nothing() -> bool {
    PICKING.load(std::sync::atomic::Ordering::SeqCst) && !picking::chosen()
}

/// Whether this run is `pick`.
static PICKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn fail(err: &str) -> ! {
    eprintln!("termfiles: {err}");
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::{Invocation, parse_args};

    fn parse(args: &[&str]) -> Result<Invocation, String> {
        parse_args(args.iter().map(|arg| arg.to_string()))
    }

    fn run(layout: Option<&str>, config: Option<&str>) -> Result<Invocation, String> {
        Ok(Invocation::Run {
            layout: layout.map(str::to_owned),
            config: config.map(std::path::PathBuf::from),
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
        assert!(error(&["layouts"]).contains("unknown subcommand"));
        assert!(error(&["layout"]).contains("needs a subcommand"));
        assert!(error(&["layout", "delete"]).contains("no subcommand"));
        assert!(error(&["layout", "check"]).contains("needs a layout"));
        assert!(error(&["config", "check"]).contains("takes one"));
        assert!(error(&["config", "check", "a", "b"]).contains("takes one"));
        assert!(error(&["config"]).contains("needs a subcommand"));
        assert!(error(&["layout", "list", "-l", "x"]).contains("takes no"));
        assert!(
            error(&["-l", "x", "layout", "list"]).contains("subcommand comes first"),
            "a subcommand after an option"
        );
    }
}

#[cfg(test)]
mod pick_tests {
    use super::{Invocation, parse_args};
    use crate::picking::PickRequest;
    use std::path::PathBuf;

    fn parse(args: &[&str]) -> Result<Invocation, String> {
        parse_args(args.iter().map(|arg| arg.to_string()))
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
