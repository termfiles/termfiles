//! What an entry is drawn with whether it is a row ([`super::list`]) or a
//! tile ([`super::grid`]): what a press on it does, what it drags and takes
//! dropped on it, its name, and the surface under it.

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, AppContext, Div, Entity, ExternalPaths, FontWeight, HighlightStyle,
    IntoElement, MouseButton, MouseDownEvent, SharedString, Stateful, StyledText, Window, div,
    prelude::*, px, rgb, svg,
};
use termfiles_files_protocol::{Command, Entry, Held, Row, State};

use super::{Drops, NameField, OpenHandler, RADIUS, drop_target};
use crate::drag::{DragPreview, Dragged, Origin, goes_into_folder, take_drops};
use crate::icon::icon_path;
use crate::pane::FilesPane;
use crate::style::FilesStyle;

/// What every entry of a frame is drawn with.
pub(super) struct Entries {
    /// The pane, for a click or a press to pick in.
    pane: Entity<FilesPane>,
    /// The pane as this frame draws it: what is selected, and where the
    /// cursor is.
    pub picked: State,
    /// Whether the cursor is outlined: only where the highlight alone would
    /// not show it, with more than its own entry selected, or its own not.
    outline_cursor: bool,
    pub on_drop: Option<Drops>,
    pub on_open: Option<OpenHandler>,
    /// The field to draw in place of a name, and whose.
    name_field: Option<(PathBuf, NameField)>,
    pub font: SharedString,
    pub style: FilesStyle,
}

impl Entries {
    pub fn new(
        pane: Entity<FilesPane>,
        picked: State,
        on_drop: Option<Drops>,
        on_open: Option<OpenHandler>,
        name_field: Option<(PathBuf, NameField)>,
        font: SharedString,
        style: FilesStyle,
    ) -> Self {
        let outline_cursor =
            picked.selection.len() > 1 || picked.cursor.is_some_and(|ix| !picked.is_selected(ix));
        Self {
            pane,
            picked,
            outline_cursor,
            on_drop,
            on_open,
            name_field,
            font,
            style,
        }
    }

    /// A press beside the entries, for what holds them to listen to: a press
    /// reaches an entry first, then what it is in, so one no entry took was
    /// on the space beside or below them.
    pub fn press_beside(&self) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + use<> {
        let pane = self.pane.clone();
        move |_, _, cx| {
            pane.update(cx, |pane, cx| pane.send(Command::PressBesideRows, cx));
        }
    }

    /// What the entry at `ix` is drawn in, named `kind` for the tests: it
    /// picks on a press or a click (and opens on a double one), drags the
    /// files picked, and for a directory, takes a drop into it. Under what
    /// the caller adds is its surface, covering as much of it as `cover`
    /// does.
    pub fn holder(
        &self,
        kind: &'static str,
        ix: usize,
        entry: &Entry,
        beside: Beside,
        cover: fn() -> Div,
    ) -> Stateful<Div> {
        let (font, style) = (self.font.clone(), self.style);
        let holder = div()
            .id((kind, ix))
            .debug_selector(selector(kind, &entry.path))
            .on_drag(
                Dragged::Files {
                    entries: self.picked.dragged_from(ix),
                    from: Origin::Files,
                },
                move |dragged, begun, _window, cx| {
                    cx.new(|_| DragPreview::new(dragged, begun, font.clone(), style))
                },
            )
            .external_drag_payload(|dragged: &Dragged, _window, _cx| dragged.external());
        // A directory takes a drop into itself.
        let (holder, takes_drops) = match &self.on_drop {
            Some(drops) if entry.kind.is_dir() => {
                let into = Some(entry.path.clone());
                (
                    take_drops(holder, drops.takes, into, drops.handler.clone()),
                    true,
                )
            }
            _ => (holder, false),
        };
        let surface = Surface {
            group: SharedString::from(format!("{kind}-{ix}")),
            selected: self.picked.is_selected(ix).then_some(beside),
            // The ends of a name being typed fade into the color behind it
            // (see `renaming.rs`), which is to stay the one it knows.
            hover: !self.is_renamed(entry),
            takes_drops,
        };
        let holder = holder
            .relative()
            .group(surface.group.clone())
            .child(surface.draw(cover(), style))
            .when(
                self.outline_cursor && self.picked.cursor == Some(ix),
                |this| {
                    // The surface ringed, rather than standing out past it.
                    this.child(
                        cover()
                            .rounded(px(RADIUS))
                            .border_1()
                            .border_color(rgb(style.text_muted)),
                    )
                },
            );
        self.take_pointer(holder, ix, entry)
    }

    /// Have `holder`, the entry at `ix`'s, pick on a press (the right
    /// button only pointing at it) and open on a double click.
    fn take_pointer(&self, holder: Stateful<Div>, ix: usize, entry: &Entry) -> Stateful<Div> {
        holder
            .on_mouse_down(MouseButton::Right, {
                let pane = self.pane.clone();
                move |_: &MouseDownEvent, _window, cx| {
                    pane.update(cx, |pane, cx| pane.send(Command::PointAt(ix), cx));
                }
            })
            .on_mouse_down(MouseButton::Left, {
                let pane = self.pane.clone();
                move |event: &MouseDownEvent, _window, cx| {
                    let held = held(event.modifiers);
                    pane.update(cx, |pane, cx| pane.send(Command::Press(ix, held), cx));
                }
            })
            .on_click({
                let (pane, on_open, entry) =
                    (self.pane.clone(), self.on_open.clone(), entry.clone());
                move |event, window, cx| {
                    let held = held(event.modifiers());
                    pane.update(cx, |pane, cx| pane.send(Command::Release(ix, held), cx));
                    // The first click of the two picked the row.
                    if event.click_count() == 2
                        && let Some(open) = &on_open
                    {
                        open(&entry, window, cx);
                    }
                }
            })
    }

    /// The entry's icon, `size` a side, in its name's color.
    pub fn icon(&self, entry: &Entry, size: f32) -> impl IntoElement + use<> {
        icon_of(entry, size, self.style)
    }

    /// Whether a name is being typed for `entry`.
    fn is_renamed(&self, entry: &Entry) -> bool {
        matches!(&self.name_field, Some((path, _)) if *path == entry.path)
    }

    /// The field drawn in place of `entry`'s name, while one is typed for
    /// it, keeping its presses to itself.
    pub fn field(&self, entry: &Entry) -> Option<AnyElement> {
        let (_, field) = self
            .name_field
            .as_ref()
            .filter(|_| self.is_renamed(entry))?;
        Some(
            div()
                .id("name-field")
                .flex_1()
                .min_w_0()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(field())
                .into_any_element(),
        )
    }
}

/// `entry`'s icon, `size` a side, in its name's color.
pub(super) fn icon_of(entry: &Entry, size: f32, style: FilesStyle) -> impl IntoElement + use<> {
    svg()
        .debug_selector(selector("file-icon", &entry.path))
        .path(icon_path(entry))
        .flex_none()
        .size(px(size))
        .text_color(rgb(style.name_color(entry.kind)))
}

/// Whether the entries above and below one are selected, where they touch
/// it: its own selection runs on into theirs.
#[derive(Clone, Copy, Default)]
pub(super) struct Beside {
    pub above: bool,
    pub below: bool,
}

impl Beside {
    /// Those beside the one at `place` of the rows `shown`, one below the other.
    pub fn of(place: usize, shown: &[Row], picked: &State) -> Self {
        let selected = |place: Option<usize>| {
            place
                .and_then(|place| shown.get(place))
                .is_some_and(|row| picked.is_selected(row.entry))
        };
        Self {
            above: selected(place.checked_sub(1)),
            below: selected(place.checked_add(1)),
        }
    }
}

/// What is drawn under an entry: its color while it is selected, under the
/// pointer, or a directory a drop would go into. It stops short of the
/// entry's sides, which keeps the color off the pane's edges, while the
/// whole entry takes the pointer.
pub(super) struct Surface {
    /// The group its entry is, which it follows the pointer by.
    pub group: SharedString,
    /// Selected, and whether the entries beside it are.
    pub selected: Option<Beside>,
    /// Whether it shows the pointer over it.
    pub hover: bool,
    pub takes_drops: bool,
}

impl Surface {
    pub fn draw(self, cover: Div, style: FilesStyle) -> impl IntoElement {
        let surface = match self.selected {
            // Rows selected one after another are one block, rounded and
            // edged around them all.
            Some(Beside { above, below }) => cover
                .bg(rgb(style.selection))
                .border_color(rgb(style.border))
                .border_x_1()
                .when(!above, |s| s.border_t_1().rounded_t(px(RADIUS)))
                .when(!below, |s| s.border_b_1().rounded_b(px(RADIUS))),
            None => cover.rounded(px(RADIUS)).when(self.hover, |s| {
                s.group_hover(self.group.clone(), |s| s.bg(style.wash()))
            }),
        };
        surface.when(self.takes_drops, |s| {
            s.group(DROP_SURFACE_GROUP)
                .can_drop(|dragged, _, _| goes_into_folder(dragged))
                .group_drag_over::<Dragged>(self.group.clone(), |s| drop_target(s, style))
                .group_drag_over::<ExternalPaths>(self.group, |s| drop_target(s, style))
        })
    }
}

/// The group a directory's surface is: named by nothing, and there only
/// for the hitbox it brings (see [`super::path_header`]).
const DROP_SURFACE_GROUP: &str = "file-surface";

/// What the tests find a part of a row by: `kind` and the entry's path.
pub(super) fn selector(kind: &'static str, path: &Path) -> impl Fn() -> String + use<> {
    let path = path.to_path_buf();
    move || format!("{kind} {}", path.display())
}

/// How a character the filter matched is drawn.
pub(super) const NAME_MARK: HighlightStyle = HighlightStyle {
    color: None,
    font_weight: Some(FontWeight::BOLD),
    font_style: None,
    background_color: None,
    underline: None,
    strikethrough: None,
    fade_out: None,
};

/// `name` with the characters at `marks` (byte offsets) in bold.
pub(super) fn marked_name(name: &str, marks: &[usize]) -> StyledText {
    let highlights: Vec<_> = marks
        .iter()
        .filter_map(|&at| {
            let len = name.get(at..)?.chars().next()?.len_utf8();
            Some((at..at + len, NAME_MARK))
        })
        .collect();
    StyledText::new(SharedString::from(name.to_owned())).with_highlights(highlights)
}

/// The keys gpui says are held, as a command takes them.
fn held(modifiers: gpui::Modifiers) -> Held {
    Held {
        shift: modifiers.shift,
        control: modifiers.control,
    }
}
