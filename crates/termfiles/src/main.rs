//! termfiles — a file manager with a terminal built into it.
//!
//! The panes are a file listing and one or more shells, each kind a
//! self-contained crate ([`termfiles_files`], [`termfiles_terminal`]) that the
//! dock arranges. This crate owns the window, the dock, and the keys.

mod actions;
mod app;
mod keymap;
mod layout;
mod panels;
mod settings;

const USAGE: &str = "\
usage: termfiles [--layout <name>]
       termfiles --list-layouts

  -l, --layout <name>  start with the layout in <config>/termfiles/layouts/<name>.toml
      --list-layouts   print the names of the layouts there are
  -h, --help           print this

With no --layout, default.toml is used if there is one, and a file pane
beside a terminal otherwise.";

/// What the command line asked for.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Run { layout: Option<String> },
    ListLayouts,
    Help,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Command, String> {
    let mut layout = None;
    let mut list = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--list-layouts" => list = true,
            "-l" | "--layout" => {
                let name = args
                    .next()
                    .ok_or_else(|| format!("{arg} needs a layout name"))?;
                layout = Some(name);
            }
            _ => match arg.strip_prefix("--layout=") {
                Some(name) => layout = Some(name.to_string()),
                None => return Err(format!("unknown argument {arg:?}")),
            },
        }
    }
    match (list, layout) {
        (true, Some(_)) => Err("--list-layouts takes no --layout".into()),
        (true, None) => Ok(Command::ListLayouts),
        (false, layout) => Ok(Command::Run { layout }),
    }
}

fn main() {
    env_logger::init();

    let layout = match parse_args(std::env::args().skip(1)) {
        Ok(Command::Help) => {
            println!("{USAGE}");
            return;
        }
        Ok(Command::ListLayouts) => {
            let names = layout::dir_path()
                .ok_or_else(|| "no config directory: set XDG_CONFIG_HOME or HOME".to_string())
                .and_then(|dir| layout::list(&dir));
            match names {
                Ok(names) => names.iter().for_each(|name| println!("{name}")),
                Err(err) => fail(&err),
            }
            return;
        }
        Ok(Command::Run { layout }) => layout,
        Err(err) => {
            eprintln!("termfiles: {err}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    // Decided before the window opens: a layout that was asked for by name
    // and cannot be used ends the run, rather than starting something else.
    let layout = layout::resolve(layout.as_deref(), layout::dir_path().as_deref())
        .unwrap_or_else(|err| fail(&err));

    // `gpui_platform::application()` (the `gpui-pre-platform` crate) is what
    // builds the Linux platform and picks Wayland/X11; gpui-pre's `Application`
    // has no `new()`. gpui-kit ships its own wrapper (`gpui_kit::application()`)
    // that does the same, but calling the platform crate directly keeps the app
    // usable if the dock is ever dropped.
    //
    // `with_assets` is what makes the kit's icons draw at all: an `IconName`
    // resolves to a path, and without a source nothing answers, so every one —
    // the dock's own ellipsis and zoom glyphs included — renders blank. The
    // bundled set carries the whole Lucide catalog gpui-kit names.
    gpui_platform::application()
        .with_assets(gpui_kit::assets::Assets::new(""))
        .run(move |cx| app::open(layout, cx));
}

fn fail(err: &str) -> ! {
    eprintln!("termfiles: {err}");
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::{Command, parse_args};

    fn parse(args: &[&str]) -> Result<Command, String> {
        parse_args(args.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn the_command_line_is_read() {
        assert_eq!(parse(&[]), Ok(Command::Run { layout: None }));
        let named = Ok(Command::Run {
            layout: Some("terminal".into()),
        });
        assert_eq!(parse(&["--layout", "terminal"]), named);
        assert_eq!(parse(&["-l", "terminal"]), named);
        assert_eq!(parse(&["--layout=terminal"]), named);
        assert_eq!(parse(&["--list-layouts"]), Ok(Command::ListLayouts));
        assert_eq!(parse(&["-h"]), Ok(Command::Help));
    }

    #[test]
    fn a_bad_command_line_is_refused() {
        assert!(parse(&["--layout"]).is_err(), "a name is required");
        assert!(parse(&["--colour"]).is_err());
        assert!(parse(&["--list-layouts", "-l", "x"]).is_err());
    }
}
