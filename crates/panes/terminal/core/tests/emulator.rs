//! The PTY → emulator → screen path, without GPUI.
//!
//! These run a real child process, so they are the cheapest place to catch a
//! wiring mistake that would otherwise only show up as a blank pane.

mod programs;

use std::time::{Duration, Instant};

use termfiles_terminal_core::Terminal;
use termfiles_terminal_protocol::Size;

/// Wait until `pump` yields a screen whose text contains `needle`, or give up.
fn wait_for(pane: &mut Terminal, needle: &str, timeout: Duration) -> Result<String, String> {
    let deadline = Instant::now() + timeout;
    loop {
        pane.pump();
        let text = screen_text(pane);
        if text.contains(needle) {
            return Ok(text);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "timed out waiting for {needle:?}; screen was:\n{text}"
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn screen_text(pane: &Terminal) -> String {
    let screen = pane.screen();
    let screen = screen.lock().expect("screen lock");
    let mut out = String::new();
    for row in 0..screen.rows {
        for cell in screen.row(row) {
            out.push_str(cell.text_or_space());
        }
        out.push('\n');
    }
    out
}

#[test]
fn child_output_reaches_the_screen() {
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let mut pane = Terminal::new(
        programs::SH,
        &["-c".into(), "printf hello-termfiles".into()],
        None,
        size,
    )
    .expect("spawn shell");

    let text = wait_for(&mut pane, "hello-termfiles", Duration::from_secs(10)).expect("output");
    assert!(text.contains("hello-termfiles"), "screen:\n{text}");
}

#[test]
fn terminal_replies_reach_the_child() {
    // A program that asks the terminal where the cursor is will deadlock unless
    // the device status report is written back to the PTY.
    //
    // Reading the reply takes two things worth spelling out. It arrives without
    // a trailing newline, so the tty's default canonical mode would hold it back
    // forever and `stty -icanon min 6` is required. And its bytes are `ESC [ 1 ;
    // 1 R`, so printing them verbatim would move the cursor instead of leaving
    // evidence; `od` turns them into hex the screen can be searched for.
    let size = Size {
        cols: 40,
        rows: 10,
        cell_width: 8,
        cell_height: 16,
    };
    let script = r#"printf '\033[6n'
stty -icanon min 6 -echo
reply=$(head -c 6)
printf 'GOT:%s' "$(printf %s "$reply" | od -An -tx1 | tr -d ' \n')""#;
    let mut pane = Terminal::new(programs::SH, &["-c".into(), script.into()], None, size)
        .expect("spawn shell");

    // `1b` `5b` `31` `3b` `31` `52` is `ESC [ 1 ; 1 R`, a cursor position report
    // for row 1, column 1 — which is where the cursor is.
    let text = wait_for(&mut pane, "GOT:1b5b313b3152", Duration::from_secs(10))
        .expect("terminal reply should unblock the child");
    assert!(text.contains("GOT:1b5b313b3152"), "screen:\n{text}");
}

#[test]
fn resizing_the_pane_reflects_in_the_screen() {
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let mut pane = Terminal::new(programs::SH, &["-c".into(), "sleep 5".into()], None, size)
        .expect("spawn shell");

    pane.resize(Size {
        cols: 100,
        rows: 30,
        ..size
    });
    pane.pump();

    let screen = pane.screen();
    let screen = screen.lock().expect("screen lock");
    assert_eq!((screen.cols, screen.rows), (100, 30));
}

#[test]
fn child_exit_is_reported() {
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let mut pane = Terminal::new(programs::SH, &["-c".into(), "exit 0".into()], None, size)
        .expect("spawn shell");

    let deadline = Instant::now() + Duration::from_secs(10);
    while pane.pump() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!pane.is_running(), "child exit should be observed");
}

/// The default colors can be replaced after the terminal is made, and the
/// screen picks them up without the program writing anything.
#[test]
fn the_default_colors_can_be_set() {
    use termfiles_terminal_core::Vt;
    use termfiles_terminal_protocol::{Rgb8, Screen};

    let mut vt = Vt::new(10, 2).expect("vt");
    let mut screen = Screen::new(10, 2);
    vt.update_screen(&mut screen);

    let (fg, bg, cursor) = (
        Rgb8::new(0x11, 0x22, 0x33),
        Rgb8::new(0x44, 0x55, 0x66),
        Rgb8::new(0x77, 0x88, 0x99),
    );
    vt.set_default_colors(fg, bg, cursor);
    vt.update_screen(&mut screen);
    assert_eq!(
        (screen.foreground, screen.background, screen.cursor_color),
        (fg, bg, cursor)
    );
}

/// The emulator is built optimized even in a debug build.
///
/// libghostty-vt-sys picks Zig's optimize mode from cargo's `DEBUG`, not from
/// `opt-level`, and a `Debug` build parses output some 700 times slower:
/// enough that a screenful of `ls -l` takes most of a second. The workspace
/// `Cargo.toml` turns debug info off for that crate so it builds
/// `ReleaseFast`; this fails if that setting is ever lost.
#[test]
fn the_emulator_is_built_optimized() {
    use libghostty_vt::build_info::{OptimizeMode, optimize_mode};

    assert_ne!(
        optimize_mode().expect("libghostty reports its build mode"),
        OptimizeMode::Debug,
        "libghostty-vt was built in Zig's Debug mode; see [profile.dev.package.libghostty-vt-sys]"
    );
}

/// The pane reads its shell's directory from the kernel, so it follows a
/// `cd` the shell never reported.
#[cfg(target_os = "linux")]
#[test]
fn the_cwd_follows_the_shell() {
    let start = std::env::temp_dir().canonicalize().unwrap();
    let mut pane = Terminal::new(
        programs::SH,
        &["-c".into(), "cd / && echo moved && sleep 5".into()],
        Some(&start),
        Size::default(),
    )
    .expect("spawn shell");
    wait_for(&mut pane, "moved", Duration::from_secs(10)).expect("output");
    assert_eq!(pane.cwd(), Some(std::path::PathBuf::from("/")));
}

/// An interactive shell has the terminal at its prompt, and hands it to a
/// command it runs: `at_prompt` tells the two apart.
#[cfg(target_os = "linux")]
#[test]
fn at_prompt_is_false_while_a_command_runs() {
    let mut pane =
        Terminal::new(programs::SH, &["-i".into()], None, Size::default()).expect("spawn shell");
    pane.type_text("PS1='READY> '\r");
    wait_for(&mut pane, "READY> ", Duration::from_secs(10)).expect("a prompt");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !pane.at_prompt() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(pane.at_prompt(), "idle at its prompt");

    pane.type_text("echo running; sleep 5\r");
    wait_for(&mut pane, "running", Duration::from_secs(10)).expect("the command started");
    let deadline = Instant::now() + Duration::from_secs(5);
    while pane.at_prompt() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!pane.at_prompt(), "the command has the terminal");
}
