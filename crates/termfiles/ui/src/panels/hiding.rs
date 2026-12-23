//! Hiding the window and showing it again (`termfiles msg hide`, `show` and
//! `toggle`), its panes going on as they were meanwhile.
//!
//! gpui has no way to hide a window on Linux. So hiding closes it and keeps
//! what was in it, the [`Workspace`], which a new window shows later. Most of
//! gpui goes along with that: what an entity hears is handled in the window
//! it was drawn in last. What does not is seen to here:
//!
//! - What is bound to one window, such as what tells that a pane gained
//!   focus, is set up again in the new one ([`Workspace::after_showing`]).
//! - What needs a window and comes while there is none waits for the next:
//!   what a pane tells the workspace by [`Workspace::in_window`], and the
//!   end of a task by [`update_shown`]. What needs none goes on.
//!
//! One hidden from the start (`termfiles --hidden`) is not opened until it is
//! first shown.

use futures::channel::oneshot;
use gpui::{
    App, AsyncApp, Context, Entity, EntityId, FocusHandle, Global, QuitMode, WeakEntity, Window,
    WindowBounds, WindowHandle, WindowKind, WindowOptions,
};

use super::dragging::escape_lets_go;
use super::messages::refused_hidden;
use super::panel::Panel;
use super::workspace::Workspace;

/// Whether the window is hidden, and the tasks waiting for it to be shown.
#[derive(Default)]
struct Hidden {
    hidden: bool,
    waiting: Vec<oneshot::Sender<()>>,
}

impl Global for Hidden {}

fn is_hidden(cx: &App) -> bool {
    cx.try_global::<Hidden>()
        .is_some_and(|hidden| hidden.hidden)
}

/// Wait for the window to be shown, if it is hidden.
pub async fn until_shown(cx: &mut AsyncApp) {
    // Again, as it may be hidden once more before this goes on.
    while let Some(shown) = cx.update(|cx| {
        is_hidden(cx).then(|| {
            let (tell, shown) = oneshot::channel();
            cx.default_global::<Hidden>().waiting.push(tell);
            shown
        })
    }) {
        let _ = shown.await;
    }
}

/// Update `entity` in its window: once it is shown, if it is hidden. For the
/// end of a task, which may come while there is no window.
pub async fn update_shown<T: 'static, R>(
    entity: &WeakEntity<T>,
    cx: &mut AsyncApp,
    update: impl FnOnce(&mut T, &mut Window, &mut Context<T>) -> R,
) -> anyhow::Result<R> {
    until_shown(cx).await;
    entity.update_in(cx, update)
}

type Later = Box<dyn FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

/// What to do once the window is shown again, in order.
#[derive(Default)]
pub struct Missed(Vec<Later>);

impl Workspace {
    /// Do `what` in the window, once this update is done: once it is shown, if
    /// it is hidden.
    pub fn in_window(
        &mut self,
        cx: &mut Context<Self>,
        what: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if is_hidden(cx) {
            self.missed.0.push(Box::new(what));
            return;
        }
        let workspace = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = workspace.update_in(cx, what);
        });
    }

    /// Whether no pane would be left once the window is shown: each is a
    /// terminal whose program has ended, or closes with those.
    pub fn has_ended(&self, cx: &App) -> bool {
        let stays = |panel: EntityId| self.in_immutable(panel.into(), cx);
        let mut left = self.all_panels(cx);
        let mut closing: Vec<EntityId> = { left.iter() }
            .filter(|panel| match panel {
                Panel::Terminal(terminal) => !terminal.read(cx).pane.read(cx).is_running(),
                _ => false,
            })
            .map(Panel::id)
            .collect();
        let mut attachments = self.attachments.clone();
        while let Some(closed) = closing.pop() {
            if !stays(closed) {
                left.retain(|panel| panel.id() != closed);
                closing.extend(attachments.closed(closed));
            }
        }
        left.is_empty() && !self.groups.iter().any(|group| group.keep)
    }

    /// The program of a terminal has ended: with the window hidden and
    /// nothing left in it, there is nothing to stay for.
    pub fn quit_if_ended_hidden(&self, cx: &mut App) {
        if is_hidden(cx) && self.has_ended(cx) {
            cx.quit();
        }
    }

    /// Get the window ready to be hidden, or say why it cannot be. A name
    /// being typed is set, as it is when focus leaves it.
    fn before_hiding(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if self.picker.is_some() {
            return Err("a window choosing files cannot be hidden".into());
        }
        self.cancel_drag(window, cx);
        for panel in self.all_panels(cx) {
            match panel {
                Panel::Files(files) => files.update(cx, |files, cx| files.leave_fields(window, cx)),
                Panel::Places(places) => {
                    places.update(cx, |places, cx| places.finish_rename(true, window, cx));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Set up in the new window what was bound to the one before, and do what
    /// was missed meanwhile.
    fn after_showing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._escape = escape_lets_go(window, cx);
        for panel in self.all_panels(cx) {
            Self::watch_focus(&panel, window, cx);
            match panel {
                Panel::Files(files) => files.update(cx, |files, cx| files.renew_search(window, cx)),
                Panel::Terminal(terminal) => {
                    terminal.update(cx, |terminal, cx| terminal.renew_search(window, cx));
                }
                _ => {}
            }
        }
        for later in std::mem::take(&mut self.missed).0 {
            later(self, window, cx);
        }
        cx.notify();
    }
}

/// The app's window, which can be hidden and shown again, and what answers
/// `termfiles msg` for it.
pub struct HideableWindow {
    window: State,
    /// What a new window is opened with.
    options: Box<dyn Fn(&App) -> WindowOptions>,
    /// Open the first one, making what is in it.
    open: Box<Open>,
}

type Open = dyn Fn(WindowOptions, &mut App) -> anyhow::Result<WindowHandle<Workspace>>;

enum State {
    /// Not shown yet: gpui makes what is in a window only with the window, so
    /// there are no panes, and no shells, until then.
    Unopened,
    Shown(WindowHandle<Workspace>),
    Hidden {
        /// Held here alone, with no window to hold it.
        workspace: Entity<Workspace>,
        /// What had focus.
        focus: Option<FocusHandle>,
        /// Where the window was, and how large.
        bounds: WindowBounds,
    },
}

impl HideableWindow {
    /// One not shown yet, for `open` to open with `options`; the app goes on
    /// with no window until then.
    pub fn new(
        options: impl Fn(&App) -> WindowOptions + 'static,
        open: impl Fn(WindowOptions, &mut App) -> anyhow::Result<WindowHandle<Workspace>> + 'static,
        cx: &mut App,
    ) -> Self {
        cx.set_quit_mode(QuitMode::Explicit);
        Self {
            window: State::Unopened,
            options: Box::new(options),
            open: Box::new(open),
        }
    }

    /// Open the window for the first time.
    pub fn open(&mut self, cx: &mut App) -> anyhow::Result<WindowHandle<Workspace>> {
        let window = (self.open)((self.options)(cx), cx)?;
        self.window = State::Shown(window);
        // Closing the last pane takes the window with it, so quitting has to
        // come from that window going away, not from the platform's own count.
        cx.set_quit_mode(QuitMode::LastWindowClosed);
        cx.activate(true);
        Ok(window)
    }

    /// The window, unless it is hidden.
    pub fn window(&self) -> Option<WindowHandle<Workspace>> {
        match self.window {
            State::Shown(window) => Some(window),
            State::Unopened | State::Hidden { .. } => None,
        }
    }

    /// Answer a `termfiles msg` message (see [`Workspace::handle_message`]).
    pub fn answer(&mut self, message: &[String], cx: &mut AsyncApp) -> Result<String, String> {
        let words: Vec<&str> = message.iter().map(String::as_str).collect();
        match &self.window {
            State::Shown(window) => {
                let window = *window;
                match words.as_slice() {
                    ["hide" | "toggle"] => self.hide(window, cx),
                    ["show"] => window
                        .update(cx, |_, window, _| window.activate_window())
                        .map(|()| String::new())
                        .map_err(closed),
                    _ => handled(window, message, cx),
                }
            }
            State::Unopened | State::Hidden { .. } => match words.as_slice() {
                ["show" | "toggle"] => self.show(cx),
                ["hide"] => Ok(String::new()),
                ["close"] => {
                    cx.update(|cx| cx.quit());
                    Ok(String::new())
                }
                words => match &self.window {
                    State::Hidden { workspace, .. } => workspace.update(cx, |workspace, cx| {
                        workspace.handle_message_hidden(words, cx)
                    }),
                    _ => Err(refused_hidden(words)),
                },
            },
        }
    }

    fn hide(
        &mut self,
        window: WindowHandle<Workspace>,
        cx: &mut AsyncApp,
    ) -> Result<String, String> {
        window
            .update(cx, |workspace, window, cx| {
                workspace.before_hiding(window, cx)
            })
            .map_err(closed)??;
        // In an update of its own: what the one above put off is done by now.
        self.window = window
            .update(cx, |_, window, cx| {
                cx.default_global::<Hidden>().hidden = true;
                // The app goes on with no window.
                cx.set_quit_mode(QuitMode::Explicit);
                window.remove_window();
                State::Hidden {
                    workspace: cx.entity(),
                    focus: window.focused(cx),
                    bounds: window.window_bounds(),
                }
            })
            .map_err(closed)?;
        Ok(String::new())
    }

    fn show(&mut self, cx: &mut AsyncApp) -> Result<String, String> {
        let failed = |err| format!("cannot open the window: {err:#}");
        if matches!(self.window, State::Unopened) {
            return cx
                .update(|cx| self.open(cx))
                .map(|_| String::new())
                .map_err(failed);
        }
        let State::Hidden {
            workspace,
            focus,
            bounds,
        } = &self.window
        else {
            return Ok(String::new());
        };
        let window = cx
            .update(|cx| {
                let mut options = (self.options)(cx);
                // A layer surface is where and as large as its layout says.
                if !matches!(options.kind, WindowKind::LayerShell(_)) {
                    options.window_bounds = Some(*bounds);
                }
                let workspace = workspace.clone();
                workspace.update(cx, |workspace, _| workspace.just_shown = true);
                cx.open_window(options, |window, cx| {
                    if let Some(focus) = focus {
                        focus.focus(window, cx);
                    }
                    workspace
                })
            })
            .map_err(failed)?;
        self.window = State::Shown(window);
        let waiting = cx.update(|cx| {
            cx.set_quit_mode(QuitMode::LastWindowClosed);
            cx.activate(true);
            let hidden = cx.default_global::<Hidden>();
            hidden.hidden = false;
            std::mem::take(&mut hidden.waiting)
        });
        window
            .update(cx, |workspace, window, cx| {
                workspace.after_showing(window, cx)
            })
            .map_err(closed)?;
        for task in waiting {
            let _ = task.send(());
        }
        Ok(String::new())
    }
}

/// Have the workspace shown in `window` handle `message`.
fn handled(
    window: WindowHandle<Workspace>,
    message: &[String],
    cx: &mut AsyncApp,
) -> Result<String, String> {
    let reply = window
        .update(cx, |workspace, window, cx| {
            workspace.handle_message(message, window, cx)
        })
        .map_err(closed)?;
    // An action dispatched above has run by now (gpui runs it as that update
    // ends); its reply says what went wrong in it.
    window
        .update(cx, |workspace, _, _| workspace.message_ran(reply.clone()))
        .unwrap_or(reply)
}

fn closed(_: anyhow::Error) -> String {
    "the window has closed".into()
}
