//! The time passing beside a command that runs: drawn again every so often,
//! only while one is in view.

use std::time::{Duration, Instant};

use super::*;

/// How often it is drawn again: enough for its icon to be seen to turn.
const FRAME: Duration = Duration::from_millis(80);

impl TerminalPanel {
    /// The time to draw a command in view as running by, if one is, and see to
    /// it that it is drawn again. Nothing does that for a panel out of sight, as
    /// this is asked as it is drawn.
    pub(super) fn time_running(&mut self, cx: &mut Context<Self>) -> Option<Instant> {
        let runs = self.pane.read(cx).is_running()
            && self.look(cx, |screen| {
                { screen.frames.iter() }.any(|frame| frame.command && frame.running.is_some())
            });
        if !runs {
            self.turning = None;
            return None;
        }
        if self.turning.is_none() {
            self.turning = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(FRAME).await;
                let _ = this.update(cx, |panel, cx| {
                    panel.turning = None;
                    cx.notify();
                });
            }));
        }
        Some(Instant::now())
    }

    /// Whether the time beside a running command is to be drawn again.
    #[cfg(feature = "testing")]
    pub fn is_timing(&self) -> bool {
        self.turning.is_some()
    }
}
