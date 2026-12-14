//! The link in a cell, as the emulator holds it: addresses over wrapped
//! rows and beside wide characters, and OSC 8 links.

use termfiles_terminal_core::Vt;
use termfiles_terminal_protocol::{Hyperlink, HyperlinkSpan};

fn vt(cols: u16, rows: u16, text: &str) -> Vt {
    let mut vt = Vt::new(cols, rows).expect("vt");
    vt.feed(text.as_bytes());
    vt
}

fn span(row: u16, start: u16, end: u16) -> HyperlinkSpan {
    HyperlinkSpan { row, start, end }
}

fn address(vt: &Vt, col: u16, row: u16) -> Option<String> {
    vt.hyperlink_at(col, row).map(|link| link.address)
}

#[test]
fn an_address_is_found_anywhere_over_it_and_nowhere_else() {
    let vt = vt(40, 3, "see http://a.org/b, ok");
    assert_eq!(address(&vt, 3, 0), None);
    assert_eq!(
        vt.hyperlink_at(4, 0),
        Some(Hyperlink {
            address: "http://a.org/b".into(),
            spans: vec![span(0, 4, 18)],
            hidden: false,
            opens: true,
        })
    );
    assert_eq!(address(&vt, 17, 0).as_deref(), Some("http://a.org/b"));
    assert_eq!(address(&vt, 18, 0), None, "the comma");
    assert_eq!(address(&vt, 4, 1), None, "a blank row");
    assert_eq!(address(&vt, 99, 99), None, "off the grid");
}

#[test]
fn an_address_goes_on_over_the_rows_it_wraps_to() {
    let vt = vt(10, 5, "ab http://a.org/bcdefghij x");
    let link = vt.hyperlink_at(1, 1).expect("on its second row");
    assert_eq!(link.address, "http://a.org/bcdefghij");
    assert_eq!(link.spans, [span(0, 3, 10), span(1, 0, 10), span(2, 0, 5)]);
    assert_eq!(vt.hyperlink_at(5, 0), Some(link));
}

#[test]
fn a_new_line_ends_an_address() {
    let vt = vt(10, 5, "http://a.b\r\ncdef");
    assert_eq!(address(&vt, 0, 0).as_deref(), Some("http://a.b"));
    assert_eq!(address(&vt, 0, 1), None);
}

/// Scrolled so that only the end of an address is in view, it is still
/// whole, and drawn where it is in view.
#[test]
fn an_address_out_of_view_in_part_is_whole() {
    let mut vt = vt(10, 2, "http://a.org/bcdefghijklmn\r\nend");
    assert_eq!(
        address(&vt, 0, 0).as_deref(),
        Some("http://a.org/bcdefghijklmn")
    );
    assert_eq!(vt.hyperlink_at(0, 0).unwrap().spans, [span(0, 0, 6)]);
    vt.scroll(-1);
    let link = vt.hyperlink_at(0, 0).unwrap();
    assert_eq!(link.spans, [span(0, 0, 10), span(1, 0, 6)]);
    vt.scroll(-1);
    let link = vt.hyperlink_at(0, 0).unwrap();
    assert_eq!(link.address, "http://a.org/bcdefghijklmn");
    assert_eq!(link.spans, [span(0, 0, 10), span(1, 0, 10)]);
}

#[test]
fn wide_characters_beside_an_address_are_not_of_it() {
    let vt = vt(40, 2, "詳細はhttp://a.org/を見る");
    assert_eq!(address(&vt, 5, 0), None, "the second half of は");
    let link = vt.hyperlink_at(6, 0).expect("the h");
    assert_eq!(link.address, "http://a.org/");
    assert_eq!(link.spans, [span(0, 6, 19)]);
    assert_eq!(address(&vt, 19, 0), None, "を");
}

/// A wide character that does not fit at a row's end leaves a blank cell
/// there, which is not a space in the text.
#[test]
fn a_wide_character_pushed_to_the_next_row_still_ends_an_address() {
    let vt = vt(11, 3, "http://a.b日本");
    assert_eq!(vt.hyperlink_at(0, 0).unwrap().spans, [span(0, 0, 10)]);
    assert_eq!(address(&vt, 0, 1), None);
}

#[test]
fn a_marked_link_goes_where_it_says_not_what_it_reads() {
    let vt = vt(
        40,
        2,
        "a \x1b]8;;https://evil.org/\x1b\\http://good.org\x1b]8;;\x1b\\ b",
    );
    assert_eq!(
        vt.hyperlink_at(5, 0),
        Some(Hyperlink {
            address: "https://evil.org/".into(),
            spans: vec![span(0, 2, 17)],
            hidden: true,
            opens: true,
        })
    );
    assert_eq!(vt.hyperlink_at(1, 0), None);
    assert_eq!(vt.hyperlink_at(17, 0), None);
}

#[test]
fn a_marked_link_that_reads_as_its_address_hides_nothing() {
    let vt = vt(40, 2, "\x1b]8;;http://a.org\x07http://a.org\x1b]8;;\x07");
    assert!(!vt.hyperlink_at(0, 0).unwrap().hidden);
}

#[test]
fn marked_links_are_told_apart_and_go_over_rows_and_wide_characters() {
    let vt = vt(
        6,
        3,
        "\x1b]8;;http://a\x07日本語です\x1b]8;;http://b\x07xy\x1b]8;;\x07",
    );
    for col in [0, 1, 5] {
        let link = vt.hyperlink_at(col, 0).expect("the first link");
        assert_eq!(link.address, "http://a");
        assert_eq!(link.spans, [span(0, 0, 6), span(1, 0, 4)]);
    }
    let link = vt.hyperlink_at(4, 1).expect("the second");
    assert_eq!(link.address, "http://b");
    assert_eq!(link.spans, [span(1, 4, 6)]);
}

#[test]
fn a_marked_link_of_another_kind_does_not_open() {
    let vt = vt(
        40,
        2,
        "\x1b]8;;javascript:alert(1)\x07http://a.org\x1b]8;;\x07",
    );
    let link = vt.hyperlink_at(0, 0).expect("a link");
    assert_eq!(link.address, "javascript:alert(1)");
    assert!(link.hidden && !link.opens);
}

#[test]
fn a_marked_link_longer_than_the_first_guess_is_whole() {
    let long = format!("https://a.org/{}", "x".repeat(1500));
    let vt = vt(40, 2, &format!("\x1b]8;;{long}\x07text\x1b]8;;\x07"));
    assert_eq!(address(&vt, 0, 0), Some(long));
}
