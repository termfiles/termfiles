//! Writing rows of the screen out as the sequences that print them again.
//!
//! [`crate::trim`] prints rows again where moving them would lose some: as
//! they are printed, libghostty finds room for any number of links, styles and
//! combined characters. Its own formatter leaves the links out.
//!
//! A few things that are not seen are not kept: the `id` a program gave a
//! link, which libghostty does not tell, and that a character is protected
//! from being erased (`DECSCA`).

use std::fmt::Write as _;

use libghostty_vt::Terminal;
use libghostty_vt::error::{Error, Result as VtResult};
use libghostty_vt::screen::{CellContentTag, CellWide, GridRef};
use libghostty_vt::style::{Style, StyleColor, Underline};
use libghostty_vt::terminal::{Point, PointCoordinate};

/// What prints a row again, on an empty one with nothing else set.
#[derive(Debug, Default)]
pub struct Printed {
    out: Vec<u8>,
    /// Whether the row wraps, with something printed at its end to do so.
    wraps: bool,
    /// Whether something is printed at its start.
    starts: bool,
}

/// What prints `rows` one after another, with the cursor at the start of an
/// empty row and nothing below it. The cursor is left on the last of them.
///
/// Rows that wrap are printed on into the next, so the terminal has to wrap
/// lines, at the width the rows were read at.
pub fn sequences<'a>(rows: impl Iterator<Item = &'a Printed>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut wraps = None;
    for row in rows {
        // A row does not wrap by printing on if what was at either end of the
        // wrap has been erased.
        if wraps.is_some_and(|wraps| !(wraps && row.starts)) {
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(&row.out);
        wraps = Some(row.wraps);
    }
    out
}

fn grid<'t>(terminal: &'t Terminal<'_, '_>, x: u16, y: usize) -> VtResult<GridRef<'t>> {
    let y = u32::try_from(y).map_err(|_| Error::InvalidValue)?;
    terminal.grid_ref(Point::Screen(PointCoordinate { x, y }))
}

impl Printed {
    /// Read row `y`, counted from the top of the scrollback, of `cols` columns.
    pub fn read(terminal: &Terminal<'_, '_>, y: usize, cols: u16) -> VtResult<Self> {
        let mut out = Vec::new();
        let (mut starts, mut is_full) = (false, false);
        let row = grid(terminal, 0, y)?.row()?;
        // Each is asked of the cells only where the row has any.
        let (is_styled, is_linked) = (row.is_styled()?, row.has_hyperlink()?);
        // Styles are told apart by their ids, which are the page's own.
        let mut style = None;
        let mut linked: Vec<u8> = Vec::new();
        // Where a cell's address and characters are read to.
        let (mut address, mut chars) = (Vec::new(), Vec::new());
        let mut blank = 0;
        for x in 0..cols {
            let grid = grid(terminal, x, y)?;
            let cell = grid.cell()?;
            let tag = cell.content_tag()?;
            let color = match tag {
                CellContentTag::Codepoint | CellContentTag::CodepointGrapheme => None,
                CellContentTag::BgColorPalette => {
                    Some(StyleColor::Palette(cell.bg_color_palette()?))
                }
                CellContentTag::BgColorRgb => Some(StyleColor::Rgb(cell.bg_color_rgb()?)),
            };
            if let Some(bg_color) = color {
                skip(&mut out, &mut blank);
                out.extend_from_slice(
                    sgr(&Style {
                        bg_color,
                        ..Style::default()
                    })
                    .as_bytes(),
                );
                out.extend_from_slice(b"\x1b[X\x1b[0m");
                style = None;
                blank = 1;
                is_full = false;
                continue;
            }
            let char = cell.codepoint()?;
            if char == 0 {
                // The other half of a wide character is printed with it.
                is_full = cell.wide()? != CellWide::Narrow;
                blank += usize::from(!is_full);
                continue;
            }
            skip(&mut out, &mut blank);
            is_full = true;
            starts |= x == 0;
            if is_styled {
                let id = cell.has_styling()?.then(|| cell.style_id()).transpose()?;
                if id != style {
                    let sequence = id.map(|_| grid.style()).transpose()?;
                    let sequence = sequence.map_or("\x1b[0m".into(), |style| sgr(&style));
                    out.extend_from_slice(sequence.as_bytes());
                    style = id;
                }
            }
            if is_linked {
                let address = if cell.has_hyperlink()? {
                    read(&mut address, |buf| grid.hyperlink_uri(buf))?
                } else {
                    &[]
                };
                if address != linked {
                    link(&mut out, address);
                    linked.clear();
                    linked.extend_from_slice(address);
                }
            }
            if tag == CellContentTag::CodepointGrapheme {
                for &char in read(&mut chars, |buf| grid.graphemes(buf))? {
                    push(&mut out, char);
                }
            } else {
                push(&mut out, char::from_u32(char).unwrap_or(' '));
            }
        }
        if style.is_some() {
            out.extend_from_slice(b"\x1b[0m");
        }
        if !linked.is_empty() {
            link(&mut out, &[]);
        }
        Ok(Self {
            out,
            wraps: is_full && row.is_wrapped()?,
            starts,
        })
    }
}

fn push(out: &mut Vec<u8>, char: char) {
    match u8::try_from(char) {
        Ok(byte) if byte.is_ascii() => out.push(byte),
        _ => out.extend_from_slice(char.encode_utf8(&mut [0; 4]).as_bytes()),
    }
}

/// Go over as many cells with nothing printed in them.
fn skip(out: &mut Vec<u8>, blank: &mut usize) {
    if *blank > 0 {
        out.extend_from_slice(format!("\x1b[{blank}C").as_bytes());
        *blank = 0;
    }
}

/// Have what comes next be a link to `address`, or none if that is empty.
fn link(out: &mut Vec<u8>, address: &[u8]) {
    out.extend_from_slice(b"\x1b]8;;");
    out.extend_from_slice(address);
    out.extend_from_slice(b"\x1b\\");
}

/// What `from` writes into `space`. It says how much that is, or how much
/// there would have to be room for.
fn read<T: Copy + Default>(
    space: &mut Vec<T>,
    from: impl Fn(&mut [T]) -> VtResult<usize>,
) -> VtResult<&[T]> {
    let mut length = from(space);
    if let Err(Error::OutOfSpace { required }) = length {
        space.resize(required, T::default());
        length = from(space);
    }
    Ok(&space[..length?])
}

/// The sequence that has what comes after it printed in `style`.
fn sgr(style: &Style) -> String {
    let mut codes = String::from("\x1b[0");
    for (is_on, code) in [
        (style.bold, 1),
        (style.faint, 2),
        (style.italic, 3),
        (style.blink, 5),
        (style.inverse, 7),
        (style.invisible, 8),
        (style.strikethrough, 9),
        (style.overline, 53),
    ] {
        if is_on {
            _ = write!(codes, ";{code}");
        }
    }
    let underline = match style.underline {
        Underline::None => "",
        Underline::Double => ";4:2",
        Underline::Curly => ";4:3",
        Underline::Dotted => ";4:4",
        Underline::Dashed => ";4:5",
        // A single one, or a kind there is not yet.
        _ => ";4",
    };
    codes.push_str(underline);
    for (color, code) in [
        (style.fg_color, 38),
        (style.bg_color, 48),
        (style.underline_color, 58),
    ] {
        _ = match color {
            StyleColor::None => Ok(()),
            StyleColor::Palette(index) => write!(codes, ";{code};5;{}", index.0),
            StyleColor::Rgb(rgb) => write!(codes, ";{code};2;{};{};{}", rgb.r, rgb.g, rgb.b),
        };
    }
    codes.push('m');
    codes
}
