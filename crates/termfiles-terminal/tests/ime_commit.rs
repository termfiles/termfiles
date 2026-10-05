//! What an IME commit puts on the wire.
//!
//! The IME arrives by a road the key path never touches: gpui sends a commit
//! through the window's *input handler*, not as a key event. The Wayland
//! backend is even more specific — it turns a one-character commit into a key
//! event but sends anything longer through the handler, so text with no ASCII
//! form (every Japanese character) only ever takes that second road. That is why
//! the terminal could type `a` but not `あ`: nothing registered an input
//! handler, and an unregistered handler drops the text silently.
//!
//! This drives the pane through the same `EntityInputHandler` method gpui calls,
//! so it covers the handoff to the child rather than the platform binding.

use std::time::{Duration, Instant};

use gpui::{AppContext, EntityInputHandler, TestAppContext};
use termfiles_terminal::{Size, TerminalPane};

fn size() -> Size {
    Size {
        rows: 24,
        cols: 80,
        cell_width: 8,
        cell_height: 16,
    }
}

fn screen_text(pane: &TerminalPane) -> String {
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

/// The screen with wide-glyph spacer columns removed.
///
/// A double-width character occupies two cells, and the second one carries no
/// text — the painter is what turns it into blank space. Searching the raw grid
/// for a run of wide characters therefore fails even when they are all there.
fn screen_chars(pane: &TerminalPane) -> String {
    screen_text(pane).chars().filter(|ch| !ch.is_whitespace()).collect()
}

/// A commit reaches the child as its UTF-8 bytes.
#[gpui::test]
fn an_ime_commit_reaches_the_child(cx: &mut TestAppContext) {
    let pane = cx.new(|_| {
        TerminalPane::new("/bin/sh", &["-c".into(), "cat".into()], None, size())
            .expect("spawn cat")
    });

    // A commit is `replace_text_in_range(None, text)` — no range, because the
    // terminal reports no document. It needs a window to be called at all, which
    // is also why this is the layer the window drives.
    let window = cx.add_empty_window();
    window.update(|window, cx| {
        pane.update(cx, |pane, cx| {
            pane.replace_text_in_range(None, "日本語", window, cx);
            // The child echoes in canonical mode, so close the line to get it out.
            pane.paste("\n");
        });
    });

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let alive = pane.update(cx, |pane, _| pane.pump());
        let text = pane.read_with(cx, |pane, _| screen_chars(pane));
        if text.contains("日本語") {
            return;
        }
        assert!(alive, "the child died; screen was:\n{text}");
        assert!(Instant::now() < deadline, "timed out; screen was:\n{text}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
