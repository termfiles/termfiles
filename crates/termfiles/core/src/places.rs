//! The folders a places pane lists: those `[places]` names in the config
//! file, or the usual ones (see [`places`]); or, once they were edited in the
//! window, those in a file of termfiles' own ([`PlacesFile`]). The config file
//! is never written: it may be made by Nix, and holds the user's comments.

use std::path::{Path, PathBuf};

use termfiles_protocol::IsIcon;
use termfiles_protocol::places::{Edit, Listed, Place};
use termfiles_protocol::settings::{PlacesSettings, Settings};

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

/// The file the folders are kept in once they were edited:
/// `~/.local/share/termfiles/places.toml`, or under `$XDG_DATA_HOME`.
pub fn path() -> Option<PathBuf> {
    Some(termfiles_files_core::data_home()?.join("termfiles/places.toml"))
}

/// The folders as edited in the window, over those the config file says. The
/// file says them as the config file would, in `[places]`, so it can be
/// pasted there.
///
/// It is read again for each edit, since another termfiles may have written
/// it.
pub struct PlacesFile {
    /// `None` with nowhere to keep it.
    file: Option<PathBuf>,
    /// What is listed until there is an edit.
    configured: Vec<Place>,
    is_icon: IsIcon,
}

impl Default for PlacesFile {
    fn default() -> Self {
        Self::new(None, Vec::new(), |_| false)
    }
}

impl PlacesFile {
    /// The folders kept in `file`, or `configured` while there is none.
    pub fn new(file: Option<PathBuf>, configured: Vec<Place>, is_icon: IsIcon) -> Self {
        Self {
            file,
            configured,
            is_icon,
        }
    }

    /// The folders the config file says.
    pub fn configured(&self) -> Listed {
        Listed {
            places: self.configured.clone(),
            edited: false,
        }
    }

    /// The folders to list. A file that cannot be used is an error, naming
    /// it and the key.
    pub fn read(&self) -> Result<Listed, String> {
        let Some(file) = &self.file else {
            return Ok(self.configured());
        };
        let text = match std::fs::read_to_string(file) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(self.configured());
            }
            Err(err) => return Err(format!("cannot read {}: {err}", file.display())),
        };
        let (settings, problems) = Settings::parse(&text, self.is_icon);
        if let Some(problem) = problems.first() {
            return Err(format!("{}: {problem}", file.display()));
        }
        Ok(Listed {
            places: places(&settings.places),
            edited: true,
        })
    }

    /// Do `edit` and save what comes of it. A file that cannot be read is
    /// left as it is, and the edit refused; [`Edit::Reset`] puts even that
    /// one aside, as `places.toml.old`.
    pub fn edit(&self, edit: Edit) -> Result<Listed, String> {
        let file = { self.file.as_ref() }.ok_or("there is no home folder to keep Places in")?;
        let home = termfiles_files_core::home_dir();
        let edit = match edit {
            Edit::Reset => {
                return match std::fs::rename(file, file.with_extension("toml.old")) {
                    Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                        Err(format!("cannot put {} aside: {err}", file.display()))
                    }
                    _ => Ok(self.configured()),
                };
            }
            Edit::Add { mut paths, before } => {
                paths.retain(|path| path.is_dir());
                if paths.is_empty() {
                    return Err("Places lists folders only".into());
                }
                Edit::Add { paths, before }
            }
            edit => edit,
        };
        let listed = self.read()?;
        let places = edited(listed.places.clone(), edit, home.as_deref());
        if places == listed.places {
            return Ok(listed);
        }
        crate::layout::write(file, &text_of(&places, home.as_deref())?)?;
        Ok(Listed {
            places,
            edited: true,
        })
    }
}

/// `places` after `edit`, which is no [`Edit::Reset`].
fn edited(mut places: Vec<Place>, edit: Edit, home: Option<&Path>) -> Vec<Place> {
    let (moved, before) = match edit {
        Edit::Add { paths, before } => {
            let mut added: Vec<Place> = Vec::new();
            for path in paths {
                if added.iter().any(|place| place.path == path) {
                    continue;
                }
                let known = places.iter().find(|place| place.path == path);
                added.push(known.cloned().unwrap_or_else(|| Place {
                    name: name_of(&path, home),
                    icon: FOLDER.into(),
                    path,
                }));
            }
            (added, before)
        }
        Edit::Move { place, before } => {
            // Taken off the list elsewhere since.
            if !places.contains(&place) {
                return places;
            }
            (vec![place], before)
        }
        Edit::Rename { place, name } => {
            let name = match name.trim() {
                "" => name_of(&place.path, home),
                name => name.to_string(),
            };
            replace(&mut places, &place, |known| known.name = name.clone());
            return places;
        }
        Edit::SetIcon { place, icon } => {
            replace(&mut places, &place, |known| known.icon = icon.clone());
            return places;
        }
        Edit::Remove(place) => {
            places.retain(|known| *known != place);
            return places;
        }
        Edit::Reset => return places,
    };
    // Where they go is found first, since `before` may be one of them: then
    // it is the first after it that stays.
    let at = before
        .and_then(|before| places.iter().position(|place| *place == before))
        .unwrap_or(places.len());
    let mut after = places.split_off(at);
    for part in [&mut places, &mut after] {
        part.retain(|place| !moved.contains(place));
    }
    places.extend(moved);
    places.append(&mut after);
    places
}

/// Do `change` to `place` in `places`, if it is still there.
fn replace(places: &mut [Place], place: &Place, change: impl Fn(&mut Place)) {
    for known in places.iter_mut().filter(|known| *known == place) {
        change(known);
    }
}

/// The text of a file listing `places`: `[[places.dirs]]` for each, with a
/// `name` and an `icon` where they are not what they would be anyway.
fn text_of(places: &[Place], home: Option<&Path>) -> Result<String, String> {
    let mut dirs = Vec::new();
    for place in places {
        if place.path.to_str().is_none() {
            return Err(format!(
                "{} cannot be kept in Places: its name is not UTF-8",
                place.path.display()
            ));
        }
        let mut dir = toml::Table::new();
        let path = termfiles_files_protocol::home_relative(&place.path, home);
        dir.insert("path".into(), path.into());
        if place.name != name_of(&place.path, home) {
            dir.insert("name".into(), place.name.clone().into());
        }
        if place.icon != FOLDER {
            dir.insert("icon".into(), place.icon.clone().into());
        }
        dirs.push(toml::Value::Table(dir));
    }
    let list = toml::Table::from_iter([("dirs".to_string(), toml::Value::Array(dirs))]);
    let file = toml::Table::from_iter([("places".to_string(), toml::Value::Table(list))]);
    let text = toml::to_string(&file).map_err(|err| err.to_string())?;
    Ok(format!(
        "# The folders of the places pane, as edited in termfiles, which writes\n\
         # this file again at each edit. They replace [places] in config.toml.\n\n{text}"
    ))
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

    fn listed(paths: &[&str]) -> Vec<Place> {
        paths
            .iter()
            .map(|path| Place {
                name: name_of(Path::new(path), None),
                path: path.into(),
                icon: FOLDER.into(),
            })
            .collect()
    }

    /// What `edit` makes of `/a`, `/b` and `/c`.
    fn after(edit: Edit) -> Vec<String> {
        edited(listed(&["/a", "/b", "/c"]), edit, None)
            .iter()
            .map(|place| place.name.clone())
            .collect()
    }

    fn one(path: &str) -> Place {
        listed(&[path]).remove(0)
    }

    #[test]
    fn folders_are_added_where_they_are_dropped() {
        let add = |paths: &[&str], before: Option<&str>| {
            after(Edit::Add {
                paths: paths.iter().map(PathBuf::from).collect(),
                before: before.map(one),
            })
        };
        assert_eq!(add(&["/x", "/y"], Some("/b")), ["a", "x", "y", "b", "c"]);
        assert_eq!(add(&["/x"], None), ["a", "b", "c", "x"]);
        assert_eq!(add(&["/x"], Some("/gone")), ["a", "b", "c", "x"]);
        assert_eq!(add(&["/c", "/x"], Some("/a")), ["c", "x", "a", "b"]);
        assert_eq!(add(&["/x", "/x"], None), ["a", "b", "c", "x"]);
    }

    #[test]
    fn a_place_is_moved_and_removed() {
        let to = |place: &str, before: Option<&str>| {
            after(Edit::Move {
                place: one(place),
                before: before.map(one),
            })
        };
        assert_eq!(to("/a", Some("/c")), ["b", "a", "c"]);
        assert_eq!(to("/c", Some("/a")), ["c", "a", "b"]);
        assert_eq!(to("/a", None), ["b", "c", "a"]);
        assert_eq!(to("/b", Some("/b")), ["a", "b", "c"]);
        assert_eq!(to("/gone", None), ["a", "b", "c"]);
        assert_eq!(after(Edit::Remove(one("/b"))), ["a", "c"]);
    }

    #[test]
    fn a_place_is_given_a_name_and_an_icon() {
        let rename = |place: &str, name: &str| {
            after(Edit::Rename {
                place: one(place),
                name: name.into(),
            })
        };
        assert_eq!(rename("/b", " Code "), ["a", "Code", "c"]);
        assert_eq!(rename("/gone", "Code"), ["a", "b", "c"]);
        let named = Place {
            name: "Code".into(),
            ..one("/b")
        };
        let blank = Edit::Rename {
            place: named.clone(),
            name: " ".into(),
        };
        assert_eq!(edited(vec![named], blank, None), [one("/b")]);
        let icon = Edit::SetIcon {
            place: one("/a"),
            icon: "star".into(),
        };
        assert_eq!(edited(vec![one("/a")], icon, None)[0].icon, "star");
    }

    #[test]
    fn what_is_saved_reads_back_the_same() {
        let home = termfiles_files_core::home_dir().expect("a home");
        let places_listed = vec![
            Place {
                name: "Home".into(),
                path: home.clone(),
                icon: "house".into(),
            },
            Place {
                name: "Work \"here\"".into(),
                path: home.join("src/日本 語"),
                icon: FOLDER.into(),
            },
            one("/srv"),
        ];
        for list in [places_listed, Vec::new()] {
            let text = text_of(&list, Some(&home)).unwrap();
            let (settings, problems) = Settings::parse(&text, |_| true);
            assert_eq!(problems, Vec::<String>::new(), "{text}");
            assert_eq!(places(&settings.places), list, "{text}");
        }
    }

    #[test]
    fn edits_are_kept_and_reset() {
        let dir = std::env::temp_dir().join(format!("termfiles-places-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("folder");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(dir.join("note"), "").unwrap();
        let file = dir.join("data/places.toml");
        let open = || PlacesFile::new(Some(file.clone()), listed(&["/a", "/b"]), |_| true);
        let add = |path: PathBuf| Edit::Add {
            paths: vec![path],
            before: None,
        };

        let kept = open();
        assert!(!kept.read().unwrap().edited);
        assert!(kept.edit(add(dir.join("note"))).is_err(), "a file");
        assert!(!file.exists(), "nothing to keep yet");
        let after = kept.edit(add(folder.clone())).unwrap();
        assert_eq!(after.places.len(), 3);
        // Another termfiles goes on from it.
        let other = open();
        assert_eq!(other.read().unwrap(), after);
        other.edit(Edit::Remove(one("/a"))).unwrap();
        let after = kept.edit(Edit::Remove(one("/b"))).unwrap();
        assert_eq!(after.places.len(), 1);
        assert!(after.edited);

        // One written by hand, and wrongly, is not written over.
        std::fs::write(&file, "[places]\ndirs = 3\n").unwrap();
        let refused = kept.edit(add(folder)).unwrap_err();
        assert!(refused.contains("places.dirs"), "{refused}");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "[places]\ndirs = 3\n"
        );
        assert_eq!(kept.edit(Edit::Reset).unwrap().places.len(), 2);
        assert!(!file.exists());
        assert!(file.with_extension("toml.old").exists());
        assert!(!open().read().unwrap().edited);
        kept.edit(Edit::Reset).expect("nothing to reset");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
