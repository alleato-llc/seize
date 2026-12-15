//! How bytes are shown: as rows of hex and characters, each byte in a class
//! (zero, printable, whitespace, other control, high) that a view colours
//! it by, so structure stands out before anything is read.

use crate::buffer::Buffer;

/// What a byte is, for colouring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Zero,
    /// Printable ASCII, other than space.
    Printable,
    /// Space, tab, newline, carriage return.
    Whitespace,
    /// Other ASCII control characters and DEL.
    Control,
    /// 0x80 and up.
    High,
}

impl Class {
    pub fn of(byte: u8) -> Class {
        match byte {
            0 => Class::Zero,
            b' ' | b'\t' | b'\n' | b'\r' => Class::Whitespace,
            0x21..=0x7e => Class::Printable,
            0x80..=0xff => Class::High,
            _ => Class::Control,
        }
    }
}

/// The character a byte shows as in the text column: itself if printable
/// ASCII or space, else a dot.
pub fn glyph(byte: u8) -> char {
    match byte {
        0x20..=0x7e => byte as char,
        _ => '.',
    }
}

/// How many hex digits the offsets of a buffer `len` long need: at least
/// eight, more for a file past 4 GiB.
pub fn offset_digits(len: u64) -> usize {
    let digits = (64 - len.saturating_sub(1).leading_zeros() as usize).div_ceil(4);
    digits.max(8)
}

/// How many rows of `width` bytes a buffer `len` long fills. There is
/// always a row, and one more when the last is full, for the place past the
/// end where typing appends.
pub fn rows(len: u64, width: usize) -> u64 {
    len / width as u64 + 1
}

/// One row as text, as the CLI prints it: offset, hex in groups of eight,
/// then the characters between bars.
pub fn line(offset: u64, bytes: &[u8], width: usize, digits: usize) -> String {
    let mut out = format!("{offset:0digits$x}  ");
    for i in 0..width {
        if i > 0 && i % 8 == 0 {
            out.push(' ');
        }
        match bytes.get(i) {
            Some(b) => out.push_str(&format!("{b:02x} ")),
            None => out.push_str("   "),
        }
    }
    out.push_str(" |");
    out.extend(bytes.iter().map(|&b| glyph(b)));
    out.push('|');
    out
}

/// Every row of `buffer` in `range`, as [`line`]s, starting at `range`'s
/// start.
pub fn lines(buffer: &Buffer, range: std::ops::Range<u64>, width: usize) -> Vec<String> {
    let digits = offset_digits(buffer.len());
    let end = range.end.min(buffer.len());
    let mut out = Vec::new();
    let mut at = range.start;
    while at < end {
        let next = (at + width as u64).min(end);
        out.push(line(at, &buffer.slice(at..next), width, digits));
        at = next;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_and_glyphs() {
        assert_eq!(Class::of(0), Class::Zero);
        assert_eq!(Class::of(b'A'), Class::Printable);
        assert_eq!(Class::of(b'\n'), Class::Whitespace);
        assert_eq!(Class::of(0x7f), Class::Control);
        assert_eq!(Class::of(0xff), Class::High);
        assert_eq!(glyph(b' '), ' ');
        assert_eq!(glyph(0), '.');
    }

    #[test]
    fn offsets_widen_past_four_gib() {
        assert_eq!(offset_digits(0), 8);
        assert_eq!(offset_digits(1 << 32), 8);
        assert_eq!(offset_digits((1 << 32) + 1), 9);
    }

    #[test]
    fn a_line_like_xxd_with_a_gap() {
        let l = line(0x10, b"Hello, world!\n\0\xff", 16, 8);
        assert_eq!(
            l,
            "00000010  48 65 6c 6c 6f 2c 20 77  6f 72 6c 64 21 0a 00 ff  |Hello, world!...|"
        );
        let short = line(0, b"ab", 16, 8);
        assert!(short.ends_with("   |ab|"), "{short}");
    }

    #[test]
    fn rows_leave_room_to_append() {
        assert_eq!(rows(0, 16), 1);
        assert_eq!(rows(15, 16), 1);
        assert_eq!(rows(16, 16), 2);
    }
}
