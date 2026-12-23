//! Commands shown as blocks, and tall outputs as windows that scroll on
//! their own.

use std::time::{Duration, Instant};

use termfiles_terminal_core::Vt;
use termfiles_terminal_protocol::{
    Blocks, Foldable, FrameOutput, OutputHeight, PointerPos, Screen,
};

const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";
const ROWS: u16 = 14;

fn vt() -> Vt {
    let mut vt = Vt::new(30, ROWS).expect("vt");
    vt.set_blocks(Some(Blocks {
        output_rows: 5,
        trims_prompts: true,
    }));
    vt
}

fn run(vt: &mut Vt, name: &str, lines: usize) {
    vt.feed(format!("{PROMPT}{name}\r\n\x1b]133;C\x07").as_bytes());
    print(vt, name, 0..lines);
    vt.feed(b"\x1b]133;D;0\x07");
}

fn print(vt: &mut Vt, name: &str, lines: std::ops::Range<usize>) {
    for line in lines {
        vt.feed(format!("{name} {line}\r\n").as_bytes());
    }
}

fn drawn(vt: &mut Vt) -> Screen {
    let mut screen = Screen::new(30, ROWS);
    vt.update_screen(&mut screen);
    screen
}

fn line(cells: &[termfiles_terminal_protocol::Cell]) -> String {
    let text: String = cells.iter().map(|cell| cell.text_or_space()).collect();
    text.trim_end().to_owned()
}

/// What each row shows, up to the last that is not empty.
fn text(vt: &mut Vt) -> Vec<String> {
    let screen = drawn(vt);
    let mut rows: Vec<String> = (0..screen.rows).map(|row| line(screen.row(row))).collect();
    while rows.last().is_some_and(String::is_empty) {
        rows.pop();
    }
    rows
}

/// A command printing two lines, and one printing thirty.
fn two_run() -> Vt {
    let mut vt = vt();
    run(&mut vt, "short", 2);
    run(&mut vt, "long", 30);
    vt
}

/// The same, and a prompt.
fn two() -> Vt {
    let mut vt = two_run();
    vt.feed(PROMPT.as_bytes());
    vt
}

#[test]
fn a_tall_output_shows_its_last_rows() {
    let mut vt = two();
    assert_eq!(
        text(&mut vt),
        [
            "", "$ short", "short 0", "short 1", "", "$ long", "long 25", "long 26", "long 27",
            "long 28", "long 29", "", "$"
        ]
    );
    let screen = drawn(&mut vt);
    let window = &screen.windows[0];
    assert_eq!((window.top, window.rows), (6, 5));
    assert_eq!((window.above, window.below), (25, 0));
    assert!(window.next.is_empty());
    let frames: Vec<_> = screen
        .frames
        .iter()
        .map(|frame| (frame.top, frame.bottom))
        .collect();
    assert_eq!(frames, [(1, 4), (5, 11), (12, 13)]);
    assert_eq!(screen.cursor_cell, Some((2, 12)));
}

#[test]
fn an_output_scrolls_within_its_rows() {
    let mut vt = two();
    vt.scroll_output(8, -10);
    let rows = text(&mut vt);
    assert_eq!(rows[5], "$ long");
    assert_eq!(
        rows[6..11],
        ["long 15", "long 16", "long 17", "long 18", "long 19"]
    );
    assert_eq!(rows[12], "$", "what is below stays");
    let window = drawn(&mut vt).windows[0].clone();
    assert_eq!((window.above, window.below), (15, 10));
    assert_eq!(line(&window.next), "long 20");

    vt.scroll_output(6, -100);
    assert_eq!(text(&mut vt)[6], "long 0", "no further than its top");
    vt.scroll_output(6, 100);
    assert_eq!(text(&mut vt)[10], "long 29");
}

/// A running command's last rows are followed, unless it is scrolled.
#[test]
fn a_running_output_is_followed_at_its_end() {
    let mut vt = vt();
    vt.feed(format!("{PROMPT}run\r\n\x1b]133;C\x07").as_bytes());
    print(&mut vt, "run", 0..20);
    let shown = text(&mut vt);
    assert_eq!(shown[2..], ["run 16", "run 17", "run 18", "run 19"]);
    vt.scroll_output(3, -5);
    let before = text(&mut vt)[2..6].to_vec();
    print(&mut vt, "run", 20..25);
    assert_eq!(
        text(&mut vt)[2..6],
        before[..],
        "kept where it was scrolled"
    );
    vt.scroll_output(3, 100);
    print(&mut vt, "run", 25..26);
    assert!(text(&mut vt).contains(&"run 25".to_owned()));
}

#[test]
fn an_output_can_be_shown_whole() {
    let mut vt = two();
    assert_eq!(vt.output_height_at(8), Some(OutputHeight::Limited));
    assert_eq!(vt.output_height_at(2), None, "short enough");
    vt.toggle_output_height(8);
    let screen = drawn(&mut vt);
    assert!(screen.windows.is_empty());
    assert_eq!(line(screen.row(0)), "long 19");
    assert_eq!(vt.output_height_at(3), Some(OutputHeight::Full));
    vt.toggle_output_height(3);
    assert_eq!(drawn(&mut vt).windows.len(), 1);
}

/// The output of the block ending last but one in view, as the UI is told.
fn long_output(vt: &mut Vt) -> FrameOutput {
    let frames = drawn(vt).frames;
    frames[frames.len() - 2].output.expect("an output")
}

/// An output is as tall as it is made, on its own, and whole once it is
/// made as tall as it is.
#[test]
fn an_output_can_have_a_height_of_its_own() {
    let mut vt = two();
    let FrameOutput { first, rows, shown } = long_output(&mut vt);
    assert_eq!((rows, shown), (30, 5));
    vt.set_output_height(first, 3);
    assert_eq!(long_output(&mut vt).shown, 3);
    assert_eq!(
        text(&mut vt)[5..9],
        ["$ long", "long 27", "long 28", "long 29"]
    );
    vt.set_output_height(first, 0);
    assert_eq!(long_output(&mut vt).shown, 1, "never none");
    vt.set_output_height(first, 7);
    assert_eq!(drawn(&mut vt).windows[0].rows, 7, "taller than is allowed");

    // An output short enough to be shown whole can be made shorter, too.
    let short = drawn(&mut vt).frames[0].output.expect("an output");
    vt.set_output_height(short.first, 1);
    assert_eq!(drawn(&mut vt).windows.len(), 2);
    vt.set_output_height(short.first, 2);

    vt.set_output_height(first, 100);
    assert!(drawn(&mut vt).windows.is_empty());
    assert_eq!(vt.output_height_at(3), Some(OutputHeight::Full));
    vt.toggle_output_height(3);
    assert_eq!(long_output(&mut vt).shown, 5, "as all are again");
}

/// With no limit on any output, one can still be given a height.
#[test]
fn an_output_can_have_a_height_where_there_is_no_limit() {
    let mut vt = two();
    vt.set_blocks(Some(Blocks {
        output_rows: 0,
        trims_prompts: true,
    }));
    let output = long_output(&mut vt);
    assert_eq!(output.shown, 30);
    vt.set_output_height(output.first, 4);
    assert_eq!(long_output(&mut vt).shown, 4);
    assert_eq!(vt.output_height_at(6), Some(OutputHeight::Limited));
    vt.toggle_output_height(6);
    assert_eq!(long_output(&mut vt).shown, 30);
}

/// A running command's output keeps the height it is given as more comes,
/// and goes on following its end.
#[test]
fn a_running_output_keeps_its_height() {
    let mut vt = vt();
    vt.feed(format!("{PROMPT}run\r\n\x1b]133;C\x07").as_bytes());
    print(&mut vt, "run", 0..20);
    let output = drawn(&mut vt).frames[0].output.expect("an output");
    vt.scroll_output(3, -2);
    vt.set_output_height(output.first, 8);
    print(&mut vt, "run", 20..40);
    // Its last row is the empty one the cursor is on.
    let shown = text(&mut vt);
    assert_eq!(shown.len(), 9);
    assert_eq!(shown[8], "run 39");
}

/// Held, the view stays at its top as an output gets shorter or taller, and
/// follows the output again after.
#[test]
fn a_view_held_stays_as_an_output_changes_height() {
    let mut vt = two_run();
    run(&mut vt, "more", 30);
    vt.feed(PROMPT.as_bytes());
    let following = text(&mut vt);
    let output = long_output(&mut vt);
    vt.hold_view(true);
    assert_eq!(text(&mut vt), following);
    let top = drawn(&mut vt).frames[1].top;
    for rows in [2, 5, 12] {
        vt.set_output_height(output.first, rows);
        let screen = drawn(&mut vt);
        assert_eq!(line(screen.row(0)), following[0], "{rows} rows");
        assert_eq!(screen.frames[1].top, top);
        // Under the command.
        assert_eq!(screen.frames[1].bottom, top + 1 + rows as i32);
    }
    vt.set_output_height(output.first, 2);
    vt.hold_view(false);
    let screen = drawn(&mut vt);
    assert_eq!(screen.scroll_below, 0);
    assert_eq!(line(screen.row(ROWS - 2)), "$", "at the end again");
}

/// A folded output has no height to change, nor has what a program that
/// reads keys itself is drawing.
#[test]
fn some_outputs_have_no_height_to_change() {
    let mut vt = two();
    vt.toggle_fold(8);
    assert_eq!(drawn(&mut vt).frames[1].output, None);
    let mut vt = self::vt();
    vt.feed(format!("{PROMPT}menu\r\n\x1b]133;C\x07").as_bytes());
    print(&mut vt, "item", 0..10);
    assert!(drawn(&mut vt).frames[0].output.is_some());
    vt.set_reading_keys(true);
    assert_eq!(drawn(&mut vt).frames[0].output, None);
}

/// Each block says what can be done with it: its command copied, its output
/// folded, and shown whole or not.
#[test]
fn a_block_says_what_can_be_done_with_it() {
    let mut vt = two_run();
    run(&mut vt, "one", 1);
    run(&mut vt, "", 0);
    vt.feed(format!("{PROMPT}typing").as_bytes());
    let uses = |vt: &mut Vt, index: usize| {
        let uses = drawn(vt).frames[index].uses?;
        Some((uses.fold, uses.height))
    };
    let limited = (Some(Foldable::Fold), Some(OutputHeight::Limited));
    let count = drawn(&mut vt).frames.len();
    // Before the one with nothing typed, and the last.
    let long = count - 4;
    assert_eq!(uses(&mut vt, long), Some(limited));
    assert_eq!(uses(&mut vt, long + 1), Some((None, None)), "one row");
    let frames = drawn(&mut vt).frames;
    let text = |vt: &Vt, index: usize| vt.command_of(frames[index].block);
    assert!(frames[long].command);
    assert_eq!(text(&vt, long).as_deref(), Some("long"));
    assert_eq!(text(&vt, long + 1).as_deref(), Some("one"));
    assert!(!frames[count - 1].command, "not run yet");
    assert_eq!(uses(&mut vt, count - 1), None);

    let row = frames[long].uses.expect("uses").row;
    vt.toggle_output_height(row);
    let last = |vt: &mut Vt| {
        let screen = drawn(vt);
        let index = screen
            .frames
            .iter()
            .position(|it| it.block == frames[long].block);
        screen.frames[index.expect("in view")].uses.expect("uses")
    };
    assert_eq!(last(&mut vt).height, Some(OutputHeight::Full));
    let row = last(&mut vt).row;
    vt.toggle_fold(row);
    assert_eq!(last(&mut vt).fold, Some(Foldable::Unfold));
    assert_eq!(last(&mut vt).height, None);
}

/// Each block says how its command ended, which stays with it as the
/// terminal gets narrower, and none does while its command runs.
#[test]
fn a_block_says_how_its_command_ended() {
    let mut vt = vt();
    let statuses = |vt: &mut Vt| -> Vec<Option<Option<i32>>> {
        let frames = drawn(vt).frames;
        let runs = frames.iter().map(|frame| frame.run.map(|run| run.status));
        runs.collect()
    };
    // At the first prompt, with no command before it.
    vt.feed(b"\x1b]133;D;9\x07");
    vt.feed(format!("{PROMPT}fine\r\n\x1b]133;C\x07").as_bytes());
    vt.feed(b"long enough to wrap\r\n\x1b]133;D;0\x07");
    vt.feed(format!("{PROMPT}cd\r\n\x1b]133;C\x07\x1b]133;D;1\x07").as_bytes());
    vt.feed(format!("{PROMPT}sleep\r\n\x1b]133;C\x07").as_bytes());
    assert_eq!(statuses(&mut vt), [Some(Some(0)), Some(Some(1)), None]);
    vt.feed(b"\x1b]133;D\x07");
    vt.feed(PROMPT.as_bytes());
    let ended = [Some(Some(0)), Some(Some(1)), Some(None), None];
    assert_eq!(statuses(&mut vt), ended);
    // The rows of the first command's output rewrap, moving the others down.
    vt.resize(8, ROWS, 8, 16);
    let mut screen = Screen::new(8, ROWS);
    vt.update_screen(&mut screen);
    let frames = screen.frames.iter();
    let runs: Vec<_> = frames.map(|it| it.run.map(|run| run.status)).collect();
    assert!(runs.len() > 2 && ended.ends_with(&runs), "{runs:?}");
}

/// A command is said to run from its start, before it printed anything, to
/// its end; and not once a shell it runs is at a prompt.
#[test]
fn a_block_says_its_command_runs() {
    let mut vt = vt();
    let running = |vt: &mut Vt| -> Vec<bool> {
        let frames = drawn(vt).frames;
        let running = { frames.iter() }.map(|frame| frame.command && frame.running.is_some());
        running.collect()
    };
    vt.feed(format!("{PROMPT}ssh host").as_bytes());
    assert_eq!(running(&mut vt), [false], "being typed");
    vt.feed(b"\r\n\x1b]133;C\x07");
    assert_eq!(running(&mut vt), [true]);
    vt.feed(b"hello\r\n");
    assert_eq!(running(&mut vt), [true]);
    vt.feed(format!("{PROMPT}exit").as_bytes());
    assert_eq!(running(&mut vt), [false, false]);
    vt.feed(b"\r\n\x1b]133;C\x07");
    assert_eq!(running(&mut vt), [false, true]);
    vt.feed(b"\x1b]133;D;0\x07");
    assert_eq!(running(&mut vt), [false, false]);
}

/// How long a command ran goes by when its marks were read, not by when the
/// terminal got round to them.
#[test]
fn a_command_is_timed_by_when_its_output_was_read() {
    let mut vt = vt();
    let start = Instant::now();
    vt.feed_read_at(format!("{PROMPT}make\r\n\x1b]133;C\x07").as_bytes(), start);
    let took = Duration::from_millis(2500);
    vt.feed_read_at(b"done\r\n\x1b]133;D;0\x07", start + took);
    let run = drawn(&mut vt).frames[0].run.expect("ended");
    assert_eq!((run.took, run.status), (took, Some(0)));
}

/// Dropping the oldest rows of a long output keeps how the commands before
/// it ended.
#[test]
fn how_a_command_ended_outlives_a_long_output() {
    let mut vt = vt();
    vt.feed(format!("{PROMPT}a\r\n\x1b]133;C\x07a\r\n\x1b]133;D;3\x07").as_bytes());
    run(&mut vt, "long", 30_000);
    vt.feed(PROMPT.as_bytes());
    let frames = drawn(&mut vt).frames;
    let runs: Vec<_> = { frames.iter() }
        .map(|frame| frame.run.and_then(|run| run.status))
        .collect();
    assert!(runs.ends_with(&[Some(3), Some(0), None]), "{runs:?}");
}

/// A command is copied as typed: wrapped, it is one line, and of several
/// lines, it has them all.
#[test]
fn a_command_is_read_without_its_prompt() {
    let mut vt = vt();
    let long = "echo ".to_owned() + &"word ".repeat(10) + "end";
    for typed in [long.as_str(), "for x in a b\r\ndo echo"] {
        vt.feed(format!("{PROMPT}{typed}\r\n\x1b]133;C\x07out\r\n\x1b]133;D;0\x07").as_bytes());
        vt.feed(PROMPT.as_bytes());
        let frames = drawn(&mut vt).frames;
        let block = frames[frames.len() - 2].block;
        assert_eq!(vt.command_of(block), Some(typed.replace('\r', "")));
    }
}

/// What a program draws that reads keys itself is all shown: a menu.
#[test]
fn a_program_reading_keys_is_shown_whole() {
    let mut vt = vt();
    vt.feed(format!("{PROMPT}menu\r\n\x1b]133;C\x07").as_bytes());
    print(&mut vt, "item", 0..10);
    assert_eq!(drawn(&mut vt).windows.len(), 1);
    vt.set_reading_keys(true);
    assert!(drawn(&mut vt).windows.is_empty());
}

/// The empty rows a prompt starts with are left out, and those under the
/// command; not those in the output.
#[test]
fn the_empty_rows_at_a_prompts_edges_are_left_out() {
    const TALL: &str = "\x1b]133;A\x07\r\n~/dir\r\n$ \x1b]133;B\x07";
    let shown = |trims_prompts| {
        let mut vt = vt();
        vt.set_blocks(Some(Blocks {
            output_rows: 5,
            trims_prompts,
        }));
        // One with nothing typed, and then a command.
        vt.feed(format!("{TALL}\r\n{TALL}ls\r\n\x1b]133;C\x07\r\nfile\r\n").as_bytes());
        vt.feed(format!("\x1b]133;D;0\x07{TALL}").as_bytes());
        assert_eq!(
            text(&mut vt).len() as u16 - 1,
            drawn(&mut vt).cursor_cell.expect("it").1
        );
        text(&mut vt)
    };
    assert_eq!(
        shown(true),
        [
            "", "~/dir", "$", "", "~/dir", "$ ls", "", "file", "", "~/dir", "$"
        ]
    );
    // The first of its rows is above the view.
    assert_eq!(
        shown(false),
        [
            "", "~/dir", "$", "", "", "~/dir", "$ ls", "", "file", "", "", "~/dir", "$"
        ]
    );
}

/// A prompt with nothing on it yet is shown where the cursor is, and one
/// left so by its command is not left without a row.
#[test]
fn an_empty_prompt_keeps_a_row() {
    let mut vt = vt();
    vt.feed(b"\x1b]133;A\x07");
    assert_eq!(drawn(&mut vt).cursor_cell, Some((0, 1)));
    vt.feed(b"\r\n\r\n");
    let screen = drawn(&mut vt);
    let frame = screen.frames[0];
    assert!(frame.bottom > frame.top);
    assert!(screen.cursor_cell.is_some());
}

/// Going to the prompt before stops at its first row that is shown.
#[test]
fn a_prompt_is_gone_to_past_its_empty_rows() {
    let mut vt = vt();
    for n in 0..6 {
        vt.feed(format!("\x1b]133;A\x07\r\n$ \x1b]133;B\x07cmd {n}\r\n\x1b]133;C\x07").as_bytes());
        print(&mut vt, "out", 0..4);
        vt.feed(b"\x1b]133;D;0\x07");
    }
    vt.feed(PROMPT.as_bytes());
    vt.scroll_to_prompt(-1);
    let first = text(&mut vt)[0].clone();
    assert!(first.starts_with("$ cmd"), "{first}");
    vt.scroll_to_prompt(-1);
    let before = text(&mut vt)[0].clone();
    assert!(before.starts_with("$ cmd") && before < first, "{before}");
}

/// The command stays in view over its output, shown whole.
#[test]
fn the_command_is_pinned_over_its_output() {
    let mut vt = two();
    assert_eq!(drawn(&mut vt).pinned, None);
    vt.toggle_output_height(8);
    let pinned = drawn(&mut vt).pinned.expect("the command");
    assert_eq!(line(&pinned), "$ long");
}

/// Clearing the screen puts the prompt at the top, and what was there can
/// be scrolled back to.
#[test]
fn a_cleared_screen_starts_at_the_top() {
    let mut vt = two();
    vt.feed(b"\x1b[H\x1b[2J");
    vt.feed(PROMPT.as_bytes());
    assert_eq!(text(&mut vt), ["", "$"]);
    // Also once a tall output has scrolled the emulator's screen.
    vt.feed(b"next\r\n\x1b]133;C\x07");
    print(&mut vt, "next", 0..30);
    assert_eq!(text(&mut vt)[..3], ["", "$ next", "next 26"]);
    vt.scroll(-1);
    assert_eq!(text(&mut vt)[0], "$", "the prompt cleared away");
}

/// The alternate screen, and a shell that marks nothing, have no blocks.
#[test]
fn without_marks_there_are_no_blocks() {
    let mut plain = vt();
    print(&mut plain, "line", 0..30);
    assert!(drawn(&mut plain).frames.is_empty());
    let mut full = two();
    full.feed(b"\x1b[?1049h\x1b[Hvim");
    let screen = drawn(&mut full);
    assert!(screen.frames.is_empty());
    assert_eq!(line(screen.row(0)), "vim");
}

/// What is clicked is what is drawn there, in a window scrolled too.
#[test]
fn a_word_in_a_window_is_selected_where_it_is_shown() {
    let mut vt = two();
    vt.scroll_output(8, -10);
    let pos = PointerPos {
        col: 5,
        row: 7,
        x: 5.0 * 8.0 + 2.0,
        y: 7.0 * 16.0 + 2.0,
    };
    for _ in 0..2 {
        vt.select_press(pos);
        vt.select_release(pos);
    }
    assert_eq!(vt.selected_text().as_deref(), Some("16"));
    assert_eq!(drawn(&mut vt).selection[0].row, 7);
}

/// A view scrolled back stays put as an output in it scrolls.
#[test]
fn the_view_stays_as_an_output_at_its_top_scrolls() {
    let mut vt = two_run();
    run(&mut vt, "more", 30);
    run(&mut vt, "last", 30);
    vt.feed(PROMPT.as_bytes());
    vt.scroll(-5);
    let before = drawn(&mut vt);
    let window = &before.windows[0];
    assert!(window.top < 0, "its top is above the view: {}", window.top);
    vt.scroll_output(0, -3);
    let after = drawn(&mut vt);
    assert_eq!(after.scroll_above, before.scroll_above);
    assert_eq!(after.frames, before.frames);
    assert_ne!(line(after.row(0)), line(before.row(0)));
}

/// An image in a tall output is drawn only in the rows shown of it, and
/// goes with them as they scroll.
#[test]
fn an_image_is_cut_off_at_its_output() {
    let mut vt = vt();
    vt.feed(format!("{PROMPT}icat\r\n\x1b]133;C\x07").as_bytes());
    print(&mut vt, "before", 0..4);
    // A red pixel, four rows high.
    vt.feed(b"\x1b_Ga=T,f=24,s=1,v=1,c=2,r=4,q=2;/wAA\x1b\\\r\n");
    print(&mut vt, "after", 0..10);
    vt.feed(b"\x1b]133;D;0\x07");
    vt.feed(PROMPT.as_bytes());
    let placed = |vt: &mut Vt| -> Vec<_> {
        let screen = drawn(vt);
        let placements = screen.placements.iter();
        placements.map(|it| (it.row, it.rows, it.clip)).collect()
    };
    assert_eq!(placed(&mut vt), [], "above the rows shown");

    // The window is on rows 2 to 6 of the view.
    vt.scroll_output(3, -100);
    assert_eq!(text(&mut vt)[2], "before 0");
    assert_eq!(placed(&mut vt), [(6, 4, Some((2, 7)))]);
    vt.scroll_output(3, 6);
    assert_eq!(placed(&mut vt), [(0, 4, Some((2, 7)))]);
}
