//! The links in a terminal's text: pointed out while Ctrl is held, opened
//! by Ctrl+click, and offered in the menu. "Hyperlink" in the code, as a
//! link there is what ties panes together (`super::super::link`).
//!
//! Which cells a link is in is asked of the core only for the cell under the
//! pointer, and only while Ctrl is held or the menu opens, so output going
//! by costs nothing more.

use super::*;

/// The most characters of an address on a line where it is shown, and
/// the most lines: enough for all that says which host it goes to (the core
/// opens none with more, see its `hyperlink` module).
const LINE: usize = 64;
const SHOWN: usize = 5 * LINE;

/// How many rows from the bottom the pointer has to be for the address to
/// be shown at the top instead, out of its way.
const NEAR_BOTTOM: f32 = 8.0;

/// How far, in pixels, the pointer may move between a press and its release
/// and still click: a hand is not perfectly still.
const SLIP: f64 = 4.0;

/// What is kept of the links under the pointer.
#[derive(Default)]
pub struct Hyperlinks {
    /// Where the pointer is on the pane, and the keys held, as last heard.
    pointer: Option<(gpui::Point<Pixels>, gpui::Modifiers)>,
    /// The link pointed out, which a click now would open.
    pub shown: Option<Hyperlink>,
    /// The address pressed on, and where, until the button comes up or the
    /// pointer has moved by [`SLIP`].
    pressed: Option<(String, gpui::Point<Pixels>)>,
}

/// `address` in lines of at most `width` characters, cut short if it is
/// very long.
fn lines_of(address: &str, width: usize) -> Vec<String> {
    let chars: Vec<char> = address.chars().collect();
    let mut shown: Vec<char> = chars.iter().copied().take(SHOWN).collect();
    if chars.len() > SHOWN {
        shown.push('…');
    }
    shown
        .chunks(width.max(8))
        .map(|line| line.iter().collect())
        .collect()
}

impl TerminalPanel {
    /// Whether the keys held make a click follow a link: Ctrl, or where the
    /// child has the mouse, Ctrl with the Shift that takes it back.
    fn follows_links(&self, modifiers: gpui::Modifiers, cx: &App) -> bool {
        modifiers.secondary() && !self.reports_mouse(modifiers, cx)
    }

    /// The link under this point of the window, if there is one.
    fn hyperlink_under(&self, position: gpui::Point<Pixels>, cx: &App) -> Option<Hyperlink> {
        // Off the grid's edge a pointer is taken for one on it, which is
        // right for a drag, but no link is there.
        self.area.get().filter(|area| area.contains(&position))?;
        let at = self.pointer_at(position)?;
        self.pane.read(cx).hyperlink_at(at.col, at.row)
    }

    /// The pointer is now at `pointer` with these keys held, or off the pane.
    pub fn pointer_moved(
        &mut self,
        pointer: Option<(gpui::Point<Pixels>, gpui::Modifiers)>,
        cx: &mut Context<Self>,
    ) {
        self.hyperlinks.pointer = pointer;
        self.find_hyperlink(cx);
    }

    /// The keys held changed, the pointer where it was.
    pub fn modifiers_changed(
        &mut self,
        event: &gpui::ModifiersChangedEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, modifiers)) = &mut self.hyperlinks.pointer {
            *modifiers = event.modifiers;
        }
        self.find_hyperlink(cx);
    }

    /// Point out the link under the pointer, if a click would open one: after
    /// the pointer, the keys held or the screen changed.
    pub fn find_hyperlink(&mut self, cx: &mut Context<Self>) {
        let selecting = self.grab.is_some() && self.hyperlinks.pressed.is_none();
        let found = self
            .hyperlinks
            .pointer
            .filter(|(_, modifiers)| !selecting && self.follows_links(*modifiers, cx))
            .and_then(|(position, _)| self.hyperlink_under(position, cx))
            .filter(|link| link.opens);
        if found != self.hyperlinks.shown {
            self.hyperlinks.shown = found;
            cx.notify();
        }
    }

    /// The left button went down, and not on the child's account: note the
    /// link there, for [`Self::release_hyperlink`]. A second click of two is
    /// the selection's, so that a double click opens one page.
    pub fn press_hyperlink(&mut self, event: &MouseDownEvent, cx: &App) {
        self.hyperlinks.pressed =
            if event.click_count == 1 && self.follows_links(event.modifiers, cx) {
                self.hyperlink_under(event.position, cx)
                    .filter(|link| link.opens)
                    .map(|link| (link.address, event.position))
            } else {
                None
            };
    }

    /// The pointer moved to `at` with the button held: far enough from where
    /// it pressed, it is selecting, not clicking.
    pub fn drag_off_hyperlink(&mut self, at: gpui::Point<Pixels>) {
        if let Some((_, from)) = &self.hyperlinks.pressed
            && (at - *from).magnitude() > SLIP
        {
            self.hyperlinks.pressed = None;
            self.hyperlinks.shown = None;
        }
    }

    /// The button came up: open the link it went down on, if the same link is
    /// still there.
    pub fn release_hyperlink(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((address, _)) = self.hyperlinks.pressed.take() else {
            return;
        };
        if self
            .hyperlink_under(event.position, cx)
            .is_some_and(|link| link.address == address)
        {
            self.open_address(address, window, cx);
        }
    }

    pub fn open_link(&mut self, link: &OpenLink, window: &mut Window, cx: &mut Context<Self>) {
        self.open_address(link.0.to_string(), window, cx);
    }

    pub fn copy_link(&mut self, link: &CopyLink, _window: &mut Window, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(link.0.to_string()));
    }

    /// Have the workspace open `address`: once this panel is done, as it may
    /// look at its panels on the way.
    fn open_address(&mut self, address: String, window: &mut Window, cx: &mut Context<Self>) {
        let (workspace, from) = (self.workspace.clone(), cx.entity_id());
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.open_hyperlink(address, from, window, cx);
            });
        });
    }

    /// `menu` with what can be done to the link under `position`, if there
    /// is one, and where it goes, if the text does not say it.
    ///
    /// The address comes after them: the menu's first Down goes to its first
    /// item, even one that only says something. And a link that does not open
    /// is offered no Open Link, rather than a disabled one, which the menu
    /// would still run by Enter (gpui-component 0.7.3).
    pub fn hyperlink_items(
        &self,
        menu: PopupMenu,
        position: gpui::Point<Pixels>,
        cx: &App,
    ) -> PopupMenu {
        let Some(link) = self.hyperlink_under(position, cx) else {
            return menu;
        };
        let address = gpui::SharedString::from(link.address);
        let said = link.hidden.then(|| lines_of(&address, LINE));
        menu.when(link.opens, |menu| {
            menu.menu("Open Link", Box::new(OpenLink(address.clone())))
        })
        .menu("Copy Link", Box::new(CopyLink(address)))
        .when_some(said, |menu, lines| {
            lines.into_iter().fold(menu, |menu, line| menu.label(line))
        })
        .separator()
    }

    /// Where the link pointed out goes, when its text does not say: in the
    /// pane's corner, as a browser shows it.
    pub fn hyperlink_address(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let link = self.hyperlinks.shown.as_ref().filter(|link| link.hidden)?;
        let (position, _) = self.hyperlinks.pointer?;
        let area = self.area.get()?;
        let theme = &crate::settings::get(cx).theme;
        let near_bottom = area.bottom() - position.y < self.metrics.line_height * NEAR_BOTTOM
            && position.y > area.center().y;
        let width = usize::from(self.pty_size.cols).saturating_sub(4).min(LINE);
        Some(
            div()
                .debug_selector(|| "hyperlink-address".into())
                .absolute()
                .left(px(4.0))
                .map(|label| {
                    if near_bottom {
                        label.top(px(4.0))
                    } else {
                        label.bottom(px(4.0))
                    }
                })
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(rgb(theme.pane_border))
                .bg(rgb(theme.pane_background))
                .text_color(rgb(theme.text))
                .font_family(self.style.font_family.clone())
                .text_size(self.style.font_size)
                .whitespace_nowrap()
                .children(lines_of(&link.address, width)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{SHOWN, lines_of};

    #[test]
    fn an_address_is_broken_into_lines_and_cut_when_very_long() {
        assert_eq!(lines_of("https://a.org/b", 10), ["https://a.", "org/b"]);
        let lines = lines_of(&"x".repeat(SHOWN + 5), 64);
        assert_eq!(lines.len(), 6);
        assert_eq!(lines[5], "…");
        assert_eq!(lines_of(&"x".repeat(SHOWN), 64).len(), 5);
    }
}
