//! The folders a places pane lists: those `[places]` names in the config
//! file, or the usual ones (see [`places`]).

use std::path::{Path, PathBuf};

use termfiles_protocol::places::Place;
use termfiles_protocol::settings::PlacesSettings;

/// The icon of a folder named in `[places]` without one.
const FOLDER: &str = "folder";

/// The places to list: `dirs` in `[places]`, `~` the home folder; with none
/// given, the home folder, those of the desktop's own folders that exist
/// (as `user-dirs.dirs` names them, so in the user's language), and `/`.
pub fn places(settings: &PlacesSettings) -> Vec<Place> {
    let home = termfiles_files_core::home_dir();
    match &settings.dirs {
        Some(dirs) => dirs
            .iter()
            .map(|dir| {
                let path = termfiles_files_core::expand_user_path(&dir.path, home.as_deref());
                Place {
                    name: dir
                        .name
                        .clone()
                        .unwrap_or_else(|| name_of(&path, home.as_deref())),
                    icon: dir.icon.clone().unwrap_or_else(|| FOLDER.into()),
                    path,
                }
            })
            .collect(),
        None => {
            let desktop = [
                (dirs::desktop_dir(), "monitor"),
                (dirs::document_dir(), "file-text"),
                (dirs::download_dir(), "download"),
                (dirs::audio_dir(), "music"),
                (dirs::picture_dir(), "image"),
                (dirs::video_dir(), "film"),
            ];
            usual(home.as_deref(), desktop, |path| path.is_dir())
        }
    }
}

/// The usual places, of the home folder and the desktop's folders, each
/// with its icon, `is_dir` telling which exist.
fn usual(
    home: Option<&Path>,
    desktop: impl IntoIterator<Item = (Option<PathBuf>, &'static str)>,
    is_dir: impl Fn(&Path) -> bool,
) -> Vec<Place> {
    let place = |path: PathBuf, icon: &str| Place {
        name: name_of(&path, home),
        path,
        icon: icon.into(),
    };
    let mut places: Vec<Place> = home
        .map(|home| place(home.into(), "house"))
        .into_iter()
        .collect();
    for (path, icon) in desktop {
        // `user-dirs.dirs` gives the home folder for one the user has none of.
        let Some(path) = path.filter(|path| Some(path.as_path()) != home && is_dir(path)) else {
            continue;
        };
        if !places.iter().any(|known| known.path == path) {
            places.push(place(path, icon));
        }
    }
    places.push(place(PathBuf::from("/"), "hard-drive"));
    places
}

/// What a folder is shown as: `Home`, `/`, or its own name.
fn name_of(path: &Path, home: Option<&Path>) -> String {
    if Some(path) == home {
        return "Home".into();
    }
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use termfiles_protocol::settings::PlaceSetting;

    #[test]
    fn the_usual_places_are_those_there_are() {
        let home = Path::new("/home/u");
        let desktop = [
            (Some(PathBuf::from("/home/u/Desktop")), "monitor"),
            // No folder of its own.
            (Some(PathBuf::from("/home/u")), "file-text"),
            (Some(PathBuf::from("/home/u/ダウンロード")), "download"),
            (None, "music"),
            (Some(PathBuf::from("/home/u/Gone")), "image"),
        ];
        let places = usual(Some(home), desktop, |path| !path.ends_with("Gone"));
        let shown: Vec<(&str, &str)> = places
            .iter()
            .map(|place| (place.name.as_str(), place.icon.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Home", "house"),
                ("Desktop", "monitor"),
                ("ダウンロード", "download"),
                ("/", "hard-drive"),
            ]
        );
        assert_eq!(usual(None, [], |_| true)[0].path, Path::new("/"));
    }

    #[test]
    fn the_places_named_are_listed_in_their_order() {
        let settings = PlacesSettings {
            dirs: Some(vec![
                PlaceSetting {
                    path: "/srv/data".into(),
                    name: None,
                    icon: None,
                },
                PlaceSetting {
                    path: "/".into(),
                    name: Some("Root".into()),
                    icon: Some("hard-drive".into()),
                },
            ]),
        };
        let places = places(&settings);
        assert_eq!(
            places,
            [
                Place {
                    name: "data".into(),
                    path: "/srv/data".into(),
                    icon: FOLDER.into(),
                },
                Place {
                    name: "Root".into(),
                    path: "/".into(),
                    icon: "hard-drive".into(),
                },
            ]
        );
    }
}
