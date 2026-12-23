//! A short message in the window's corner: how a save went, or why a drop
//! was refused. It goes by itself after a few seconds; one saying what is
//! being waited for stays until that is done.

use gpui::prelude::*;
use gpui::{App, Context, IntoElement, SharedString, Task, div, px, rgb};

use super::hiding::until_shown;
use super::workspace::Workspace;

/// A message on screen.
pub struct Notice {
    pub text: SharedString,
    error: bool,
    /// Takes the notice down; dropped with it, so a newer one is not taken
    /// down early by an older one's timer. `None` for one that stays until
    /// what it waits for is done (see [`Workspace::show_waiting`]).
    _dismiss: Option<Task<()>>,
}

/// How long a notice stays on screen.
const NOTICE_SECONDS: u64 = 4;

impl Workspace {
    /// Show `outcome` for a few seconds, an error marked as one and logged,
    /// and hand it back.
    pub fn show_notice(
        &mut self,
        outcome: Result<String, String>,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let (text, error) = match outcome.clone() {
            Ok(text) => (text, false),
            Err(text) => {
                log::warn!("{text}");
                if let Some(heard) = &mut self.heard {
                    heard.push(text.clone());
                }
                (text, true)
            }
        };
        let dismiss = cx.spawn(async move |this, cx| {
            // Said while the window is hidden, it is there to read once shown.
            until_shown(cx).await;
            cx.background_executor()
                .timer(std::time::Duration::from_secs(NOTICE_SECONDS))
                .await;
            let _ = this.update(cx, |workspace, cx| {
                workspace.notice = None;
                cx.notify();
            });
        });
        self.notice = Some(Notice {
            text: text.into(),
            error,
            _dismiss: Some(dismiss),
        });
        cx.notify();
        outcome
    }

    /// Show `text` until [`Self::end_waiting`] takes it down: what is being
    /// waited for, while it is.
    pub fn show_waiting(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice = Some(Notice {
            text: text.into(),
            error: false,
            _dismiss: None,
        });
        cx.notify();
    }

    /// What [`Self::show_waiting`] showed as `text` is done: it goes, unless
    /// another notice has taken its place.
    pub fn end_waiting(&mut self, text: &str, cx: &mut Context<Self>) {
        let waiting = |notice: &Notice| notice._dismiss.is_none() && notice.text == text;
        if self.notice.as_ref().is_some_and(waiting) {
            self.notice = None;
            cx.notify();
        }
    }

    pub fn render_notice(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let notice = self.notice.as_ref()?;
        let theme = &crate::settings::get(cx).theme;
        Some(
            div()
                .absolute()
                .bottom(px(16.0))
                .right(px(16.0))
                .max_w(px(560.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(rgb(if notice.error {
                    theme.files_error
                } else {
                    theme.pane_border
                }))
                .bg(rgb(theme.pane_background))
                .text_color(rgb(theme.text))
                .child(notice.text.clone()),
        )
    }
}
