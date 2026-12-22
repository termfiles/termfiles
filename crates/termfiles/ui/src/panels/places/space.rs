//! How full a place or a drive is: at the right of its row what is free,
//! where the name leaves room for it, along the bottom a bar as long as it is
//! full, and all of it in the row's tooltip. Only for a folder where a file
//! system is mounted: the core says which are
//! ([`Command::Space`]).
//!
//! It is asked off the UI thread, each row by itself, since a drive may take
//! long to answer: the others do not wait for it, and it is not asked again
//! until it has.
//!
//! It is asked as the pane is drawn, when what is listed or mounted has
//! changed, and when it was last asked [`EVERY`] ago. So a pane that is not
//! drawn (behind another tab, or hidden) asks nothing, and asks at once when it
//! is shown again.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Task, div, px, relative, rgb};
use termfiles_files_ui::format_size;
use termfiles_protocol::work::Command;

use crate::places::Space;
use crate::settings::Theme;

use super::PlacesPanel;
use super::row::Row;

/// How long what was read is shown before it is read again.
const EVERY: Duration = Duration::from_secs(30);

/// How full a drive is when its bar turns to the color of an error.
const NEARLY_FULL: f32 = 0.9;

/// What is known of the rows' space.
#[derive(Default)]
pub struct Spaces {
    known: HashMap<PathBuf, Space>,
    /// Those asked and not answered yet.
    asked: HashSet<PathBuf>,
    /// The folders listed, and the drives mounted, when it was last asked;
    /// `None` once it is time to ask again.
    of: Option<(Vec<PathBuf>, Vec<PathBuf>)>,
    /// Waits until it is.
    _again: Option<Task<()>>,
}

impl Spaces {
    pub fn get(&self, row: &Row) -> Option<Space> {
        self.known.get(row.path()?).copied()
    }
}

impl PlacesPanel {
    /// Ask how full each of `rows` is, if it is time to.
    pub fn read_spaces(&mut self, rows: &[Row], cx: &mut Context<Self>) {
        let of: (Vec<PathBuf>, Vec<PathBuf>) = (
            rows.iter().filter_map(Row::path).cloned().collect(),
            crate::places::all_drives(cx)
                .iter()
                .filter_map(|drive| drive.at.clone())
                .collect(),
        );
        if self.spaces.of.as_ref() == Some(&of) {
            return;
        }
        for path in &of.0 {
            self.read_space(path.clone(), cx);
        }
        self.spaces.known.retain(|path, _| of.0.contains(path));
        self.spaces.of = Some(of);
        self.spaces._again = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor().timer(EVERY).await;
            let _ = panel.update(cx, |panel, cx| {
                panel.spaces.of = None;
                cx.notify();
            });
        }));
    }

    fn read_space(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self.spaces.asked.insert(path.clone()) {
            return;
        }
        let core = crate::work::Core::get(cx);
        let folder = path.clone();
        let reading = cx
            .background_executor()
            .spawn(async move { core.ask(|answer| Command::Space(folder, answer)) });
        cx.spawn(async move |panel, cx| {
            let space = reading.await;
            let _ = panel.update(cx, |panel, cx| {
                panel.spaces.asked.remove(&path);
                let before = match space {
                    Some(space) => panel.spaces.known.insert(path, space),
                    None => panel.spaces.known.remove(&path),
                };
                if before != space {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// What is free, as the row says it.
pub fn free(space: Space) -> String {
    format!("{} free", format_size(space.free))
}

/// All of it, as the row's tooltip says it.
pub fn in_full(space: Space) -> String {
    format!(
        "{} used of {}, {}",
        format_size(space.used),
        format_size(space.total),
        free(space)
    )
}

/// The bar along the bottom of a row.
pub fn bar(space: Space, theme: &Theme) -> impl IntoElement + use<> {
    let full = space.fullness();
    let color = if full > NEARLY_FULL {
        theme.files_error
    } else {
        theme.files_text_muted
    };
    div()
        .absolute()
        .left_2()
        .right_2()
        .bottom(px(1.0))
        .h(px(2.0))
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(theme.files_border))
        .child(div().h_full().w(relative(full)).bg(rgb(color)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_is_said_as_sizes_are() {
        let space = Space {
            used: 410_000_000_000,
            free: 64_500_000_000,
            total: 500_000_000_000,
        };
        assert_eq!(free(space), "64.5 G free");
        assert_eq!(in_full(space), "410.0 G used of 500.0 G, 64.5 G free");
    }
}
