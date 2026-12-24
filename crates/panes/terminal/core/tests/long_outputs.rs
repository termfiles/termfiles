//! Dropping the oldest rows of an output that has grown long, so that it does
//! not push the commands before it out of the scrollback.

use libghostty_vt::TerminalOptions;
use libghostty_vt::screen::{CellContentTag, CellWide};
use libghostty_vt::terminal::{Mode, Point, PointCoordinate};
use std::fmt::Write as _;
use termfiles_terminal_core::Vt;
use termfiles_terminal_protocol::{Blocks, PointerPos, Screen};

type Terminal = libghostty_vt::Terminal<'static, 'static>;

const COLS: u16 = 60;
const ROWS: u16 = 24;

/// The rows kept of one output, and the most it has before some go.
const KEPT: usize = 10_000;
const MOST: usize = KEPT + 1_100;

/// The most when its rows come fast: a feed is looked at 16 KiB at a time.
const FAST_MOST: usize = KEPT + 5_000 + 16 * 1024 / 3;

fn vt() -> Vt {
    let mut vt = Vt::new(COLS, ROWS).expect("vt");
    vt.resize(COLS, ROWS, 8, 16);
    vt.set_blocks(Some(Blocks {
        output_rows: 10,
        trims_prompts: true,
    }));
    vt
}

/// A short command, then one whose output goes on.
const STARTED: &[u8] =
    b"\x1b]133;A\x07$ \x1b]133;B\x07short\r\n\x1b]133;C\x07kept\r\n\x1b]133;D;0\x07\
          \x1b]133;A\x07$ \x1b]133;B\x07long\r\n\x1b]133;C\x07";

fn started() -> Vt {
    let mut vt = vt();
    vt.feed(STARTED);
    vt
}

/// The rows before the long output: the short command's two, and its own.
const BEFORE: usize = 3;

fn total(vt: &Vt) -> usize {
    rows_of(vt.terminal())
}

fn rows_of(terminal: &Terminal) -> usize {
    terminal.total_rows().unwrap()
}

/// Everything there is to a row: what is in it, how it is drawn, and how it
/// is marked.
fn row(vt: &Vt, y: usize) -> String {
    row_of(vt.terminal(), y)
}

fn row_of(terminal: &Terminal, y: usize) -> String {
    let grid = |x| {
        let y = u32::try_from(y).unwrap();
        let point = Point::Screen(PointCoordinate { x, y });
        terminal.grid_ref(point).unwrap()
    };
    let mut text = String::new();
    let row = grid(0).row().unwrap();
    write!(
        text,
        "{:?} {:?} {:?}|",
        row.is_wrapped().unwrap(),
        row.is_wrap_continuation().unwrap(),
        row.semantic_prompt().unwrap()
    )
    .unwrap();
    for x in 0..COLS {
        let grid = grid(x);
        let cell = grid.cell().unwrap();
        let mut chars = ['\0'; 16];
        let count = grid.graphemes(&mut chars).unwrap();
        text.extend(&chars[..count]);
        if count == 0 {
            text.push('.');
        }
        // A cell left at the end of a row, where a wide character did not fit,
        // has a style as it is printed, but not once the row is rewrapped.
        if cell.wide().unwrap() == CellWide::SpacerHead {
            continue;
        }
        if cell.has_styling().unwrap() || cell.content_tag().unwrap() != CellContentTag::Codepoint {
            write!(text, "{:?}", grid.style().unwrap()).unwrap();
        }
        if cell.has_hyperlink().unwrap() {
            text.push('@');
        }
    }
    text
}

fn drawn(vt: &mut Vt) -> Screen {
    let mut screen = Screen::new(COLS, ROWS);
    vt.update_screen(&mut screen);
    screen
}

fn lines(screen: &Screen) -> Vec<String> {
    (0..screen.rows)
        .map(|row| {
            let cells = screen.row(row).iter();
            let text: String = cells.map(|cell| cell.text_or_space()).collect();
            text.trim_end().to_owned()
        })
        .collect()
}

/// Lines of all the kinds an output has, but links.
fn mixed(n: usize) -> String {
    match n % 9 {
        0 => format!("\x1b[31mred {n}\x1b[0m plain"),
        1 => format!("{n} {}", "wraps to more rows ".repeat(8)),
        2 => format!(
            "日本語 {n} é {}",
            if n.is_multiple_of(20) {
                "👩‍👩‍👧 e\u{301}"
            } else {
                ""
            }
        ),
        3 => String::new(),
        4 => format!("\x1b[44;1m{n} {}\x1b[0m", "全角".repeat(20)),
        5 => format!("\x1b[38;5;{}mcolour {n}\x1b[m", n / 9 % 16),
        _ => format!("{n}"),
    }
}

/// `with` has the rows `whole` has, but for those dropped.
fn compare(with: &Vt, whole: &Terminal, what: &str) {
    let (left, all) = (total(with), rows_of(whole));
    let gone = all - left;
    for y in 0..left {
        let was = if y < BEFORE { y } else { y + gone };
        assert_eq!(
            row(with, y),
            row_of(whole, was),
            "{what}: row {y}, {was} before"
        );
    }
    let cursor = |terminal: &Terminal| {
        let modes = [
            Mode::ORIGIN,
            Mode::SYNC_OUTPUT,
            Mode::IN_BAND_RESIZE,
            Mode::LEFT_RIGHT_MARGIN,
        ];
        (
            terminal.cursor_x().unwrap(),
            terminal.cursor_y().unwrap(),
            terminal.cursor_style().unwrap(),
            modes.map(|mode| terminal.mode(mode).unwrap()),
        )
    };
    assert_eq!(cursor(with.terminal()), cursor(whole), "{what}");
}

/// A terminal and a plain emulator given the same output.
struct Pair {
    with: Vt,
    whole: Terminal,
}

impl Pair {
    fn new() -> Self {
        let options = TerminalOptions {
            cols: COLS,
            rows: ROWS,
            max_scrollback: 128 * 1024 * 1024,
        };
        let mut whole = Terminal::new(options).unwrap();
        whole.resize(COLS, ROWS, 8, 16).unwrap();
        whole.vt_write(STARTED);
        Self {
            with: started(),
            whole,
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.with.feed(bytes);
        self.whole.vt_write(bytes);
    }

    fn dropped(&self) -> usize {
        rows_of(&self.whole) - total(&self.with)
    }

    /// Feed until rows have just been dropped.
    fn feed_until_dropped(&mut self, line: impl Fn(usize) -> String) {
        let before = self.dropped();
        for n in 0..40_000 {
            self.feed(format!("{}\r\n", line(n)).as_bytes());
            if self.dropped() > before {
                return;
            }
        }
        panic!("nothing was dropped");
    }
}

#[test]
fn a_long_output_leaves_the_commands_before_it() {
    let mut vt = started();
    for n in 0..200_000 {
        vt.feed(format!("line {n}\r\n").as_bytes());
    }
    let rows = total(&vt);
    assert!((KEPT..MOST + BEFORE).contains(&rows), "{rows} rows");
    vt.scroll(-1_000_000);
    let screen = drawn(&mut vt);
    let lines = lines(&screen);
    assert_eq!(lines[..4], ["", "$ short", "kept", ""]);
    assert_eq!(lines[4], "$ long");
    let dropped = 200_000 + BEFORE + 1 - rows;
    let digits = format!("{},{:03}", dropped / 1_000, dropped % 1_000);
    assert_eq!(lines[5], format!("… {digits} lines dropped"));
    assert_eq!(lines[6], "line 199991");
}

/// In one feed as in many.
#[test]
fn it_does_not_matter_how_the_output_arrives() {
    let mut vt = started();
    let output: String = (0..100_000).map(|n| format!("line {n}\r\n")).collect();
    vt.feed(output.as_bytes());
    assert!(total(&vt) < FAST_MOST);
    assert!(row(&vt, 1).contains("kept"));
}

/// The rows left are as they would be, and so is what comes after, whatever
/// state the program has put the terminal in.
#[test]
fn the_rows_left_are_the_same_as_if_none_were_dropped() {
    for (what, state, after) in [
        ("plain", "", ""),
        ("a style", "\x1b[1;32;45m", "\x1b[K"),
        ("a region", "\x1b[5;20r\x1b[20;1H", "\x1b[r\x1b[24;1H"),
        (
            "the origin mode",
            "\x1b[3;22r\x1b[?6h\x1b[20;1H",
            "\x1b[1;1Htop\x1b[20;1H",
        ),
        (
            "margins",
            "\x1b[?69h\x1b[2;50s\x1b[24;1H",
            "\x1b[?69l\x1b[24;1H",
        ),
        (
            "a saved cursor",
            "\x1b[5;9H\x1b[33m\x1b7\x1b[0m\x1b[24;1H",
            "\x1b8here\x1b[24;1H",
        ),
        ("line drawing", "\x1b(0", "qqq\x1b(B"),
        (
            "a saved cursor drawing lines",
            "\x1b(0\x1b7\x1b(B",
            "\x1b8qqq",
        ),
        ("synchronized output", "\x1b[?2026h", "\x1b[?2026l"),
        ("size reports", "\x1b[?2048h", "\x1b[?2048l"),
        (
            "a link",
            "\x1b]8;;https://example.com\x1b\\",
            "linked\x1b]8;;\x1b\\",
        ),
    ] {
        let mut pair = Pair::new();
        for n in 0..9_000 {
            pair.feed(format!("{}\r\n", mixed(n)).as_bytes());
        }
        // Scrolling within a region leaves the marks of a row that wrapped on
        // some of the empty ones, by where libghostty's pages end: none wraps on
        // the screen.
        pair.feed("short\r\n".repeat(usize::from(ROWS)).as_bytes());
        pair.feed(state.as_bytes());
        // Only line ends, which a region or a link cannot spoil the count of.
        if pair.dropped() == 0 {
            pair.feed_until_dropped(|_| String::new());
        } else {
            for _ in 0..4_000 {
                pair.feed(b"\r\n");
            }
        }
        compare(&pair.with, &pair.whole, what);
        pair.feed(after.as_bytes());
        pair.feed("still 全角 going\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ ".as_bytes());
        compare(&pair.with, &pair.whole, &format!("after {what}"));
    }
}

/// On and on, a batch after another.
#[test]
fn output_goes_on_the_same_after_rows_were_dropped() {
    let mut pair = Pair::new();
    for n in 0..20_000 {
        pair.feed(format!("{}\r\n", mixed(n)).as_bytes());
    }
    assert!(pair.dropped() > 3 * 2_000, "{}", pair.dropped());
    compare(&pair.with, &pair.whole, "at the end");
    assert_eq!(
        pair.with.last_output().map(|text| text.len() > 10_000),
        Some(true)
    );
}

/// However many styles and combined characters the rows have, some are dropped
/// and the rest left whole: with few they are moved, with more printed again.
#[test]
fn rows_are_kept_whole_however_much_is_in_them() {
    for (cols, styles, combined) in [
        (20, 30, 0),
        (60, 36, 20),
        (60, 45, 0),
        (60, 1, 120),
        (60, 1, 700),
        (200, 38, 20),
        (200, 200, 0),
        (200, 1, 600),
    ] {
        let mut pair = Pair::new();
        pair.with.resize(cols, ROWS, 8, 16);
        pair.whole.resize(cols, ROWS, 8, 16).unwrap();
        let page = 47_000 / usize::from(cols);
        // Plain at first, so that the pages they are moved into are new ones.
        for n in 0..18_000 {
            let line = if n < 3_000 {
                format!("{n}")
            } else {
                let style = n % styles;
                let emoji = if (n * combined) % page < combined {
                    "👩‍👩‍👧"
                } else {
                    ""
                };
                let more = if combined > page { emoji } else { "" };
                format!("\x1b[38;2;{style};9;9m{n}{emoji}{more}\x1b[0m")
            };
            pair.feed(format!("{line}\r\n").as_bytes());
        }
        assert!(pair.dropped() > 0, "{cols} {styles} {combined}");
        // Only the first columns are compared in the wider ones.
        if cols >= COLS {
            let what = format!("{cols} columns, {styles} styles, {combined} combined");
            compare(&pair.with, &pair.whole, &what);
        }
    }
}

/// Nothing is put in the middle of the program's own sequences, and it is
/// told of no resize.
#[test]
fn the_program_notices_nothing() {
    let mut vt = started();
    let replies = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let written = replies.clone();
    vt.set_write_handler(move |bytes| written.borrow_mut().extend_from_slice(bytes))
        .unwrap();
    vt.feed(b"\x1b[?2048h");
    replies.borrow_mut().clear();
    let output: String = (0..30_000).map(|n| format!("{n}\r\n")).collect();
    // A title with line ends in it, going on from one feed to the next.
    vt.feed(b"\x1b]0;");
    vt.feed("\n".repeat(13_000).as_bytes());
    vt.feed(b"title\x07");
    vt.feed(output.as_bytes());
    assert!(total(&vt) < FAST_MOST);
    assert!(replies.borrow().is_empty(), "{:?}", replies.borrow());
}

/// Those that start in the rows dropped go; the others stay where they are.
#[test]
fn images_go_with_their_rows() {
    let mut vt = started();
    let image = "\x1b_Ga=T,f=24,s=1,v=1,c=2,r=4,q=2;/wAA\x1b\\\r\n";
    vt.feed(image.as_bytes());
    for n in 0..6_000 {
        vt.feed(format!("{n}\r\n").as_bytes());
    }
    vt.feed(b"before\r\n");
    vt.feed(image.as_bytes());
    for n in 0..7_000 {
        vt.feed(format!("{n}\r\n").as_bytes());
    }
    assert!(total(&vt) < MOST + BEFORE);
    vt.set_blocks(None);
    vt.scroll(-1_000_000);
    assert_eq!(drawn(&mut vt).placements, []);
    let at = (0..total(&vt)).find(|&y| row(&vt, y).contains("before"));
    let at = at.expect("the row before the image") as isize;
    vt.scroll(at);
    let placements = drawn(&mut vt).placements;
    assert_eq!(placements.len(), 1);
    assert!((1..=3).contains(&placements[0].row), "{placements:?}");
}

/// A view scrolled back stays at what it shows, and one at rows that go is at
/// the first left.
#[test]
fn the_view_stays_where_it_is() {
    let mut vt = started();
    for n in 0..11_000 {
        vt.feed(format!("line {n}\r\n").as_bytes());
    }
    // Show Whole Output, so that the view is among its rows.
    drawn(&mut vt);
    vt.toggle_output_height(10);
    for (from_top, stays) in [(5_000, true), (50, false)] {
        vt.scroll_to_bottom();
        let above = drawn(&mut vt).scroll_above as isize;
        vt.scroll(from_top - above);
        let before = lines(&drawn(&mut vt));
        for n in 0..2_500 {
            vt.feed(format!("more {n}\r\n").as_bytes());
        }
        let after = lines(&drawn(&mut vt));
        assert!(total(&vt) < MOST + BEFORE);
        if stays {
            assert_eq!(after, before);
        } else {
            assert!(
                after[0].contains("line") || after[0].contains("dropped"),
                "{after:?}"
            );
        }
    }
}

/// A fold of rows that go goes with them; the output goes on being shown.
#[test]
fn a_fold_of_dropped_rows_goes() {
    let mut vt = started();
    vt.feed("early\r\n".repeat(50).as_bytes());
    vt.fold_last_output();
    assert!(drawn(&mut vt).folded.len() == 1);
    vt.feed("late\r\n".repeat(30_000).as_bytes());
    vt.scroll(-1_000_000);
    let screen = drawn(&mut vt);
    assert!(screen.folded.is_empty());
    assert_eq!(lines(&screen)[4], "$ long");
    assert!(lines(&screen)[5].ends_with("lines dropped"));
}

/// Rows that come fast are dropped in another way, which leaves the same,
/// and moves what is kept by them: the view, and a click before.
#[test]
fn rows_that_come_fast_are_dropped_the_same() {
    let mut pair = Pair::new();
    let line = |n: usize| format!("\x1b[3{}m{n}\x1b[0m\r\n", n % 7);
    let feed = |pair: &mut Pair, rows: std::ops::Range<usize>| {
        let output: String = rows.map(line).collect();
        for chunk in output.as_bytes().chunks(16 * 1024) {
            pair.feed(chunk);
        }
    };
    feed(&mut pair, 0..14_000);
    assert_eq!(pair.dropped(), 0);
    drawn(&mut pair.with);
    let click = PointerPos {
        col: 1,
        row: 12,
        x: 8.0,
        y: 200.0,
    };
    pair.with.select_press(click);
    pair.with.select_release(click);
    pair.with.toggle_output_height(12);
    pair.with.scroll(-2_000);
    let before = lines(&drawn(&mut pair.with));
    for round in 1..8 {
        feed(&mut pair, round * 14_000..round * 14_000 + 3_000);
        if round == 1 {
            assert!(pair.dropped() > 2_000, "{}", pair.dropped());
            assert_eq!(lines(&drawn(&mut pair.with)), before);
        }
        drawn(&mut pair.with);
        compare(&pair.with, &pair.whole, &format!("round {round}"));
    }
    assert!(total(&pair.with) < FAST_MOST);
    // Rows that wrap on the screen as the others go.
    let gone = pair.dropped();
    let wraps = format!("{}\r\n", "wraps to more rows ".repeat(8));
    for _ in 0..8 {
        let output: String = (0..1_400).map(line).collect();
        pair.feed((output + &wraps).as_bytes());
        compare(&pair.with, &pair.whole, "with rows that wrap among them");
    }
    assert!(pair.dropped() > gone);
    let more: String = (0..3_000).map(mixed).collect::<Vec<_>>().join("\r\n");
    pair.feed(more.as_bytes());
    compare(&pair.with, &pair.whole, "with rows that wrap after");
}

fn pos(row: u16, col: u16) -> PointerPos {
    PointerPos {
        col,
        row,
        x: f32::from(col) * 8.0,
        y: f32::from(row) * 16.0 + 8.0,
    }
}

/// `yes`, a screenful or many at a time.
fn fast(vt: &mut Vt, rows: usize) {
    for _ in 0..rows / 1_000 {
        vt.feed("y\r\n".repeat(1_000).as_bytes());
    }
}

/// A button held while a program prints without end does not let its output
/// push out the command it is of.
#[test]
fn output_is_limited_while_the_button_is_held() {
    let mut vt = started();
    fast(&mut vt, 20_000);
    drawn(&mut vt);
    vt.select_press(pos(12, 1));
    fast(&mut vt, 150_000);
    assert!(total(&vt) < FAST_MOST);
    assert!(row(&vt, 1).contains("kept"));
    assert_eq!(drawn(&mut vt).windows.len(), 1);
    vt.select_release(pos(12, 1));
    vt.select_all();
    fast(&mut vt, 150_000);
    assert!(total(&vt) < FAST_MOST);
    assert!(row(&vt, 1).contains("kept"));
}

/// A selection stays on what is selected as rows before it go, and goes with
/// them.
#[test]
fn a_selection_moves_with_its_rows() {
    let mut vt = started();
    let lines: String = (0..14_000).map(|n| format!("{n}\r\n")).collect();
    for lines in lines.as_bytes().chunks(16 * 1024) {
        vt.feed(lines);
    }
    vt.feed(b"chosen\r\nafter\r\n");
    let screen = drawn(&mut vt);
    let at = (0..ROWS).find(|&row| screen.cell(row, 0).unwrap().text == "c");
    let at = at.expect("the line to select");
    vt.select_press(pos(at, 0));
    vt.select_drag(pos(at, 7), 8, f32::from(ROWS) * 16.0);
    vt.select_release(pos(at, 7));
    assert_eq!(vt.selected_text().as_deref(), Some("chosen"));
    let before = total(&vt);
    fast(&mut vt, 5_000);
    assert!(total(&vt) < before + 5_000, "some went");
    assert_eq!(vt.selected_text().as_deref(), Some("chosen"));
    fast(&mut vt, 30_000);
    assert!(!vt.has_selection());
    assert_eq!(vt.selected_text(), None);
}

/// Rows with an image among those to keep cannot be dropped, and push the
/// prompt out: what is left is still shown as an output, some rows of it.
#[test]
fn an_output_whose_prompt_is_gone_is_still_shown_as_one() {
    let mut vt = started();
    drawn(&mut vt);
    let image = "\x1b_Ga=T,f=24,s=1,v=1,c=2,r=1,q=2;/wAA\x1b\\\r\n";
    let link = "\x1b]8;;https://example.com\x1b\\y\x1b]8;;\x1b\\\r\n";
    for _ in 0..160 {
        vt.feed(image.as_bytes());
        vt.feed(link.repeat(1_000).as_bytes());
    }
    assert!(!row(&vt, 1).contains("kept"));
    let screen = drawn(&mut vt);
    assert_eq!((screen.windows.len(), screen.frames.len()), (1, 1));
}

/// Lines of all the kinds there are, with links in most.
fn linked(n: usize) -> String {
    let link =
        |text: &str| format!("\x1b]8;;https://example.com/{n}?a;b\x1b\\{text}\x1b]8;;\x1b\\");
    match n % 11 {
        // Links over the ends of rows, and one going on over others.
        0 => link(&"a link that wraps ".repeat(9)),
        1 => format!("{} and {}", link("one"), link("two")),
        2 => link(&"全角のリンク".repeat(7)),
        // A wide character that does not fit at the end of the row.
        3 => link(&format!("x{}", "全".repeat(40))),
        4 => format!(
            "\x1b[4:3;58;2;9;{};9m{}\x1b[0m\x1b[9;53;5mrest",
            n % 200,
            link("curly")
        ),
        5 => format!("\x1b[1;3;4;7;38;5;{}m{}", n % 256, link("👩‍👩‍👧 e\u{301}")),
        // Colours with no text, to the end of the row and not.
        6 => format!("\x1b[44m\x1b[K\x1b[0m{}", link("over blue")),
        7 => format!(
            "\x1b[5C\x1b[48;2;1;2;3m\x1b[7X\x1b[9C\x1b[0m{}",
            link("after")
        ),
        // As wide as the screen, which does not wrap.
        8 => link(&"=".repeat(usize::from(COLS))),
        9 => format!("\x1b[0m\ttab  {}   ", link("  spaces  ")),
        // Wrapped, and then erased at the end or the start of a row.
        _ => format!("{}\x1b[A\x1b[60G\x1b[X\r\n", "w".repeat(90)),
    }
}

/// Where rows are printed again they are the same, and so is what comes
/// after.
#[test]
fn rows_with_links_are_the_same_once_printed_again() {
    for (what, state) in [
        ("plain", ""),
        ("line drawing", "\x1b(0"),
        ("no wrapping", "\x1b[?7l"),
        ("inserting", "\x1b[4h"),
        ("a link", "\x1b]8;;https://example.com/open\x1b\\"),
        ("a style", "\x1b[1;32;45m"),
    ] {
        let mut pair = Pair::new();
        for n in 0..5_000 {
            pair.feed(format!("{}\r\n", linked(n)).as_bytes());
        }
        assert_eq!(pair.dropped(), 0, "{what}");
        pair.feed(state.as_bytes());
        for _ in 0..12_000 {
            pair.feed(b"\r\n");
            if pair.dropped() > 0 {
                break;
            }
        }
        assert!(pair.dropped() > 4_000, "{what}");
        compare(&pair.with, &pair.whole, what);
        pair.feed("still 全角 going qqq\r\n\x1b[0m\x1b]8;;\x1b\\".as_bytes());
        compare(&pair.with, &pair.whole, &format!("after {what}"));
    }
}

/// Links that begin late, after rows that are kept too, and a pane made another
/// width on the way.
#[test]
fn rows_are_the_same_where_links_begin_late() {
    let mut pair = Pair::new();
    for n in 0..8_000 {
        pair.feed(format!("{}\r\n", mixed(n)).as_bytes());
    }
    for n in 0..3_000 {
        pair.feed(format!("{}\r\n", linked(n)).as_bytes());
        if n == 100 {
            // Nothing can be told of rows dropped at one width at another.
            assert_eq!(pair.dropped(), 0);
            for cols in [COLS + 7, COLS] {
                pair.with.resize(cols, ROWS, 8, 16);
                pair.whole.resize(cols, ROWS, 8, 16).unwrap();
            }
        }
    }
    pair.feed_until_dropped(|n| n.to_string());
    compare(&pair.with, &pair.whole, "links after others");
}

/// On and on: the terminal goes on keeping the commands before.
#[test]
fn an_output_with_links_is_limited_too() {
    let mut pair = Pair::new();
    for n in 0..20_000 {
        pair.feed(format!("{}\r\n", linked(n)).as_bytes());
    }
    assert!(total(&pair.with) < FAST_MOST);
    assert!(pair.dropped() > 2 * 5_000, "{}", pair.dropped());
    compare(&pair.with, &pair.whole, "at the end");
    // Each goes where it did.
    let mut address = [0; 64];
    let addresses: Vec<_> = (BEFORE..BEFORE + 50)
        .map(|y| {
            let y = u32::try_from(y).unwrap();
            let grid = Point::Screen(PointCoordinate { x: 0, y });
            let grid = pair.with.terminal().grid_ref(grid).unwrap();
            let length = grid.hyperlink_uri(&mut address).unwrap();
            String::from_utf8(address[..length].to_vec()).unwrap()
        })
        .filter(|address| !address.is_empty())
        .collect();
    assert!(addresses.len() > 10, "{addresses:?}");
    for address in &addresses {
        assert!(address.starts_with("https://example.com/"), "{address}");
        assert!(address.ends_with("?a;b"), "{address}");
    }
}

/// What is selected stays so as the rows are printed again.
#[test]
fn a_selection_stays_as_rows_are_printed_again() {
    let mut vt = started();
    let link = |n: usize| format!("\x1b]8;;https://example.com/{n}\x1b\\{n}\x1b]8;;\x1b\\\r\n");
    vt.feed((0..14_000).map(link).collect::<String>().as_bytes());
    vt.feed(b"chosen\r\nafter\r\n");
    let screen = drawn(&mut vt);
    let at = (0..ROWS).find(|&row| screen.cell(row, 0).unwrap().text == "c");
    let at = at.expect("the line to select");
    vt.select_press(pos(at, 0));
    vt.select_drag(pos(at, 7), 8, f32::from(ROWS) * 16.0);
    vt.select_release(pos(at, 7));
    let before = total(&vt);
    vt.feed((0..2_000).map(link).collect::<String>().as_bytes());
    assert!(total(&vt) < before, "some went");
    assert_eq!(vt.selected_text().as_deref(), Some("chosen"));
    vt.feed((0..20_000).map(link).collect::<String>().as_bytes());
    assert!(!vt.has_selection());
    assert!(row(&vt, 1).contains("kept"));
}
