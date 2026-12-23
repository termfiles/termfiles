//! Renaming an entry in its row: Files: Rename (`files::Rename`, F2) puts a
//! field in place of the name under the cursor, its name in it with all
//! but the extension selected. Enter sets the name typed, and so does focus
//! leaving the field (a click elsewhere); Escape (`files::CancelRename`)
//! leaves it as it was. Setting it renames as Rename always has, asking
//! first if `[confirm] rename` says to and settling a taken name as
//! `[name-taken]` says (see `panels::file_ops`).

use gpui::AnyElement;
use gpui_kit::component::input::{Input, InputEvent, InputState};

use crate::actions::files::{CancelRename, ConfirmRename};
use crate::panels::file_ops::NameFor;

use super::*;

/// A name being typed in a row.
pub struct Renaming {
    /// The entry it renames.
    path: PathBuf,
    input: Entity<InputState>,
    _events: Subscription,
}

impl FilesPanel {
    pub fn rename(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self
            .pane
            .read(cx)
            .state()
            .cursor_entry()
            .map(|entry| entry.path.clone())
        else {
            return;
        };
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        // All of it for a folder, or a name with no extension (`.bashrc`
        // is all name); else the name before the last dot.
        let stem = match name.rfind('.') {
            Some(dot) if dot > 0 && !path.is_dir() => dot,
            _ => name.len(),
        };
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |input, cx| {
            input.set_value(name.clone(), window, cx);
            input.set_selected_range(0..stem, cx);
            input.focus(window, cx);
        });
        let events = cx.subscribe_in(
            &input,
            window,
            |panel, _input, event: &InputEvent, window, cx| match event {
                InputEvent::Blur => panel.finish_rename(true, window, cx),
                // The field is as wide as the name in it.
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        self.renaming = Some(Renaming {
            path,
            input,
            _events: events,
        });
        cx.notify();
    }

    pub fn confirm_rename(
        &mut self,
        _: &ConfirmRename,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_rename(true, window, cx);
    }

    pub fn cancel_rename(&mut self, _: &CancelRename, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_rename(false, window, cx);
    }

    /// End the name being typed, `set` saying whether with the name typed,
    /// and give the listing focus if the field had it.
    pub fn finish_rename(&mut self, set: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Renaming { path, input, .. }) = self.renaming.take() else {
            return;
        };
        if input.read(cx).focus_handle(cx).contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        cx.notify();
        let name = input.read(cx).value().to_string();
        let unchanged = path.file_name().is_some_and(|old| old == name.as_str());
        if !set || name.is_empty() || unchanged {
            return;
        }
        // The workspace renames, and reads this panel as it does: put off
        // until this update is done.
        let (panel, workspace) = (cx.entity_id(), self.workspace.clone());
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.named(NameFor::Rename { panel, path }, name, window, cx);
            });
        });
    }

    /// Whether the name field has focus, which takes vim's keys away from
    /// the listing as the search field's does.
    pub fn rename_focused(&self, window: &Window, cx: &App) -> bool {
        self.renaming.as_ref().is_some_and(|renaming| {
            renaming
                .input
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
        })
    }

    /// Whose name is being typed, and what draws the field it is typed in.
    ///
    /// The field is the name as the row draws it, in the same place and
    /// size, with a line in the accent color under the name typed, growing
    /// as it is typed. Nothing around it moves the name: the line is laid
    /// over the row, not beside the text.
    ///
    /// The field itself takes the whole name column, and only the line is
    /// as wide as the name: a field fitted to the name scrolls it whenever
    /// the `Input` measures it a little wider, leaving the line past the
    /// end of the text.
    ///
    /// In a grid the name is centered, and so is the field, which starts
    /// where the name does: as wide as the name and a little more, for the
    /// caret after it, with as much again before it to keep the two in
    /// place. A name wider than its tile scrolls in it.
    pub fn name_field(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &App,
    ) -> Option<(PathBuf, impl Fn() -> AnyElement + 'static)> {
        let renaming = self.renaming.as_ref()?;
        let (input, accent, text) = (renaming.input.clone(), theme.accent, theme.files_text);
        // The font size the row's name is drawn in, over the `Input`'s own.
        // Not the row's line height, which is taller: the `Input` makes its
        // caret 0.85 of the line.
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let line = size * 1.25;
        // The underline, just under the letters that reach below the
        // baseline (g, y), rather than through them. The baseline is where
        // gpui puts it in a line: the font's height centered in the line,
        // the baseline its ascent down. The font's, not the name's, which
        // has no height while it is empty.
        let text_system = window.text_system();
        let font = text_system.resolve_font(&style.font());
        let (ascent, descent) = (
            text_system.ascent(font, size),
            text_system.descent(font, size),
        );
        let under = (line - ascent - descent) / 2.0 + ascent + descent + gpui::px(1.0);
        // What the row is drawn on, for the ends of a name scrolled out of
        // the field to fade into: the row under the cursor, the one renamed,
        // in the selection's color while it is selected.
        let pane = self.pane.read(cx).state();
        let behind = if pane.cursor.is_some_and(|ix| pane.is_selected(ix)) {
            theme.files_selection
        } else {
            theme.pane_background
        };
        let fade = size * 2.0;
        let name = renaming.input.read(cx).value().to_string();
        let typed = text_system
            .shape_line(name.clone().into(), size, &[style.to_run(name.len())], None)
            .width;
        let centered = self.is_grid(cx);
        let field = move || {
            let field = div()
                .key_context(context::FILES_RENAME)
                .debug_selector(|| "rename-field".to_string())
                .relative()
                .w_full()
                // One line tall, which the underline is placed in: what the
                // `Input` draws is taller, and would put it below the text.
                .h(line)
                .flex()
                .items_center()
                .text_color(gpui::rgb(text))
                .child(
                    Input::new(&input)
                        .appearance(false)
                        .p_0()
                        .w_full()
                        .min_w_0()
                        .h(line)
                        .line_height(line)
                        .text_size(size),
                )
                .child({
                    let input = input.clone();
                    // Drawn after the `Input`, so with how far it has
                    // scrolled the name this frame: a name longer than the
                    // column scrolls in it, and the line ends where the
                    // name does, not at the column's end (the `Input`
                    // leaves room for the caret after the last letter).
                    gpui::canvas(
                        |_, _, _| {},
                        move |bounds, _, window, cx| {
                            let scrolled = input.read(cx).scroll_offset().x;
                            let end = (typed + scrolled).min(bounds.size.width);
                            if end > gpui::px(0.0) {
                                let origin = gpui::point(bounds.left(), bounds.top() + under);
                                window.paint_quad(gpui::fill(
                                    gpui::Bounds::new(origin, gpui::size(end, gpui::px(1.0))),
                                    gpui::rgb(accent),
                                ));
                            }
                            // The ends of the name out of the field fade
                            // into the row, the underline with them: the
                            // start while it is scrolled off to the left,
                            // the rest while it runs past the right.
                            // A caret near an end is dimmed with it (see
                            // "Because of a library" in the README).
                            let solid: gpui::Hsla = gpui::rgb(behind).into();
                            let clear = solid.opacity(0.0);
                            let fade = fade.min(bounds.size.width / 3.0);
                            let mut fade_at = |left: gpui::Pixels, angle: f32| {
                                window.paint_quad(gpui::fill(
                                    gpui::Bounds::new(
                                        gpui::point(left, bounds.top()),
                                        gpui::size(fade, bounds.size.height),
                                    ),
                                    gpui::linear_gradient(
                                        angle,
                                        gpui::linear_color_stop(clear, 0.0),
                                        gpui::linear_color_stop(solid, 1.0),
                                    ),
                                ));
                            };
                            if scrolled < gpui::px(-0.5) {
                                fade_at(bounds.left(), 270.0);
                            }
                            if typed + scrolled > bounds.size.width + gpui::px(0.5) {
                                fade_at(bounds.right() - fade, 90.0);
                            }
                        },
                    )
                    .absolute()
                    .size_full()
                });
            if centered {
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(div().w(size))
                    .child(field.w(typed + size).flex_none().max_w_full())
                    .into_any_element()
            } else {
                field.into_any_element()
            }
        };
        Some((renaming.path.clone(), field))
    }
}

#[cfg(feature = "testing")]
impl FilesPanel {
    /// Whether a name is being typed in a row.
    pub fn is_renaming(&self) -> bool {
        self.renaming.is_some()
    }
}
