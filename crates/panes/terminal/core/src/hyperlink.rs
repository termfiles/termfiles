//! Finding the link in a cell: one the child marked with OSC 8, or an
//! address written out in the text.
//!
//! Only the cell asked about is looked at, with the line it is in, when it
//! is asked about: nothing here runs as output is taken in.
//!
//! What the child prints is not to be trusted. An address comes out as
//! printable ASCII with no space in it, the rest percent-encoded, so it
//! holds no control character and nothing that turns the text shown around;
//! and only the schemes of [`HYPERLINK_SCHEMES`] are marked to be opened.

use std::ops::Range;

use libghostty_vt::Terminal;
use libghostty_vt::error::Error;
use libghostty_vt::screen::{CellWide, GridRef};
use libghostty_vt::terminal::{Point, PointCoordinate};
use termfiles_terminal_protocol::{HYPERLINK_SCHEMES, Hyperlink, HyperlinkSpan};

/// How many cells of a wrapped line are read on either side of the row
/// asked about, so that a line without end costs no more than this.
const REACH: u32 = 4096;

/// The longest address taken for one.
const LONGEST: usize = 8192;

/// The longest host, with any user name before it, of an address that is
/// opened. A host is 253 characters at most; a user name that pushed it
/// past what is shown of the address could pass for the host.
const LONGEST_AUTHORITY: usize = 256;

/// Stands in the text for what no address goes on over: a cell of several
/// characters, or one in an OSC 8 link of its own.
const BREAK: char = '\u{FFFD}';

/// A cell of the line read: where it is, in the screen with its
/// scrollback, and how many columns it takes.
#[derive(Clone, Copy)]
struct Place {
    col: u16,
    row: u32,
    width: u16,
}

/// The link in this cell of the view, if there is one. `view` is the row
/// of the screen, with its scrollback, that each row of the view shows,
/// or `None` for one that shows none as it is (a folded line).
pub(crate) fn at(
    terminal: &Terminal<'_, '_>,
    view: &[Option<u32>],
    col: u16,
    row: u16,
) -> Option<Hyperlink> {
    let cols = terminal.cols().ok()?;
    let rows = u16::try_from(view.len()).ok()?;
    if col >= cols || row >= rows {
        return None;
    }
    if let Some(address) = marked(&view_cell(terminal, view, col, row)?) {
        return Some(marked_link(terminal, view, &address, cols, (col, row)));
    }
    written_link(terminal, view, cols, (col, row))
}

fn view_cell<'t>(
    terminal: &'t Terminal<'_, '_>,
    view: &[Option<u32>],
    col: u16,
    row: u16,
) -> Option<GridRef<'t>> {
    let y = (*view.get(usize::from(row))?)?;
    terminal
        .grid_ref(Point::Screen(PointCoordinate { x: col, y }))
        .ok()
}

/// Where OSC 8 says this cell goes, as the child sent it.
fn marked(cell: &GridRef<'_>) -> Option<Vec<u8>> {
    if !cell.cell().ok()?.has_hyperlink().unwrap_or(false) {
        return None;
    }
    let mut buf = vec![0; 256];
    let len = match cell.hyperlink_uri(&mut buf) {
        Err(Error::OutOfSpace { required }) if required <= LONGEST => {
            buf.resize(required, 0);
            cell.hyperlink_uri(&mut buf).ok()?
        }
        len => len.ok()?,
    };
    buf.truncate(len);
    (len > 0).then_some(buf)
}

/// The link going to `address` around this cell: the cells before and after
/// it that go there too, on over the end of a row to the next.
fn marked_link(
    terminal: &Terminal<'_, '_>,
    view: &[Option<u32>],
    address: &[u8],
    cols: u16,
    (col, row): (u16, u16),
) -> Hyperlink {
    let index = |col: u16, row: u16| usize::from(row) * usize::from(cols) + usize::from(col);
    let place = |index: usize| {
        let cols = usize::from(cols);
        ((index % cols) as u16, (index / cols) as u16)
    };
    let goes_there = |index: &usize| {
        let (col, row) = place(*index);
        view_cell(terminal, view, col, row)
            .and_then(|cell| marked(&cell))
            .is_some_and(|other| other == address)
    };
    let here = index(col, row);
    let start = (0..here).rev().take_while(goes_there).last();
    let end = (here + 1..view.len() * usize::from(cols))
        .take_while(goes_there)
        .last();
    let (start, end) = (start.unwrap_or(here), end.unwrap_or(here));

    let mut text = String::new();
    let mut spans = Vec::new();
    for index in start..=end {
        let (col, row) = place(index);
        extend(&mut spans, row, col, col + 1);
        if let Some(cell) = view_cell(terminal, view, col, row)
            && let Some(char) = char_of(&cell)
        {
            text.push(char);
        }
    }
    let address = printable(address);
    Hyperlink {
        hidden: text.trim() != address,
        opens: opens(&address),
        address,
        spans,
    }
}

/// The address written out in the text over this cell.
fn written_link(
    terminal: &Terminal<'_, '_>,
    view: &[Option<u32>],
    cols: u16,
    (col, row): (u16, u16),
) -> Option<Hyperlink> {
    let here = (*view.get(usize::from(row))?)?;
    let (text, places) = line_around(terminal, cols, here);
    let at = places.iter().position(|place| {
        place.row == here && (place.col..place.col + place.width).contains(&col)
    })?;
    let found = address_at(&text, at)?;

    let mut spans = Vec::new();
    for place in &places[found.clone()] {
        // A line can go on past the top and the bottom of the view.
        if let Some(row) = view.iter().position(|shown| *shown == Some(place.row)) {
            extend(&mut spans, row as u16, place.col, place.col + place.width);
        }
    }
    let address: String = text[found].iter().collect();
    Some(Hyperlink {
        hidden: false,
        opens: opens(&address),
        address,
        spans,
    })
}

/// The line that this row of the screen is in, with the rows it wraps over:
/// a character a cell, and where each is.
fn line_around(terminal: &Terminal<'_, '_>, cols: u16, row: u32) -> (Vec<char>, Vec<Place>) {
    let cell = |col: u16, row: u32| {
        let at = PointCoordinate { x: col, y: row };
        terminal.grid_ref(Point::Screen(at)).ok()
    };
    let reach = REACH / u32::from(cols.max(1));
    let wraps = |row: u32| {
        cell(0, row)
            .and_then(|cell| cell.row().ok())
            .is_some_and(|row| row.is_wrapped().unwrap_or(false))
    };
    let mut first = row;
    while first > 0 && row - first < reach && wraps(first - 1) {
        first -= 1;
    }
    let mut last = row;
    while last - row < reach && wraps(last) {
        last += 1;
    }

    let mut text = Vec::new();
    let mut places = Vec::new();
    for row in first..=last {
        for col in 0..cols {
            let Some(cell) = cell(col, row) else { continue };
            let Some(char) = char_of(&cell) else { continue };
            let raw = cell.cell();
            let linked = raw.is_ok_and(|raw| raw.has_hyperlink().unwrap_or(false));
            text.push(if linked { BREAK } else { char });
            places.push(Place {
                col,
                row,
                width: match raw.and_then(|raw| raw.wide()) {
                    Ok(CellWide::Wide) => 2,
                    _ => 1,
                },
            });
        }
    }
    (text, places)
}

/// The character in a cell; `None` for what only stands beside a wide one.
pub(crate) fn char_of(cell: &GridRef<'_>) -> Option<char> {
    if let Ok(CellWide::SpacerTail | CellWide::SpacerHead) = cell.cell().and_then(|c| c.wide()) {
        return None;
    }
    let mut chars = [BREAK; 1];
    Some(match cell.graphemes(&mut chars) {
        Ok(0) => ' ',
        Ok(_) => chars[0],
        Err(_) => BREAK,
    })
}

/// Add these columns of a row to `spans`, which are in reading order.
fn extend(spans: &mut Vec<HyperlinkSpan>, row: u16, start: u16, end: u16) {
    match spans.last_mut() {
        Some(last) if last.row == row && last.end == start => last.end = end,
        _ => spans.push(HyperlinkSpan { row, start, end }),
    }
}

/// `address` as printable ASCII without spaces: anything else in it, and
/// what no address may hold, percent-encoded.
fn printable(address: &[u8]) -> String {
    let mut out = String::with_capacity(address.len());
    for &byte in address {
        if in_address(char::from(byte)) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Whether `address` is of a kind that is opened.
fn opens(address: &str) -> bool {
    let Some((scheme, rest)) = address.split_once(':') else {
        return false;
    };
    let scheme = scheme.to_ascii_lowercase();
    if scheme == "mailto" {
        return true;
    }
    let authority = rest
        .strip_prefix("//")
        .and_then(|rest| rest.split(['/', '?', '#']).next());
    HYPERLINK_SCHEMES.contains(&scheme.as_str())
        && authority.is_some_and(|authority| authority.len() <= LONGEST_AUTHORITY)
}

/// Whether an address can hold this character (RFC 3986). ASCII alone: text
/// in Japanese and the like runs up against an address with no space
/// between.
fn in_address(char: char) -> bool {
    char.is_ascii_graphic() && !matches!(char, '"' | '<' | '>' | '\\' | '^' | '`' | '{' | '|' | '}')
}

/// The address that the character at `at` is part of.
fn address_at(text: &[char], at: usize) -> Option<Range<usize>> {
    let mut start = 0;
    while start <= at {
        match address_from(text, start) {
            Some(end) if end > at => return Some(start..end),
            Some(end) => start = end,
            None => start += 1,
        }
    }
    None
}

/// Where the address starting at `start` ends, if one starts there.
fn address_from(text: &[char], start: usize) -> Option<usize> {
    let before = start.checked_sub(1).map(|before| text[before]);
    // Part of a longer word: `xhttp://`.
    if before.is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.' | '_')) {
        return None;
    }
    let after = |prefix: &str| {
        let mut rest = text[start..].iter();
        prefix
            .chars()
            .all(|char| rest.next().is_some_and(|c| c.eq_ignore_ascii_case(&char)))
            .then(|| start + prefix.len())
    };
    let (scheme, body) = HYPERLINK_SCHEMES.into_iter().find_map(|scheme| {
        let colon = after(scheme).filter(|&at| text.get(at) == Some(&':'))?;
        if scheme == "mailto" {
            return Some((scheme, colon + 1));
        }
        (text.get(colon + 1..colon + 3)? == ['/', '/']).then_some((scheme, colon + 3))
    })?;

    // A bracket closing one opened before the address ends it, as in
    // `(see https://example.com)`; one the address opened is its own.
    let (mut round, mut square) = (0, 0);
    let mut end = body;
    for &char in &text[body..] {
        match char {
            '(' => round += 1,
            '[' => square += 1,
            ')' if round == 0 => break,
            ']' if square == 0 => break,
            ')' => round -= 1,
            ']' => square -= 1,
            '\'' if before == Some('\'') => break,
            _ if !in_address(char) => break,
            _ => {}
        }
        end += 1;
    }
    // What is more likely the sentence's than the address's.
    while end > body
        && matches!(
            text[end - 1],
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '(' | '['
        )
    {
        end -= 1;
    }

    let rest = &text[body..end];
    let whole = match scheme {
        "mailto" => {
            let at = rest.iter().position(|&char| char == '@');
            at.is_some_and(|at| at > 0 && at + 1 < rest.len())
        }
        "file" => rest.contains(&'/'),
        _ => rest
            .first()
            .is_some_and(|&char| char.is_ascii_alphanumeric() || char == '['),
    };
    (whole && end - start <= LONGEST).then_some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every address in `text`.
    fn addresses(text: &str) -> Vec<String> {
        let text: Vec<char> = text.chars().collect();
        let mut found: Vec<Range<usize>> = (0..text.len())
            .filter_map(|at| address_at(&text, at))
            .collect();
        found.dedup();
        found
            .into_iter()
            .map(|range| text[range].iter().collect())
            .collect()
    }

    #[test]
    fn addresses_are_found_in_text() {
        for (text, expected) in [
            (
                "see https://example.com/a?b=c&d=%20#e now",
                "https://example.com/a?b=c&d=%20#e",
            ),
            ("HTTP://EXAMPLE.COM", "HTTP://EXAMPLE.COM"),
            ("http://localhost:3000/", "http://localhost:3000/"),
            ("http://[::1]:8080/x", "http://[::1]:8080/x"),
            ("file:///etc/hosts", "file:///etc/hosts"),
            ("write to mailto:a@example.com.", "mailto:a@example.com"),
            // The sentence's own punctuation.
            ("Is it https://example.com/a?", "https://example.com/a"),
            ("https://example.com/a...", "https://example.com/a"),
            ("**https://example.com/a**", "https://example.com/a"),
            // Brackets and quotes around it, and brackets of its own.
            ("(https://example.com/a).", "https://example.com/a"),
            ("(https://example.com/a_(b))", "https://example.com/a_(b)"),
            ("https://example.com/a_(b)", "https://example.com/a_(b)"),
            ("[text](https://example.com/a)more", "https://example.com/a"),
            ("<https://example.com/a>", "https://example.com/a"),
            ("\"https://example.com/a\"", "https://example.com/a"),
            ("'https://example.com/a','b'", "https://example.com/a"),
            // Japanese right beside it.
            ("詳細はhttps://example.com/aを見て", "https://example.com/a"),
            ("「https://example.com/a」。", "https://example.com/a"),
            ("https://example.com/a、", "https://example.com/a"),
            // One within another is part of it.
            (
                "https://a.org/web/https://b.org/",
                "https://a.org/web/https://b.org/",
            ),
        ] {
            assert_eq!(addresses(text), [expected], "in {text:?}");
        }
        assert_eq!(
            addresses("http://a.org http://b.org"),
            ["http://a.org", "http://b.org"]
        );
    }

    #[test]
    fn what_is_no_address_is_not_taken_for_one() {
        for text in [
            "https://",
            "https://.",
            "http:/example.com",
            "xhttps://example.com",
            "javascript:alert(1)",
            "ssh://example.com",
            "mailto:",
            "mailto:nobody",
            "file://",
            "example.com",
            "",
        ] {
            assert_eq!(addresses(text), Vec::<String>::new(), "in {text:?}");
        }
    }

    #[test]
    fn an_address_comes_out_printable() {
        assert_eq!(printable(b"https://a/b%20c"), "https://a/b%20c");
        assert_eq!(
            printable("https://a/\u{202e} \"日`\n".as_bytes()),
            "https://a/%E2%80%AE%20%22%E6%97%A5%60%0A"
        );
    }

    #[test]
    fn only_some_kinds_of_address_open() {
        for address in [
            "https://a",
            "HTTP://a/b",
            "file:///a",
            "mailto:a@b",
            "ftp://a",
        ] {
            assert!(opens(address), "{address}");
        }
        for address in [
            "javascript:alert(1)",
            "data:text/html,x",
            "ssh://-oProxyCommand=x",
            "https:a",
            "--help",
            "/bin/sh",
            "",
        ] {
            assert!(!opens(address), "{address}");
        }
        let long = format!("https://example.com{}@evil.org/", "a".repeat(300));
        assert!(!opens(&long), "its host would be out of sight");
    }
}
