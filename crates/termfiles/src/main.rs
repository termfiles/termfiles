//! The `termfiles` binary: what the command line asks, done or opened as a
//! window.

use std::path::{Path, PathBuf};

use cli::{Invocation, USAGE};
use termfiles::{app, checking, cli, logging};
use termfiles_core::{file_manager, ipc, picking};
use termfiles_protocol::layout::{Layout, Source};
use termfiles_protocol::picking::PickRequest;
use termfiles_protocol::settings::Settings;
use termfiles_ui::is_icon;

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

fn main() {
    logging::start();

    let invocation = cli::parse_args(std::env::args().skip(1)).unwrap_or_else(|err| {
        eprintln!("termfiles: {err}\n\n{USAGE}");
        std::process::exit(2);
    });
    let Some(opening) = run_subcommand(invocation) else {
        return;
    };
    let (settings, layout, source) = settings_and_layout(&opening);
    let start = start_of(&layout, &opening.paths, opening.reveal);
    // What the layout's `"$args.N"` name: the paths, for one that has `args`.
    let given = if layout.args.is_empty() {
        Vec::new()
    } else {
        opening.paths.clone()
    };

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
    // (`termfiles_ui::panels`).
    gpui_platform::application()
        .with_assets(gpui_kit::assets::AllAssets::new(""))
        .run(move |cx| {
            app::open(
                layout,
                source,
                settings,
                app::Asked {
                    picking: picking_run(opening.picking),
                    start,
                    given,
                    hidden: opening.hidden,
                },
                cx,
            )
        });
    // The window has closed. `pick` says by its status whether it chose.
    if picked_nothing() {
        std::process::exit(1);
    }
}

/// What a window is opened with, as the command line asked.
struct Opening {
    /// A layout's name, or a path to a layout file.
    layout: Option<String>,
    /// A config file to read instead of the usual one.
    config: Option<PathBuf>,
    /// What `pick` chooses; `None` for a plain start.
    picking: Option<PickRequest>,
    /// The paths given, absolute: a folder to start in or a file to start
    /// beside, or what the layout's `args` take.
    paths: Vec<PathBuf>,
    /// Whether the one path is shown in the folder it is in.
    reveal: bool,
    /// Whether the window waits to be shown by a message.
    hidden: bool,
}

/// Do what `invocation` asks, if it is a subcommand that does its work and
/// ends here (help, `layout list`, `config check`, `msg`, ...). One that
/// opens a window gives what to open it with instead.
fn run_subcommand(invocation: Invocation) -> Option<Opening> {
    match invocation {
        Invocation::Help => println!("{USAGE}"),
        Invocation::ListLayouts => {
            let names = termfiles_core::layout::layouts_dir()
                .ok_or_else(|| "no config directory: set XDG_CONFIG_HOME or HOME".to_string())
                .and_then(|dir| termfiles_core::layout::list(&dir));
            match names {
                Ok(names) => names.iter().for_each(|name| println!("{name}")),
                Err(err) => fail(&err),
            }
        }
        Invocation::CheckLayouts(layouts) => checking::report(&checking::layouts(&layouts)),
        Invocation::CheckConfig(path) => checking::report(&checking::config(&path)),
        Invocation::Msg { to, message } => send_message(to.as_deref(), &message),
        Invocation::ListInstances => {
            let dir = ipc::socket_dir().unwrap_or_else(|| fail("XDG_RUNTIME_DIR is not set"));
            for instance in ipc::instances(&dir) {
                let info = instance.info;
                println!("{}\t{}\t{}", info.pid, info.layout, info.app_id);
            }
        }
        Invocation::Run {
            layout,
            config,
            paths,
            reveal,
            hidden,
        } => {
            return Some(Opening {
                layout,
                config,
                picking: None,
                paths: paths.iter().map(|path| start_path(path)).collect(),
                reveal,
                hidden,
            });
        }
        Invocation::ServeFileManager => {
            if let Err(err) = file_manager::serve() {
                fail(&err);
            }
        }
        Invocation::Pick {
            request,
            layout,
            config,
        } => {
            return Some(Opening {
                layout,
                config,
                picking: Some(request),
                paths: Vec::new(),
                reveal: false,
                hidden: false,
            });
        }
    }
    None
}

/// `path`, given to start at, made absolute (`~` expanded, as a quoted one
/// is not); a path that is not there ends the run.
fn start_path(path: &Path) -> PathBuf {
    let expanded = termfiles_files_core::expand_user_path(
        &path.to_string_lossy(),
        termfiles_files_core::home_dir().as_deref(),
    );
    let absolute = std::path::absolute(&expanded).unwrap_or(expanded);
    if !absolute.exists() {
        fail(&format!(
            "there is no file or folder at {}",
            absolute.display()
        ));
    }
    absolute
}

/// The settings and the layout the window opens with, and where the layout
/// came from.
///
/// Decided before the window opens: a layout or a config file that was
/// asked for and cannot be used ends the run, rather than starting with
/// something else. The config first, as it says which layout to open when
/// none is named.
fn settings_and_layout(opening: &Opening) -> (Settings, Layout, Source) {
    let Opening {
        layout,
        config,
        picking,
        ..
    } = opening;
    let config = config.as_ref().map(|path| {
        // `~` for a path the shell did not expand, as when it was quoted.
        let path = termfiles_files_core::expand_user_path(
            &path.to_string_lossy(),
            termfiles_files_core::home_dir().as_deref(),
        );
        if !path.is_file() {
            fail(&format!("there is no config file at {}", path.display()));
        }
        path
    });
    // A config file with anything wrong in it stops the run, every problem
    // said, rather than starting with some of it, or none (a file that is
    // not TOML at all applies nothing).
    let (settings, problems) = config
        .or_else(termfiles_core::settings::path)
        .map(|path| termfiles_core::settings::load(&path, is_icon))
        .unwrap_or_default();
    if !problems.is_empty() {
        for problem in &problems {
            eprintln!("termfiles: {problem}");
        }
        fail("the config file has to be fixed before termfiles starts");
    }
    // `pick` opens on a file pane of its own, unless a layout is named
    // (`--layout`, or the config's `[layouts.default.pick]` for its kind).
    let configured = match &picking {
        Some(request) => settings
            .layouts
            .default
            .pick
            .for_kind(request.multiple, request.directory, request.save)
            .map(|(key, name)| (format!("pick.{key}"), name)),
        None => settings
            .layouts
            .default
            .start
            .as_deref()
            .map(|name| ("start".to_string(), name)),
    };
    let (layout, source) = match (&picking, &layout, configured) {
        (_, None, Some((key, name))) => termfiles_core::layout::resolve(
            Some(name),
            termfiles_core::layout::layouts_dir().as_deref(),
            is_icon,
        )
        .unwrap_or_else(|err| fail(&format!("`layouts.default.{key}` in the config: {err}"))),
        (Some(request), None, None) => (
            Layout::parse(
                &picking::layout_text(request),
                is_icon,
                termfiles_files_core::home_dir().as_deref(),
            )
            .unwrap_or_else(|err| fail(&err)),
            Source {
                path: None,
                text: picking::layout_text(request),
            },
        ),
        (_, layout, _) => termfiles_core::layout::resolve(
            layout.as_deref(),
            termfiles_core::layout::layouts_dir().as_deref(),
            is_icon,
        )
        .unwrap_or_else(|err| fail(&err)),
    };
    // Layer shell is a Wayland protocol. gpui picks X11 without a Wayland
    // display, and its X11 backend opens an ordinary window for a layer
    // surface instead of refusing, so the check is made here.
    if layout.layer_shell.is_some() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        fail("the layout asks for a layer-shell window, which needs a Wayland session");
    }
    (settings, layout, source)
}

/// The request `pick` runs with, noted for [`picked_nothing`].
fn picking_run(picking: Option<PickRequest>) -> Option<PickRequest> {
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

/// Where a layout with no `args` starts, from its one path (`termfiles
/// <path>`); `None` for a layout with `args`, whose panes take its paths as
/// they are built. Paths the layout cannot take end the run, saying why.
fn start_of(layout: &Layout, paths: &[PathBuf], reveal: bool) -> Option<app::Start> {
    if let Err(err) = termfiles_core::layout::check_args(layout, paths) {
        fail(&err);
    }
    if !layout.args.is_empty() {
        if reveal {
            fail("--reveal shows the one path of a layout with no `args`");
        }
        return None;
    }
    paths.first().map(|path| app::Start {
        path: path.clone(),
        reveal,
    })
}
