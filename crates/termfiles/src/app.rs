//! The window: a dock holding the file pane and the terminals, plus the theme
//! and keys that go with it.
//!
//! The panels and their arrangement live in [`termfiles_ui`]'s `panels`, the actions in
//! its [`actions`](termfiles_ui::actions) and the keys in its
//! [`keymap`]. What is here is the
//! shell around them — the entry point and the theme.
//!
//! Actions are handled on the element that owns the state, not through a
//! global `Application::on_action`: an action dispatched on the view's path
//! already carries the window, while a global listener would have to reach
//! one with `WindowHandle::update` — and calling that from inside the action
//! re-enters the window and is refused (`update` returns `Err`, silently
//! doing nothing).

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::layer_shell::{
    Anchor, KeyboardInteractivity, LayerShellNotSupportedError, LayerShellOptions,
};
use gpui::{
    App, AppContext, Bounds, CursorHideMode, Menu, MenuItem, SharedString, TitlebarOptions,
    WindowBounds, WindowKind, WindowOptions, px, size,
};

use termfiles_core::archives::Archives;
use termfiles_core::places::PlacesFile;

use termfiles_core::{ipc, layout};
use termfiles_protocol::layout::{Edge, Keyboard, LayerShell, Layout, ShellLayer, Source};
use termfiles_protocol::picking::PickRequest;
use termfiles_protocol::places::Place;
use termfiles_protocol::settings::Settings;
use termfiles_ui::actions::workspace::{NewFiles, NewTerminal};
use termfiles_ui::pane_makers::PaneMakers;
use termfiles_ui::{HideableWindow, Workspace, keymap};

/// Give gpui-kit's theme the settings' colors and fonts. The dock's own parts
/// (tab bar, dividers, drop zones) are drawn in its colors, and so sit flush
/// with the panes instead of showing gpui-kit's gray; all the window's text but
/// a terminal's is in its fonts.
pub fn set_theme(settings: &Settings, cx: &mut App) {
    use gpui::{Hsla, font, rgb, rgba};

    let theme = &settings.theme;
    let solid = |color: u32| -> Hsla { rgb(color).into() };
    // The accent (the directory color) at a given alpha: drop zones and the
    // drag outline are laid over panes, so they must let them show.
    let accent = |alpha: u32| -> Hsla { rgba(theme.files_directory << 8 | alpha).into() };
    // Code, in a preview, is in the terminal's font, if there is such a font:
    // gpui would put one that is not monospaced in its place.
    let code = SharedString::from(&settings.terminal.font.family);
    let fonts = cx.text_system();
    let found = fonts.get_font_for_id(fonts.resolve_font(&font(code.clone())));
    let code = found
        .is_some_and(|found| found.family == code)
        .then_some(code);
    gpui_kit::component::Theme::update(cx, |dock| {
        if let Some(family) = &settings.font_family {
            dock.font_family = family.into();
        }
        if let Some(family) = code {
            dock.mono_font_family = family;
        }
        dock.background = solid(theme.pane_background);
        dock.foreground = solid(theme.text);
        dock.border = solid(theme.pane_border);
        dock.tab_bar = solid(theme.title_background);
        dock.tab = solid(theme.title_background);
        dock.tab_active = solid(theme.pane_background);
        dock.tab_foreground = solid(theme.button_text);
        dock.tab_active_foreground = solid(theme.title_text);
        dock.title_bar = solid(theme.title_background);
        dock.title_bar_border = solid(theme.pane_border);
        dock.secondary = solid(theme.title_background);
        dock.secondary_hover = solid(theme.button_hover_background);
        dock.secondary_active = solid(theme.button_hover_background);
        dock.secondary_foreground = solid(theme.button_text);
        dock.muted_foreground = solid(theme.files_text_muted);
        dock.drag_border = accent(0xff);
        dock.drop_target = accent(0x24);
    });
}

/// The window's size when a layout does not give one.
const DEFAULT_WINDOW: (f32, f32) = (1200.0, 760.0);

/// Where the window starts (`termfiles [--reveal] <path>`).
pub struct Start {
    pub path: PathBuf,
    /// Whether `path` is shown in the folder it is in, a folder too.
    pub reveal: bool,
}

impl Start {
    /// The folder the panes start in: `path`, or the folder it is in when
    /// it is a file or is revealed.
    pub fn folder(&self) -> PathBuf {
        if self.path.is_dir() && !self.reveal {
            return self.path.clone();
        }
        self.path
            .parent()
            .map_or_else(|| self.path.clone(), Path::to_path_buf)
    }
}

/// What the command line asked of the window.
pub struct Asked {
    /// What to choose, for a window that is a file chooser (`termfiles pick`).
    pub picking: Option<PickRequest>,
    /// The folder a file pane shows, or the file it shows in its folder
    /// (`termfiles <path>`).
    pub start: Option<Start>,
    /// The paths the layout's `"$args.N"` name, checked already.
    pub given: Vec<PathBuf>,
    /// Whether the window opens only once a message shows it (`--hidden`).
    pub hidden: bool,
}

/// Open the window, arranged as `layout` says, with `settings` (read from
/// the config file, already checked), or wait to be told to. `source` is where
/// the layout came from, which saving it writes back to.
pub fn open(mut layout: Layout, source: Source, settings: Settings, asked: Asked, cx: &mut App) {
    let Asked {
        picking,
        start,
        given,
        hidden,
    } = asked;
    // gpui-kit draws through its own theme. Without this the dock comes up in
    // its light palette, which does not match the panels.
    gpui_kit::init(cx);
    gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);

    set_theme(&settings, cx);

    // Settings first: the keymap and every panel read them.
    let places = termfiles_core::places::places(&settings.places);
    termfiles_ui::settings::install(cx, settings);

    install_keymap_or_exit(&layout, &source, cx);

    // gpui hides the mouse pointer on a key press until the mouse moves, and
    // by default also on any key that runs an action. In a file manager the
    // keys that run actions are navigation — the arrows, Enter — between
    // which the pointer is still in use, so at most typing (a key that
    // produces text) hides it.
    cx.set_cursor_hide_mode(if termfiles_ui::settings::get(cx).mouse.hide_while_typing {
        CursorHideMode::OnTyping
    } else {
        CursorHideMode::Never
    });

    cx.set_menus(vec![Menu {
        name: "Termfiles".into(),
        items: vec![
            MenuItem::action("New Terminal", NewTerminal),
            MenuItem::action("New File Pane", NewFiles),
        ],
        disabled: false,
    }]);

    let places_problem = install_core(places, cx).err();
    watch_drives(cx);
    pane_makers().register(cx);

    // Every pane without a `dir` of its own starts where it was asked to.
    if let Some(start) = &start {
        layout.root.start_in(&start.folder());
    }
    let info = ipc::Info {
        pid: std::process::id(),
        layout: layout_name(&source),
        app_id: layout.app_id.clone(),
    };
    let layout = Rc::new(layout);
    let options = {
        let layout = layout.clone();
        move |cx: &App| window_options(&layout, cx)
    };
    let first = move |options: WindowOptions, cx: &mut App| {
        let window = cx.open_window(options, |window, cx| {
            cx.new(|cx| {
                Workspace::new(&layout.root, &given, window, cx)
                    .with_saving(source.clone(), layout::layouts_dir())
            })
        })?;
        if let Some(problem) = &places_problem {
            let _ = window.update(cx, |workspace, _window, cx| {
                let _ = workspace.show_notice(Err(problem.clone()), cx);
            });
        }
        if let Some(start) = &start {
            let _ = window.update(cx, |workspace, window, cx| {
                workspace.start_at(&start.path, &start.folder(), start.reveal, window, cx);
            });
        }
        Ok(window)
    };
    let mut window = HideableWindow::new(options, first, cx);
    if !hidden {
        let window = window.open(cx).unwrap_or_else(|err| window_failed(err));
        if let Some(request) = picking {
            let _ = window.update(cx, |workspace, window, cx| {
                workspace.start_picking(request, window, cx);
            });
        }
    }
    if let Err(why) = listen_for_messages(window, info, cx) {
        if hidden {
            eprintln!("termfiles: nothing could show the hidden window: {why}");
            std::process::exit(1);
        }
        log::warn!("`termfiles msg` cannot reach this window: {why}");
    }
}

/// Install the keymap, the layout's rows over the config's and the
/// built-in ones, or say what is wrong with them and stop.
///
/// The layout's own rows are checked as strictly as the rest of it, but
/// whether an action exists can only be asked once the app is up: a bad
/// row stops termfiles here, before a window opens.
fn install_keymap_or_exit(layout: &Layout, source: &Source, cx: &mut App) {
    let Err(errors) = keymap::install(&layout.keymap, cx) else {
        return;
    };
    let file = source
        .path
        .as_ref()
        .map_or("the layout".to_string(), |path| path.display().to_string());
    for error in errors {
        eprintln!(
            "termfiles: {file}: keymap `{}` → `{}` in {}: {}",
            error.binding.keys,
            error.binding.runs(),
            error.binding.context,
            error.reason
        );
    }
    std::process::exit(1);
}

/// The window `layout` asks for: its size, centered, its app id and icon,
/// and a layer surface instead of a window if it asks for one.
fn window_options(layout: &Layout, cx: &App) -> WindowOptions {
    // A percentage is of the screen the window opens on; with no screen to
    // measure, of the default size.
    let screen = cx
        .primary_display()
        .map(|display| display.bounds().size)
        .map(|screen| (f32::from(screen.width), f32::from(screen.height)))
        .unwrap_or(DEFAULT_WINDOW);
    let width = layout
        .width
        .map_or(DEFAULT_WINDOW.0, |width| width.resolve(screen.0));
    let height = layout
        .height
        .map_or(DEFAULT_WINDOW.1, |height| height.resolve(screen.1));
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);

    let mut options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // Small, so a layout of one pane can make a small window.
        window_min_size: Some(size(px(320.0), px(200.0))),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from("Termfiles")),
            ..Default::default()
        }),
        // What desktops group windows and pick icons by: a layout can name
        // its own, to stand as an app of its own.
        app_id: Some(layout.app_id.clone()),
        // Wayland takes the icon from the app id's `.desktop` file; X11's
        // window managers read it off the window.
        icon: crate::app_icon::window_icon(),
        ..Default::default()
    };
    if let Some(shell) = &layout.layer_shell {
        // A layer surface has no title bar to draw, and the compositor, not a
        // minimum size, decides how small it gets.
        options.titlebar = None;
        options.window_min_size = None;
        options.kind = WindowKind::LayerShell(layer_shell_options(shell, &layout.app_id));
    }
    options
}

/// Say why the window could not open, and stop: the layout asked for this
/// window, and starting without it would be starting something else.
fn window_failed(err: anyhow::Error) -> ! {
    if err.downcast_ref::<LayerShellNotSupportedError>().is_some() {
        eprintln!(
            "termfiles: the layout asks for a layer-shell window, and this compositor \
             does not support layer shell (zwlr_layer_shell_v1)"
        );
    } else {
        eprintln!("termfiles: cannot open the window: {err:#}");
    }
    std::process::exit(1);
}

/// The name `termfiles msg --to` finds this window's layout by: its file's
/// name without `.toml`, or `default` for the built-in layout.
fn layout_name(source: &Source) -> String {
    source
        .path
        .as_deref()
        .and_then(|path| path.file_stem())
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "default".into())
}

/// Answer `termfiles msg` for this window, for as long as the app runs.
///
/// Without a socket nothing outside can reach the window; this says why.
fn listen_for_messages(
    mut window: HideableWindow,
    info: ipc::Info,
    cx: &mut App,
) -> Result<(), String> {
    let dir = ipc::socket_dir().ok_or("XDG_RUNTIME_DIR is not set")?;
    let (server, requests) = ipc::listen(&dir, info)
        .map_err(|err| format!("cannot listen in {}: {err}", dir.display()))?;
    // Quitting ends the process without dropping the task below, so the
    // socket is taken away here; a crash leaves it for `msg` to clean up.
    let socket = server.path().to_owned();
    cx.on_app_quit(move |_| {
        let _ = std::fs::remove_file(&socket);
        async {}
    })
    .detach();
    cx.spawn(async move |cx| {
        let _server = server;
        while let Ok(request) = requests.recv_async().await {
            let reply = window.answer(&request.args, cx);
            request.answer(reply);
        }
    })
    .detach();
    Ok(())
}

/// gpui's layer-shell options, from the layout's.
fn layer_shell_options(shell: &LayerShell, app_id: &str) -> LayerShellOptions {
    LayerShellOptions {
        namespace: shell
            .namespace
            .clone()
            .unwrap_or_else(|| app_id.to_string()),
        layer: match shell.layer {
            ShellLayer::Background => gpui::layer_shell::Layer::Background,
            ShellLayer::Bottom => gpui::layer_shell::Layer::Bottom,
            ShellLayer::Top => gpui::layer_shell::Layer::Top,
            ShellLayer::Overlay => gpui::layer_shell::Layer::Overlay,
        },
        anchor: shell
            .anchor
            .iter()
            .map(|edge| match edge {
                Edge::Top => Anchor::TOP,
                Edge::Bottom => Anchor::BOTTOM,
                Edge::Left => Anchor::LEFT,
                Edge::Right => Anchor::RIGHT,
            })
            .fold(Anchor::empty(), |all, edge| all | edge),
        exclusive_zone: shell.exclusive_zone.map(px),
        exclusive_edge: None,
        margin: {
            let [top, right, bottom, left] = shell.margin;
            Some((px(top), px(right), px(bottom), px(left)))
        },
        keyboard_interactivity: match shell.keyboard {
            Keyboard::None => KeyboardInteractivity::None,
            Keyboard::Exclusive => KeyboardInteractivity::Exclusive,
            Keyboard::OnDemand => KeyboardInteractivity::OnDemand,
        },
    }
}

/// How the UI makes each kind of pane, with its core (see
/// [`termfiles_ui::pane_makers`]).
pub fn pane_makers() -> PaneMakers {
    PaneMakers {
        files: termfiles_files::new_files,
        terminal: termfiles_terminal::new_terminal,
        // An archive is told as the file pane tells it, by its name or what
        // it starts with.
        preview: |cx| termfiles_preview::new_preview(termfiles_core::archives::holds_archive, cx),
        watch_folders: true,
    }
}

/// Install the app's core (see [`termfiles_ui::work`]), which lets file panes go
/// into archives (see [`termfiles_core::archives`]): mounts go under the
/// runtime directory, ones a termfiles that has exited left there are
/// unmounted (in the background), and this one's are unmounted at quit,
/// which writes back what was changed in them.
///
/// `places` are the folders the config file has a places pane list. They are
/// listed as they were last edited in the window; where the file that says so
/// cannot be used, as they are here, and why is the error.
fn install_core(places: Vec<Place>, cx: &mut App) -> Result<(), String> {
    let archives = Archives::for_this_process();
    if archives.is_none() {
        log::warn!("XDG_RUNTIME_DIR is not set, so archives open as files");
    }
    let places = PlacesFile::new(
        termfiles_core::places::path(),
        places,
        termfiles_ui::is_icon,
    );
    let (listed, outcome) = match places.read() {
        Ok(listed) => (listed, Ok(())),
        Err(problem) => (places.configured(), Err(problem)),
    };
    termfiles_ui::places::install(cx, listed);
    let core = Arc::new(termfiles_core::Core::new(archives).with_places(places));
    let cleaning = core.clone();
    cx.background_executor()
        .spawn(async move { cleaning.clean_up_after_others() })
        .detach();
    let quitting = core.clone();
    cx.on_app_quit(move |_| {
        quitting.unmount_all();
        async {}
    })
    .detach();
    termfiles_ui::work::Core::new(Arc::new(move |command| core.handle(command))).install(cx);
    outcome
}

/// Keep the drives a places pane lists as they are mounted and unmounted, for
/// as long as the app runs. Without that, it lists none.
fn watch_drives(cx: &mut App) {
    let told = match termfiles_core::drives::watch() {
        Ok(told) => told,
        Err(err) => return log::warn!("cannot watch what is mounted: {err}"),
    };
    cx.spawn(async move |cx| {
        while let Ok(drives) = told.recv_async().await {
            cx.update(|cx| termfiles_ui::places::install_drives(cx, drives));
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::layer_shell_options;
    use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer};
    use gpui::px;
    use termfiles_protocol::layout::{Edge, Keyboard, LayerShell, ShellLayer};

    #[test]
    fn a_layout_layer_shell_becomes_gpuis() {
        let shell = LayerShell {
            layer: ShellLayer::Overlay,
            anchor: vec![Edge::Top, Edge::Left, Edge::Right],
            keyboard: Keyboard::Exclusive,
            margin: [8.0, 1.0, 2.0, 3.0],
            exclusive_zone: Some(32.0),
            namespace: None,
        };
        let options = layer_shell_options(&shell, "termfiles-dropdown");
        assert_eq!(
            options.namespace, "termfiles-dropdown",
            "the app id stands in"
        );
        assert_eq!(options.layer, Layer::Overlay);
        assert_eq!(options.anchor, Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
        assert_eq!(
            options.keyboard_interactivity,
            KeyboardInteractivity::Exclusive
        );
        assert_eq!(options.margin, Some((px(8.0), px(1.0), px(2.0), px(3.0))));
        assert_eq!(options.exclusive_zone, Some(px(32.0)));

        let named = LayerShell {
            namespace: Some("mine".into()),
            ..shell
        };
        assert_eq!(layer_shell_options(&named, "termfiles").namespace, "mine");
    }
}
