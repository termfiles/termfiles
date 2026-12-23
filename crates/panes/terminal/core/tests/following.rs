//! Following an output as it is printed: what is told of it, put together, is
//! the output as a program writing to a file would have left it, whatever has
//! been dropped from the scrollback since.

use termfiles_terminal_core::Vt;
use termfiles_terminal_protocol::Printed;

const STARTED: &str = "\x1b]133;A\x07$ \x1b]133;B\x07run\r\n\x1b]133;C\x07";
const ENDED: &str = "\x1b]133;D;0\x07";
const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";

/// A file as it is written from what is told.
#[derive(Default)]
struct Saved {
    settled: String,
    rest: String,
    ended: bool,
}

impl Saved {
    fn take(&mut self, vt: &mut Vt, id: u64) {
        let Printed {
            settled,
            rest,
            ended,
        } = vt.take_printed(id).expect("followed");
        self.settled += &settled;
        (self.rest, self.ended) = (rest, ended);
    }

    fn text(&self) -> String {
        format!("{}{}", self.settled, self.rest)
    }
}

fn vt() -> Vt {
    let mut vt = Vt::new(20, 5).expect("vt");
    vt.resize(20, 5, 8, 16);
    // The shell says when a command ends.
    vt.feed(ENDED.as_bytes());
    vt.feed(STARTED.as_bytes());
    vt
}

/// Follow what is printed in `pieces`, after the first of them.
fn followed(pieces: &[&str]) -> (Vt, Saved) {
    let mut vt = vt();
    vt.feed(pieces[0].as_bytes());
    let following = vt.follow(None).expect("an output");
    assert!(!following.ended);
    let mut saved = Saved::default();
    for piece in &pieces[1..] {
        saved.take(&mut vt, following.id);
        vt.feed(piece.as_bytes());
    }
    saved.take(&mut vt, following.id);
    (vt, saved)
}

#[test]
fn what_is_told_is_the_whole_output() {
    let lines = |lines: std::ops::Range<usize>| -> String {
        lines.map(|n| format!("line {n}\r\n")).collect()
    };
    let wide = "x".repeat(130) + "\r\n";
    let cases: &[&[&str]] = &[
        &["a\r\n", "b\r\n"],
        &["a", "b", "c"],
        &["\r\n\r\na\r\n", "\r\n\r\n\r\n\r\n\r\n\r\n\r\n", "b\r\n"],
        &[
            "a\r\n   \r\n",
            "\r\n\r\n\r\n\r\n   \r\n\r\n\r\n",
            "b\r\n\r\n",
        ],
        &[&lines(0..3), &lines(3..40), &lines(40..41)],
        &[&wide, &wide, "end\r\n"],
        &["a\r\n", &wide[..70], &wide[70..], &lines(0..9)],
        // With no line end after it.
        &[&lines(0..9), "no end"],
    ];
    for pieces in cases {
        let printed = pieces.concat().replace("\r\n", "\n");
        // As Copy Output has it, without the empty lines around it.
        let printed: Vec<&str> = printed
            .trim_matches('\n')
            .trim_end()
            .split('\n')
            .map(str::trim_end)
            .collect();
        let whole = printed.join("\n") + "\n";
        let (mut vt, saved) = followed(pieces);
        assert_eq!(saved.text(), whole, "while it runs: {pieces:?}");
        assert!(!saved.ended);

        let mut all = pieces.to_vec();
        let ended = format!("{ENDED}{PROMPT}ls\r\n");
        all.push(&ended);
        let (_, saved) = followed(&all);
        assert_eq!(saved.text(), whole, "ended: {pieces:?}");
        assert!(saved.ended && saved.rest.is_empty());

        // And as Copy Output has it.
        assert_eq!(vt.last_output().map(|text| text + "\n"), Some(whole));
        vt.feed(ended.as_bytes());
    }
}

/// Far more than is kept of an output, in pieces that end anywhere.
#[test]
fn what_is_dropped_on_the_way_is_told() {
    const LINES: usize = 40_000;
    let mut text: String = (0..LINES).map(|n| format!("line {n}\r\n")).collect();
    let whole = text.replace("\r\n", "\n");
    text += ENDED;
    text += PROMPT;
    let mut vt = vt();
    let (first, rest) = text.as_bytes().split_at(100);
    vt.feed(first);
    let id = vt.follow(None).expect("an output").id;
    let mut saved = Saved::default();
    for piece in rest.chunks(70_001) {
        vt.feed(piece);
        saved.take(&mut vt, id);
    }
    assert!(vt.last_output().expect("an output").len() < whole.len());
    assert!(saved.ended);
    assert!(saved.text() == whole, "all of the lines, each once");
}

/// A line drawn over is told as it is left.
#[test]
fn a_progress_bar_is_told_as_it_ends() {
    let mut vt = vt();
    vt.feed(b"10%");
    let id = vt.follow(None).expect("an output").id;
    let mut saved = Saved::default();
    for percent in [20, 50, 100] {
        vt.feed(format!("\r{percent}%").as_bytes());
        saved.take(&mut vt, id);
        assert_eq!(saved.text(), format!("{percent}%\n"));
    }
    vt.feed(b"\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n");
    saved.take(&mut vt, id);
    assert_eq!(saved.text(), "100%\n1\n2\n3\n4\n5\n6\n");
}

/// The pane made narrower, and wider again, as it is printed.
#[test]
fn rewrapped_lines_are_told_once() {
    let mut vt = vt();
    let line = |n: usize| format!("{n} {}\r\n", "x".repeat(25));
    let whole: String = (0..60).map(|n| line(n).replace("\r\n", "\n")).collect();
    vt.feed(line(0).as_bytes());
    let id = vt.follow(None).expect("an output").id;
    let mut saved = Saved::default();
    for n in 1..60 {
        vt.feed(line(n).as_bytes());
        if n % 7 == 0 {
            vt.resize([12, 20, 40][n % 3], 5, 8, 16);
        }
        saved.take(&mut vt, id);
    }
    assert_eq!(saved.text(), whole);
}

/// Clearing the screen, or the scrollback too, loses only what was on it.
#[test]
fn it_goes_on_after_clearing() {
    for clear in ["\x1b[H\x1b[2J", "\x1b[H\x1b[2J\x1b[3J"] {
        let mut vt = vt();
        for n in 0..20 {
            vt.feed(format!("{n}\r\n").as_bytes());
        }
        let id = vt.follow(None).expect("an output").id;
        let mut saved = Saved::default();
        saved.take(&mut vt, id);
        vt.feed(clear.as_bytes());
        for n in 20..40 {
            vt.feed(format!("{n}\r\n").as_bytes());
            saved.take(&mut vt, id);
        }
        let text = saved.text();
        assert!(text.starts_with("0\n1\n2\n"), "{clear:?}: {text}");
        let after: String = (20..40).map(|n| format!("{n}\n")).collect();
        assert!(text.ends_with(&after), "{clear:?}: {text}");
    }
}

#[test]
fn one_that_has_ended_is_told_at_once() {
    let mut vt = vt();
    vt.feed(format!("a\r\nb\r\n{ENDED}{PROMPT}").as_bytes());
    let following = vt.follow(None).expect("an output");
    assert!(following.ended);
    let printed = vt.take_printed(following.id).expect("followed");
    assert_eq!((printed.settled.as_str(), printed.ended), ("a\nb\n", true));
    assert_eq!(vt.take_printed(following.id), None);
}

/// A shell that marks its prompts but not the end of a command.
#[test]
fn the_next_command_ends_it_too() {
    let mut vt = Vt::new(20, 5).expect("vt");
    vt.feed(STARTED.as_bytes());
    vt.feed(b"a\r\n");
    let id = vt.follow(None).expect("an output").id;
    vt.feed(format!("b\r\n{PROMPT}ls\r\n").as_bytes());
    let printed = vt.take_printed(id).expect("followed");
    assert_eq!((printed.rest.as_str(), printed.ended), ("a\nb\n", false));
    vt.feed(b"\x1b]133;C\x07other\r\n");
    let printed = vt.take_printed(id).expect("followed");
    assert_eq!((printed.settled.as_str(), printed.ended), ("a\nb\n", true));
}
