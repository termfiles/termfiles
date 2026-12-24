//! A sound or a video: its picture, or what it is called, over a bar to play it
//! by.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, CursorStyle, Entity, Hitbox, HitboxBehavior, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Window, canvas, div, fill,
    img, point, px, rgb, size, svg,
};
use gpui_kit::component::tooltip::Tooltip;
use termfiles_preview_protocol::Media;

use crate::pane::PreviewPane;
use crate::textures::{Texture, let_go_of};
use crate::view::PreviewStyle;

/// How high the line is that shows how far it is, and its round handle.
const LINE: Pixels = px(4.0);
const HANDLE: Pixels = px(10.0);

/// The sound or video shown, as the UI holds it.
#[derive(Default)]
pub struct MediaShown {
    picture: Option<Texture>,
    /// How many pixels the core was last told there are for the picture.
    area: Option<(u32, u32)>,
    /// Where the bar's handle is, while it is dragged.
    dragged: Option<Duration>,
}

impl MediaShown {
    /// Show the picture `media` has now.
    pub fn sync(&mut self, media: &Media, cx: &mut App) {
        let now = media.picture.as_ref();
        if let (Some(shown), Some(now)) = (&self.picture, now)
            && shown.is_of(now)
        {
            return;
        }
        let before = std::mem::replace(&mut self.picture, now.map(Texture::new));
        let_go_of(before, cx);
    }

    pub fn close(self, cx: &mut App) {
        let_go_of(self.picture, cx);
    }

    /// Note that the picture has this many pixels. Whether it had others.
    pub fn now_in(&mut self, area: (u32, u32)) -> bool {
        self.area.replace(area) != Some(area)
    }

    /// The bar's handle is dragged to `at`, or let go: where it was.
    pub fn drag(&mut self, at: Option<Duration>) -> Option<Duration> {
        std::mem::replace(&mut self.dragged, at)
    }

    pub fn is_dragged(&self) -> bool {
        self.dragged.is_some()
    }

    /// The texture of the picture shown, if there is one.
    pub fn picture(&self) -> Option<&Texture> {
        self.picture.as_ref()
    }
}

/// `media`, filling the space given.
pub fn view(
    pane: Entity<PreviewPane>,
    shown: &MediaShown,
    media: &Media,
    style: PreviewStyle,
) -> AnyElement {
    let muted = rgb(style.muted);
    let picture = shown.picture().map(|picture| {
        img(picture.image.clone())
            .object_fit(ObjectFit::Contain)
            .size_full()
    });
    let is_video = media.size.is_some();
    let icon = (!media.pictured).then(|| {
        svg()
            .path("icons/music.svg")
            .size(px(64.0))
            .text_color(muted)
    });
    let area = div()
        .id("preview-media")
        .debug_selector(|| "preview-media".to_string())
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .children(picture)
        .children(icon)
        .when(media.pictured, |area| area.child(measure(pane.clone())))
        .on_click({
            let pane = pane.clone();
            move |_, _, cx| pane.update(cx, PreviewPane::toggle_play)
        });
    // What a video is called is seldom said, and its picture says more.
    let named = (!is_video).then(|| {
        let line = |said: &Option<String>| said.clone().map(|said| div().truncate().child(said));
        div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .px(px(8.0))
            .children(line(&media.title))
            .children(line(&media.artist).map(|line| line.text_xs().text_color(muted)))
    });
    let note = media.note.clone().map(|note| {
        div()
            .px(px(8.0))
            .text_xs()
            .text_color(muted)
            .debug_selector(|| "preview-note".to_string())
            .child(note)
    });
    div()
        .flex()
        .flex_col()
        .size_full()
        .gap(px(4.0))
        .child(area)
        .children(named)
        .children(note)
        .child(bar(pane, shown, media, style))
        .into_any_element()
}

/// Tells the core how large the picture may be, once that is laid out.
fn measure(pane: Entity<PreviewPane>) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let pixels = |length: Pixels| (f32::from(length) * window.scale_factor()) as u32;
            let area = (pixels(bounds.size.width), pixels(bounds.size.height));
            if area.0 > 0 && area.1 > 0 {
                cx.defer(move |cx| pane.update(cx, |pane, cx| pane.fit_picture(area, cx)));
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_full()
}

/// To play and pause it, see how far it is and go elsewhere in it, and mute it.
fn bar(
    pane: Entity<PreviewPane>,
    shown: &MediaShown,
    media: &Media,
    style: PreviewStyle,
) -> impl IntoElement {
    let at = shown.dragged.unwrap_or(media.position);
    let (play, play_icon) = if media.playing {
        ("Pause", "pause")
    } else {
        ("Play", "play")
    };
    let mute = media.muted.map(|muted| {
        let (label, icon) = if muted {
            ("Unmute", "volume-x")
        } else {
            ("Mute", "volume-2")
        };
        button("preview-mute", label, icon, style, {
            let pane = pane.clone();
            move |cx| pane.update(cx, PreviewPane::toggle_mute)
        })
    });
    let time = |time: Duration| {
        div()
            .flex_none()
            .text_xs()
            .text_color(rgb(style.muted))
            .child(clock(time))
    };
    let line = match media.duration {
        Some(duration) => seek_bar(pane.clone(), at, duration, style).into_any_element(),
        None => div().flex_1().into_any_element(),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .pb(px(6.0))
        .child(button("preview-play", play, play_icon, style, move |cx| {
            pane.update(cx, PreviewPane::toggle_play)
        }))
        .child(time(at))
        .child(line)
        .children(media.duration.map(time))
        .children(mute)
}

fn button(
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    style: PreviewStyle,
    click: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    let text = rgb(style.text);
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(move |style| style.bg(gpui::Hsla::from(text).opacity(0.12)))
        .child(
            svg()
                .path(format!("icons/{icon}.svg"))
                .size(px(16.0))
                .text_color(text),
        )
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        .on_click(move |_, _, cx| click(cx))
}

/// A line as long as the sound or video, filled as far as it is, and clicked or
/// dragged on to go there.
fn seek_bar(
    pane: Entity<PreviewPane>,
    at: Duration,
    duration: Duration,
    style: PreviewStyle,
) -> impl IntoElement {
    let track = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox: Hitbox, window, _| {
            window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
            let part = if duration.is_zero() {
                0.0
            } else {
                at.div_duration_f32(duration).clamp(0.0, 1.0)
            };
            let far = bounds.size.width * part;
            let line = |width: Pixels| {
                let top = bounds.center().y - LINE / 2.0;
                Bounds::new(point(bounds.left(), top), size(width, LINE))
            };
            let track = gpui::Hsla::from(rgb(style.muted)).opacity(0.35);
            window.paint_quad(fill(line(bounds.size.width), track).corner_radii(LINE / 2.0));
            window.paint_quad(fill(line(far), rgb(style.accent)).corner_radii(LINE / 2.0));
            let handle = Bounds::centered_at(
                point(bounds.left() + far, bounds.center().y),
                size(HANDLE, HANDLE),
            );
            window.paint_quad(fill(handle, rgb(style.accent)).corner_radii(HANDLE / 2.0));
            seek_by_mouse(pane, bounds, hitbox, duration, window);
        },
    )
    .size_full();
    div()
        .debug_selector(|| "preview-seek".to_string())
        .flex_1()
        .h(px(16.0))
        .child(track)
}

fn seek_by_mouse(
    pane: Entity<PreviewPane>,
    bounds: Bounds<Pixels>,
    hitbox: Hitbox,
    duration: Duration,
    window: &mut Window,
) {
    let to = move |x: Pixels| {
        let part = (x - bounds.left()) / bounds.size.width.max(px(1.0));
        duration.mul_f32(part.clamp(0.0, 1.0))
    };
    window.on_mouse_event({
        let pane = pane.clone();
        move |event: &MouseDownEvent, phase, window, cx| {
            if phase.bubble() && event.button == MouseButton::Left && hitbox.is_hovered(window) {
                pane.update(cx, |pane, cx| pane.drag_to(to(event.position.x), cx));
            }
        }
    });
    window.on_mouse_event({
        let pane = pane.clone();
        move |event: &MouseMoveEvent, phase, _, cx| {
            if phase.capture() && pane.read(cx).is_dragged() {
                pane.update(cx, |pane, cx| match event.pressed_button {
                    Some(MouseButton::Left) => pane.drag_to(to(event.position.x), cx),
                    // Let go outside the window.
                    _ => pane.let_go(cx),
                });
            }
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase.capture() && event.button == MouseButton::Left && pane.read(cx).is_dragged() {
            pane.update(cx, PreviewPane::let_go);
        }
    });
}

/// `1:05`, or `1:02:05` from an hour on.
fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_written_as_a_clock_shows_it() {
        let written = |seconds| clock(Duration::from_secs(seconds));
        assert_eq!(written(5), "0:05");
        assert_eq!(written(65), "1:05");
        assert_eq!(written(3725), "1:02:05");
    }
}
