//! A preview's core: which path it shows, and reading what that path holds
//! off the UI thread (see AGENTS.md, "How the crates are split").
//!
//! What a command changes is decided by `Preview::ask`, which reads
//! nothing; the read itself is [`read::load`], a job run off the UI thread
//! (see `termfiles-jobs-core`), whose result is handed to [`Preview::finish`].
//! So is the drawing of a PDF, strip by strip as it comes into view (see
//! [`strips`]), and the playing of a sound or a video, picture by picture (see
//! [`media`]).

#[cfg(feature = "media")]
pub mod media;
#[cfg(not(feature = "media"))]
#[path = "no_media.rs"]
pub mod media;
#[cfg(feature = "pdf")]
pub mod pdf;
#[cfg(not(feature = "pdf"))]
#[path = "no_pdf.rs"]
pub mod pdf;
pub mod read;
#[cfg(test)]
mod scratch;
pub mod strips;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use termfiles_jobs_core::Jobs;
use termfiles_preview_protocol::{Bitmap, Command, Content, DrawnStrip, Media, Pdf, Shown, State};

use media::{Playback, Stepped};
use read::Found;
use strips::Strips;

/// What a job did, for the read numbered `number`.
pub struct Done {
    number: u64,
    what: What,
}

enum What {
    Read(Found),
    /// The strip being drawn, if it could be.
    Drew(Option<Bitmap>),
    /// The sound or video being played.
    Played(Stepped),
    /// Nothing: one no longer shown was closed.
    Closed,
}

pub struct Preview {
    /// Whether a file holds an archive, which the application tells.
    is_archive: fn(&Path) -> bool,
    state: State,
    /// The number of the read last started: a read that finishes for an
    /// earlier one is of a path no longer shown, and is dropped.
    reading: u64,
    /// The strips of the PDF shown, if one is.
    strips: Option<Strips>,
    /// The sound or video shown, if one is.
    playback: Option<Playback>,
    /// Whether what is played is silenced, whichever it is.
    muted: bool,
    jobs: Jobs<Done>,
}

impl Preview {
    /// An empty preview, telling archives by `is_archive` and reading on
    /// `jobs`.
    pub fn new(is_archive: fn(&Path) -> bool, jobs: Jobs<Done>) -> Self {
        Self {
            is_archive,
            state: State::default(),
            reading: 0,
            strips: None,
            playback: None,
            muted: false,
            jobs,
        }
    }

    /// What is shown.
    pub fn state(&self) -> &State {
        &self.state
    }

    /// Do `command`, returning what is shown after it.
    pub fn handle(&mut self, command: Command) -> State {
        match command {
            Command::Show(path) => {
                if let Some(number) = self.ask(path.clone()) {
                    let is_archive = self.is_archive;
                    self.jobs.start(move || Done {
                        number,
                        what: What::Read(read::load(&path, is_archive)),
                    });
                }
            }
            Command::Clear => self.clear(),
            Command::ShowStrips { strips, width } => {
                if let Some((all, shown)) = self.pdf() {
                    all.show(strips, width, shown);
                    self.draw_next();
                }
            }
            Command::FitPicture { width, height } => {
                if let Some((playback, _)) = self.media() {
                    playback.fit((width, height));
                }
                self.play_on();
            }
            Command::TogglePlay => {
                if let Some((playback, shown)) = self.media() {
                    playback.toggle_play(shown);
                }
                self.play_on();
            }
            Command::Seek(to) => {
                if let Some((playback, shown)) = self.media() {
                    playback.seek(to, shown);
                }
                self.play_on();
            }
            Command::ToggleMute => {
                let muted = !self.muted;
                if let Some((playback, shown)) = self.media() {
                    playback.mute(muted, shown);
                    self.muted = muted;
                }
            }
        }
        self.state.clone()
    }

    /// Show `path`, unread: the number of the read to start, or `None`
    /// when it is the path shown already, which is not read again.
    fn ask(&mut self, path: PathBuf) -> Option<u64> {
        if self.state.path() == Some(path.as_path()) {
            return None;
        }
        self.clear();
        self.state.shown = Some(Shown {
            path,
            content: None,
        });
        Some(self.reading)
    }

    /// Show nothing. A read under way is of a path no longer shown.
    fn clear(&mut self) {
        self.reading += 1;
        self.strips = None;
        self.close_media();
        self.state.shown = None;
    }

    /// The PDF shown, if one is: its strips, and what is shown of them.
    fn pdf(&mut self) -> Option<(&mut Strips, &mut Pdf)> {
        match self.state.shown.as_mut()?.content.as_mut()? {
            Content::Pdf(shown) => Some((self.strips.as_mut()?, shown)),
            _ => None,
        }
    }

    /// The sound or video shown, if one is: what plays it, and what is shown of
    /// it.
    fn media(&mut self) -> Option<(&mut Playback, &mut Media)> {
        match self.state.shown.as_mut()?.content.as_mut()? {
            Content::Media(shown) => Some((self.playback.as_mut()?, shown)),
            _ => None,
        }
    }

    /// Go on playing what is shown, or do what else is asked of it, unless a job
    /// is at it: that one hears of it, and is followed by the next.
    fn play_on(&mut self) {
        let number = self.reading;
        if let Some(step) = self.playback.as_mut().and_then(Playback::next_step) {
            self.jobs.start(move || Done {
                number,
                what: What::Played(step()),
            });
        }
    }

    /// Stop playing what is shown, if anything is. On a job, as it takes a
    /// moment.
    fn close_media(&mut self) {
        if let Some(playback) = self.playback.take() {
            let (number, close) = (self.reading, playback.close());
            self.jobs.start(move || {
                close();
                Done {
                    number,
                    what: What::Closed,
                }
            });
        }
    }

    /// Draw the next strip to be drawn, if there is one.
    fn draw_next(&mut self) {
        let Some(strips) = &mut self.strips else {
            return;
        };
        if let Some((index, width)) = strips.start_next() {
            let (number, pdf) = (self.reading, strips.pdf.clone());
            self.jobs.start(move || Done {
                number,
                what: What::Drew(pdf.draw(index, width)),
            });
        }
    }

    /// Show what a job did: what is shown after it, or `None` if that is of a
    /// path or a strip no longer shown, which changes nothing.
    pub fn finish(&mut self, done: Done) -> Option<State> {
        if done.number != self.reading {
            return None;
        }
        match done.what {
            What::Read(found) => {
                let content = match found {
                    Found::Content(content) => content,
                    Found::Pdf(pdf) => {
                        let shown = Pdf {
                            pages: pdf.pages,
                            strips: pdf.strips.clone(),
                            drawn: BTreeMap::new(),
                        };
                        self.strips = Some(Strips::new(pdf));
                        Content::Pdf(shown)
                    }
                    Found::Media(source) => {
                        let (playback, shown) = Playback::new(source, self.muted);
                        self.playback = Some(playback);
                        Content::Media(shown)
                    }
                };
                self.state.shown.as_mut()?.content = Some(content);
            }
            What::Drew(bitmap) => {
                let (strips, shown) = self.pdf()?;
                let index = strips.finish();
                if let Some(index) = index {
                    let strip = bitmap.map_or(DrawnStrip::Failed, DrawnStrip::Drawn);
                    shown.drawn.insert(index, strip);
                }
                self.draw_next();
                index?;
            }
            What::Played(stepped) => {
                let (playback, shown) = self.media()?;
                playback.finish(stepped, shown);
                self.play_on();
            }
            What::Closed => return None,
        }
        Some(self.state.clone())
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.close_media();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use termfiles_jobs_core::jobs;

    fn never(_: &Path) -> bool {
        false
    }

    #[test]
    fn the_path_shown_already_is_not_read_again() {
        let mut preview = Preview::new(never, jobs().0);
        assert_eq!(preview.ask("/a".into()), Some(1));
        assert_eq!(preview.ask("/a".into()), None);
        assert_eq!(preview.ask("/b".into()), Some(2));
        assert_eq!(preview.state().path(), Some(Path::new("/b")));
        assert_eq!(preview.state().content(), None, "being read");
    }

    #[test]
    fn a_read_of_a_path_left_is_dropped() {
        let mut preview = Preview::new(never, jobs().0);
        let first = preview.ask("/a".into()).unwrap();
        let second = preview.ask("/b".into()).unwrap();
        let found = |number| Done {
            number,
            what: What::Read(Content::Image.into()),
        };
        assert_eq!(preview.finish(found(first)), None);
        assert_eq!(preview.state().content(), None);
        let state = preview.finish(found(second)).expect("the read of /b");
        assert_eq!(state.content(), Some(&Content::Image));
    }

    #[test]
    fn a_preview_cleared_shows_nothing_until_the_next() {
        let mut preview = Preview::new(never, jobs().0);
        let number = preview.ask("/a".into()).unwrap();
        assert_eq!(preview.handle(Command::Clear), State::default());
        let late = Done {
            number,
            what: What::Read(Content::Image.into()),
        };
        assert_eq!(preview.finish(late), None);
        assert!(preview.ask("/a".into()).is_some(), "read again");
    }
}

/// A PDF drawn as it is scrolled.
#[cfg(all(test, feature = "pdf"))]
mod pdf_tests {
    use super::*;
    use termfiles_jobs_core::{Job, jobs};
    use termfiles_preview_protocol::PAGE_WIDTH;

    use crate::scratch::{TempDir, a_pdf};

    fn never(_: &Path) -> bool {
        false
    }

    /// The strips drawn of the PDF shown, each with how wide.
    fn drawn(preview: &Preview) -> Vec<(usize, u32)> {
        let Some(Content::Pdf(pdf)) = preview.state().content() else {
            panic!("{:?}", preview.state());
        };
        { pdf.drawn.iter() }
            .map(|(index, strip)| match strip {
                DrawnStrip::Drawn(bitmap) => (*index, bitmap.width),
                DrawnStrip::Failed => panic!("strip {index} failed"),
            })
            .collect()
    }

    /// Pages in view are drawn, with two on either side, and the others are
    /// let go of. They are drawn as wide as they are shown, up to a limit.
    #[test]
    fn the_pages_in_view_are_drawn() {
        let dir = TempDir::new("preview-pages");
        let path = dir.join("doc.pdf");
        std::fs::write(&path, a_pdf(20)).unwrap();
        let (queue, out) = jobs();
        let mut preview = Preview::new(never, queue);
        let run = |preview: &mut Preview| {
            let mut ran = 0;
            while let Ok(job) = out.try_recv() {
                assert!(out.is_empty(), "one at a time");
                preview.finish(job.run());
                ran += 1;
            }
            ran
        };
        let show = |strips, width| Command::ShowStrips { strips, width };

        preview.handle(Command::Show(path));
        run(&mut preview);
        assert_eq!(
            drawn(&preview),
            [],
            "none before it is known what is in view"
        );

        preview.handle(show(0..1, 500));
        run(&mut preview);
        assert_eq!(drawn(&preview), [(0, 500), (1, 500), (2, 500)]);

        preview.handle(show(10..12, 500));
        run(&mut preview);
        let near: Vec<_> = (8..14).map(|index| (index, 500)).collect();
        assert_eq!(drawn(&preview), near);

        preview.handle(show(10..12, 500));
        assert_eq!(run(&mut preview), 0, "drawn already");
        preview.handle(show(10..12, 300));
        assert_eq!(run(&mut preview), 6, "drawn again as narrow as shown");
        preview.handle(show(19..20, 100_000));
        run(&mut preview);
        let widest: Vec<_> = (17..20).map(|index| (index, PAGE_WIDTH)).collect();
        assert_eq!(drawn(&preview), widest);
    }

    /// Scrolled on while a page is being drawn, that page is dropped, and the
    /// next to be drawn is one in view now.
    #[test]
    fn a_page_scrolled_past_is_not_shown() {
        let dir = TempDir::new("preview-pages-past");
        let path = dir.join("doc.pdf");
        std::fs::write(&path, a_pdf(20)).unwrap();
        let (queue, out) = jobs();
        let mut preview = Preview::new(never, queue);
        let next = || out.try_recv().map(Job::run).expect("a job");
        preview.handle(Command::Show(path));
        preview.finish(next());

        for first in [0, 10] {
            let strips = first..first + 1;
            preview.handle(Command::ShowStrips { strips, width: 256 });
        }
        assert_eq!(preview.finish(next()), None);
        assert!(preview.finish(next()).is_some());
        assert_eq!(drawn(&preview), [(10, 256)]);
    }
}
