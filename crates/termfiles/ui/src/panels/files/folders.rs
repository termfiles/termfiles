//! The list under a crumb of the address bar (see [`super::address`]): the
//! directory the crumb names, then the folders in it, narrowed by what is
//! typed over them. The one on the way to the directory shown is chosen
//! first, so its neighbours are a key away.

use gpui::{Pixels, SharedString, Task, px};
use gpui_kit::component::list::{ListDelegate, ListItem, ListState};
use gpui_kit::component::{ActiveTheme as _, Icon, IndexPath};

use termfiles_protocol::work;

use super::*;

/// How tall each row is.
const ROW: f32 = 28.0;

/// What the search field over the rows takes, with the room around them.
const AROUND: f32 = 34.0;

/// The tallest the list is drawn; more rows scroll.
const TALLEST: f32 = 360.0;

/// Somewhere a row of the list goes.
#[derive(Clone)]
pub struct Place {
    pub name: SharedString,
    pub path: PathBuf,
    /// The directory whose folders these are, rather than one of them.
    pub itself: bool,
}

/// What the list shows.
pub struct Folders {
    places: Vec<Place>,
    /// The places shown, those matching what is typed.
    matching: Vec<usize>,
    /// The folder to choose first, once read.
    towards: Option<PathBuf>,
    selected: Option<usize>,
    reading: bool,
    /// Why the folders could not be read.
    error: Option<SharedString>,
    panel: WeakEntity<FilesPanel>,
}

impl Folders {
    /// A list of `places`.
    pub fn of(places: Vec<Place>, panel: WeakEntity<FilesPanel>) -> Self {
        Self {
            matching: (0..places.len()).collect(),
            places,
            towards: None,
            selected: None,
            reading: false,
            error: None,
            panel,
        }
    }

    /// A list of `dir` and the folders in it, not read yet, on the way to
    /// `shown`.
    pub fn reading(dir: &Path, shown: &Path, panel: WeakEntity<FilesPanel>) -> Self {
        // The directory shown is no place to go: the pane is there.
        let itself = (dir != shown).then(|| Place {
            name: match dir.file_name() {
                Some(name) => format!("Go to “{}”", name.to_string_lossy()).into(),
                None => "Go to “/”".into(),
            },
            path: dir.to_path_buf(),
            itself: true,
        });
        let next = shown
            .strip_prefix(dir)
            .ok()
            .and_then(|rest| rest.components().next());
        Self {
            towards: next.map(|next| PathBuf::from(next.as_os_str())),
            reading: true,
            ..Self::of(itself.into_iter().collect(), panel)
        }
    }

    /// Read the folders in `dir` into `list`, off the UI thread, the hidden
    /// ones with `hidden`.
    pub fn read(
        list: &Entity<ListState<Self>>,
        dir: PathBuf,
        hidden: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let core = crate::work::Core::get(cx);
        let reading = cx.background_executor().spawn(async move {
            core.ask(|answer| work::Command::Folders {
                dir,
                hidden,
                answer,
            })
        });
        list.update(cx, |_, cx| {
            cx.spawn_in(window, async move |list, cx| {
                let read = reading.await;
                // Closed meanwhile, it wants none.
                let _ = list.update_in(cx, |list, window, cx| {
                    let chosen = list.delegate_mut().show(read);
                    list.set_selected_index(chosen.map(IndexPath::new), window, cx);
                    list.scroll_to_selected_item(window, cx);
                    cx.notify();
                });
            })
            .detach();
        });
    }

    /// Show the folders read; which row to choose.
    fn show(
        &mut self,
        read: Result<Vec<termfiles_files_protocol::Entry>, String>,
    ) -> Option<usize> {
        self.reading = false;
        match read {
            Ok(folders) => self.places.extend(folders.into_iter().map(|folder| Place {
                name: folder.name.into(),
                path: folder.path,
                itself: false,
            })),
            // Going to it would only say the same.
            Err(why) => {
                self.places.clear();
                self.error = Some(why.into());
            }
        }
        self.matching = (0..self.places.len()).collect();
        let towards = self.towards.as_ref()?;
        self.places
            .iter()
            .position(|place| !place.itself && place.path.file_name() == Some(towards.as_os_str()))
    }

    /// How tall the list is drawn, for every row it has: typing does not
    /// change it.
    pub fn height(&self) -> Pixels {
        let rows = self.places.len().max(1) + usize::from(self.error.is_some());
        px((AROUND + ROW * rows as f32).min(TALLEST))
    }

    /// Show the places whose names hold `typed`, whatever the case unless
    /// it has an uppercase letter, as the listing's search has it. The
    /// directory itself is not searched for.
    fn narrow(&mut self, typed: &str) {
        let exact = typed.chars().any(char::is_uppercase);
        self.matching = (0..self.places.len())
            .filter(|&ix| {
                let place = &self.places[ix];
                typed.is_empty()
                    || !place.itself
                        && if exact {
                            place.name.contains(typed)
                        } else {
                            place.name.to_lowercase().contains(typed)
                        }
            })
            .collect();
    }

    #[cfg(feature = "testing")]
    pub fn names(&self) -> Vec<String> {
        self.matching
            .iter()
            .map(|&ix| self.places[ix].name.to_string())
            .collect()
    }
}

impl ListDelegate for Folders {
    type Item = ListItem;

    fn perform_search(
        &mut self,
        query: &str,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.narrow(query);
        Task::ready(())
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.matching.len()
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let place = self.places.get(*self.matching.get(ix.row)?)?;
        let icon = if place.itself {
            "icons/folder-open.svg"
        } else {
            "icons/folder.svg"
        };
        let selector = format!("place {}", place.path.display());
        Some(
            ListItem::new(ix.row)
                .h(px(ROW))
                .px_2()
                .text_sm()
                .rounded(px(6.0))
                .accessibility_label(place.name.clone())
                .child(
                    div()
                        .debug_selector(move || selector.clone())
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Icon::empty()
                                .path(icon)
                                .size(px(14.0))
                                .flex_none()
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(div().min_w_0().truncate().child(place.name.clone())),
                ),
        )
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        // What went wrong takes two lines, where there is nothing else.
        let (text, color) = match &self.error {
            Some(why) => (why.clone(), cx.theme().danger),
            None if self.places.is_empty() => ("No folders".into(), cx.theme().muted_foreground),
            None => ("No name matches".into(), cx.theme().muted_foreground),
        };
        div().px_3().py_2().text_sm().text_color(color).child(text)
    }

    /// Short of a slow disk, gone before it is read: a line, not a shape
    /// flashing by.
    fn render_loading(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        div()
            .px_3()
            .py_2()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child("Reading…")
    }

    fn loading(&self, _: &App) -> bool {
        self.reading
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = ix.map(|ix| ix.row);
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let place = self
            .selected
            .and_then(|row| self.matching.get(row))
            .and_then(|&ix| self.places.get(ix));
        let Some(path) = place.map(|place| place.path.clone()) else {
            return;
        };
        // Going there closes the list, which is being updated here.
        let panel = self.panel.clone();
        window.defer(cx, move |window, cx| {
            let _ = panel.update(cx, |panel, cx| panel.go_to_chosen(path, window, cx));
        });
    }
}
