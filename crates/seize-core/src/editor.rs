//! Editing a document the way a person does: a cursor and a selection, hex
//! digits or characters typed in Overwrite or Insert mode, the clipboard,
//! Go to and Find. A window maps keys and clicks to these and shows what
//! they leave; every rule about what an edit does is here.
//!
//! The cursor is a byte offset from 0 to the length: the place past the
//! last byte is where typing appends. A selection runs from an anchor to
//! the cursor and covers both ends, as a hex editor's selection of bytes
//! does.

use std::ops::Range;

use crate::copy::{self, Style};
use crate::document::{Document, Kind};
use crate::expr::{self, Context, ExprError};
use crate::inspect::{self, Endian, Reading, READS};
use crate::search::{self, Direction, Found, Needle};

/// Which column keys type into.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pane {
    #[default]
    Hex,
    Text,
}

/// Whether typing replaces bytes or goes between them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Typing replaces the byte under the cursor and the length never
    /// changes, except by typing past the end. Backspace steps back; Delete
    /// does nothing. The safe mode for patching a binary.
    #[default]
    Overwrite,
    /// Typing inserts; Backspace and Delete remove.
    Insert,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Overwrite => "Overwrite",
            Mode::Insert => "Insert",
        }
    }
}

/// Bytes a row can show.
pub const WIDTHS: [usize; 4] = [8, 16, 24, 32];

/// Why an edit did nothing.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("Overwrite keeps every byte in place: switch to Insert to delete")]
    Overwriting,
    #[error("nothing is selected")]
    NoSelection,
    #[error("there is nothing to paste: {0}")]
    BadPaste(String),
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    Expr(#[from] ExprError),
    #[error("{0} is past the end ({1} bytes)")]
    PastEnd(u64, u64),
    #[error("{0} bytes is too much to copy at once (the most is {1}): save a part with the command line's `seize as`")]
    TooLarge(u64, u64),
}

/// A document, a cursor and how keys act on it.
#[derive(Debug)]
pub struct Editor {
    doc: Document,
    cursor: u64,
    anchor: Option<u64>,
    /// The high digit of the byte at the cursor is typed; the low one is next.
    half: bool,
    pane: Pane,
    mode: Mode,
    endian: Endian,
    width: usize,
}

impl Editor {
    pub fn new(doc: Document) -> Editor {
        Editor {
            doc,
            cursor: 0,
            anchor: None,
            half: false,
            pane: Pane::Hex,
            mode: Mode::Overwrite,
            endian: Endian::Little,
            width: 16,
        }
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    pub fn doc_mut(&mut self) -> &mut Document {
        &mut self.doc
    }

    pub fn cursor(&self) -> u64 {
        self.cursor
    }

    /// Whether the high digit of the byte at the cursor has just been typed.
    pub fn half_typed(&self) -> bool {
        self.half
    }

    pub fn pane(&self) -> Pane {
        self.pane
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn endian(&self) -> Endian {
        self.endian
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn set_pane(&mut self, pane: Pane) {
        self.pane = pane;
        self.settle();
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.settle();
    }

    pub fn toggle_mode(&mut self) {
        self.set_mode(match self.mode {
            Mode::Overwrite => Mode::Insert,
            Mode::Insert => Mode::Overwrite,
        });
    }

    pub fn set_endian(&mut self, endian: Endian) {
        self.endian = endian;
    }

    /// Bytes a row shows: one of [`WIDTHS`].
    pub fn set_width(&mut self, width: usize) {
        if WIDTHS.contains(&width) {
            self.width = width;
        }
    }

    /// The selected bytes, if a selection has been made.
    pub fn selection(&self) -> Option<Range<u64>> {
        let anchor = self.anchor?;
        let lo = anchor.min(self.cursor);
        let hi = anchor.max(self.cursor);
        let end = (hi + 1).min(self.doc.len());
        (lo < end).then_some(lo..end)
    }

    /// The selection, or the byte under the cursor: what Copy copies.
    pub fn target(&self) -> Option<Range<u64>> {
        self.selection()
            .or_else(|| (self.cursor < self.doc.len()).then_some(self.cursor..self.cursor + 1))
    }

    /// End a half-typed byte and the run edits join into.
    fn settle(&mut self) {
        self.half = false;
        self.doc.seal();
    }

    // Moving.

    /// Put the cursor at `offset` (kept within the document), carrying the
    /// selection along if `extend`, else dropping it.
    pub fn move_to(&mut self, offset: u64, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = offset.min(self.doc.len());
        self.settle();
    }

    /// Move by `delta` bytes (a negative one back), stopping at either end.
    pub fn move_by(&mut self, delta: i64, extend: bool) {
        let to = if delta < 0 {
            self.cursor.saturating_sub(delta.unsigned_abs())
        } else {
            self.cursor.saturating_add(delta as u64)
        };
        self.move_to(to, extend);
    }

    /// Move by `rows` rows; one that would go past either end stops at it.
    pub fn move_rows(&mut self, rows: i64, extend: bool) {
        let width = self.width as i64;
        self.move_by(rows.saturating_mul(width), extend);
    }

    /// To the start of the cursor's row.
    pub fn row_start(&mut self, extend: bool) {
        let w = self.width as u64;
        self.move_to(self.cursor / w * w, extend);
    }

    /// To the last byte of the cursor's row (or the end).
    pub fn row_end(&mut self, extend: bool) {
        let w = self.width as u64;
        self.move_to(self.cursor / w * w + w - 1, extend);
    }

    pub fn select_all(&mut self) {
        if self.doc.is_empty() {
            return;
        }
        self.anchor = Some(0);
        self.cursor = self.doc.len() - 1;
        self.settle();
    }

    /// Select `range` (the cursor on its last byte).
    pub fn select(&mut self, range: Range<u64>) {
        let end = range.end.min(self.doc.len());
        if range.start >= end {
            self.move_to(range.start, false);
            return;
        }
        self.anchor = Some(range.start);
        self.cursor = end - 1;
        self.settle();
    }

    // Typing.

    /// A key typed in the current pane: a hex digit in hex (anything else is
    /// ignored), a character in text. Returns whether it changed anything.
    pub fn type_char(&mut self, c: char) -> bool {
        match self.pane {
            Pane::Hex => match c.to_digit(16) {
                Some(d) => {
                    self.type_digit(d as u8);
                    true
                }
                None => false,
            },
            Pane::Text => {
                if c.is_control() {
                    return false;
                }
                let mut buf = [0u8; 4];
                self.put(c.encode_utf8(&mut buf).as_bytes(), Kind::Typing);
                true
            }
        }
    }

    /// A hex digit: the high half of the byte at the cursor, or with one
    /// typed, the low half, after which the cursor moves on.
    pub fn type_digit(&mut self, digit: u8) {
        let digit = digit & 0x0f;
        if !self.half {
            self.clear_selection_for_typing();
            let at = self.cursor;
            let old = self.doc.buffer().get(at);
            match (self.mode, old) {
                (Mode::Overwrite, Some(old)) => {
                    self.doc
                        .set_byte(at, digit << 4 | (old & 0x0f), Kind::Typing, at, at)
                }
                _ => self.doc.insert(at, &[digit << 4], Kind::Typing, at),
            }
            self.half = true;
        } else {
            let at = self.cursor;
            let old = self.doc.buffer().get(at).unwrap_or(0);
            self.doc
                .amend_byte(at, (old & 0xf0) | digit, Kind::Typing, at, at + 1);
            self.cursor = at + 1;
            self.half = false;
        }
    }

    /// Before typing over a selection: in Insert it goes, in Overwrite
    /// typing starts at its first byte.
    fn clear_selection_for_typing(&mut self) {
        if let Some(range) = self.selection() {
            if self.mode == Mode::Insert {
                self.doc.delete(range.clone(), Kind::Other, self.cursor);
            }
            self.cursor = range.start;
        }
        self.anchor = None;
    }

    /// `bytes` at the cursor, by the mode; the cursor moves past them.
    fn put(&mut self, bytes: &[u8], kind: Kind) {
        if self.half {
            // A half-typed byte is done; the bytes go after it.
            self.cursor += 1;
            self.half = false;
        }
        self.clear_selection_for_typing();
        let at = self.cursor;
        match self.mode {
            Mode::Overwrite => self.doc.overwrite(at, bytes, kind, at),
            Mode::Insert => self.doc.insert(at, bytes, kind, at),
        }
        self.cursor = at + bytes.len() as u64;
    }

    /// Backspace: in Insert, remove the selection or the byte before the
    /// cursor; in Overwrite, step back (and drop a half-typed digit).
    pub fn backspace(&mut self) {
        if self.mode == Mode::Overwrite {
            if self.half {
                self.half = false;
            } else {
                self.move_by(-1, false);
            }
            return;
        }
        if self.half {
            // Take back the half byte just inserted.
            self.half = false;
            let at = self.cursor;
            self.doc.delete(at..at + 1, Kind::Erasing, at + 1);
            return;
        }
        if let Some(range) = self.selection() {
            self.doc.delete(range.clone(), Kind::Other, self.cursor);
            self.move_to(range.start, false);
            return;
        }
        if self.cursor > 0 {
            let at = self.cursor - 1;
            self.doc.delete(at..at + 1, Kind::Erasing, self.cursor);
            self.cursor = at;
        }
    }

    /// Delete: in Insert, remove the selection or the byte at the cursor.
    pub fn delete(&mut self) -> Result<(), Refusal> {
        if self.mode == Mode::Overwrite {
            return Err(Refusal::Overwriting);
        }
        self.half = false;
        if let Some(range) = self.selection() {
            self.doc.delete(range.clone(), Kind::Other, self.cursor);
            self.move_to(range.start, false);
            return Ok(());
        }
        let at = self.cursor;
        self.doc.delete(at..at + 1, Kind::Erasing, at);
        Ok(())
    }

    /// Fill the selection with `byte`, keeping its length.
    pub fn fill(&mut self, byte: u8) -> Result<(), Refusal> {
        let range = self.selection().ok_or(Refusal::NoSelection)?;
        let bytes = vec![byte; (range.end - range.start) as usize];
        self.doc
            .overwrite(range.start, &bytes, Kind::Other, self.cursor);
        self.settle();
        Ok(())
    }

    /// Insert `count` copies of `byte` at the cursor, whatever the mode.
    pub fn insert_bytes(&mut self, byte: u8, count: usize) {
        self.half = false;
        self.anchor = None;
        let at = self.cursor;
        self.doc.insert(at, &vec![byte; count], Kind::Other, at);
        self.settle();
    }

    // The clipboard.

    /// The selection (or the byte under the cursor) written in `style`. A
    /// selection past [`copy::CLIPBOARD_LIMIT`] is refused rather than
    /// read: copying a 4 GB file would build a string several times that.
    pub fn copy(&self, style: Style) -> Result<String, Refusal> {
        let range = self.target().ok_or(Refusal::NoSelection)?;
        Self::within_limit(&range)?;
        Ok(copy::render(&self.doc.buffer().slice(range), style))
    }

    fn within_limit(range: &Range<u64>) -> Result<(), Refusal> {
        let n = range.end - range.start;
        if n > copy::CLIPBOARD_LIMIT {
            return Err(Refusal::TooLarge(n, copy::CLIPBOARD_LIMIT));
        }
        Ok(())
    }

    /// Copy, then remove the selection (Insert only).
    pub fn cut(&mut self, style: Style) -> Result<String, Refusal> {
        if self.mode == Mode::Overwrite {
            return Err(Refusal::Overwriting);
        }
        let range = self.selection().ok_or(Refusal::NoSelection)?;
        // Refused before anything is removed.
        Self::within_limit(&range)?;
        let text = copy::render(&self.doc.buffer().slice(range.clone()), style);
        self.doc.delete(range.clone(), Kind::Other, self.cursor);
        self.move_to(range.start, false);
        Ok(text)
    }

    /// Paste `text`: in the hex pane as hex digits (spaces, commas and `0x`
    /// allowed), in the text pane as its UTF-8. By the mode, the bytes go
    /// over or between what is there; the pasted bytes end up selected.
    pub fn paste(&mut self, text: &str) -> Result<(), Refusal> {
        let bytes = match self.pane {
            Pane::Hex => search::parse_hex_bytes(text)
                .map_err(|e| Refusal::BadPaste(format!("it is not hex ({e})")))?,
            Pane::Text => text.as_bytes().to_vec(),
        };
        if bytes.is_empty() {
            return Err(Refusal::BadPaste("the clipboard is empty".into()));
        }
        self.half = false;
        self.clear_selection_for_typing();
        let at = self.cursor;
        match self.mode {
            Mode::Overwrite => self.doc.overwrite(at, &bytes, Kind::Other, at),
            Mode::Insert => self.doc.insert(at, &bytes, Kind::Other, at),
        }
        self.select(at..at + bytes.len() as u64);
        Ok(())
    }

    // History.

    pub fn undo(&mut self) -> bool {
        self.half = false;
        match self.doc.undo() {
            Some(cursor) => {
                self.anchor = None;
                self.cursor = cursor.min(self.doc.len());
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        self.half = false;
        match self.doc.redo() {
            Some(cursor) => {
                self.anchor = None;
                self.cursor = cursor.min(self.doc.len());
                true
            }
            None => false,
        }
    }

    // Going places.

    /// The offset `input` names (see [`expr`]), from the cursor.
    pub fn offset_of(&self, input: &str) -> Result<u64, Refusal> {
        let context = Context {
            here: self.cursor,
            end: self.doc.len(),
        };
        let at = expr::evaluate(input, context)?;
        if at > self.doc.len() {
            return Err(Refusal::PastEnd(at, self.doc.len()));
        }
        Ok(at)
    }

    /// Go to the offset `input` names, extending the selection if asked.
    pub fn go_to(&mut self, input: &str, extend: bool) -> Result<u64, Refusal> {
        let at = self.offset_of(input)?;
        self.move_to(at, extend);
        Ok(at)
    }

    /// Find `needle` after the cursor (or before it) and select it.
    pub fn find(&mut self, needle: &Needle, direction: Direction) -> Result<Found, Refusal> {
        let from = match (direction, self.selection()) {
            (Direction::Forward, Some(range)) => range.start + 1,
            (Direction::Forward, None) => self.cursor,
            (Direction::Backward, Some(range)) => range.start,
            (Direction::Backward, None) => self.cursor,
        };
        let found =
            search::find(self.doc.buffer(), needle, from, direction).ok_or(Refusal::NotFound)?;
        self.select(found.at..found.at + needle.len() as u64);
        Ok(found)
    }

    // Reading.

    /// Where the inspector reads: the start of the selection, or the
    /// cursor. (After selecting forwards the cursor is on the last byte,
    /// which is not where a value selected would start.)
    pub fn inspect_at(&self) -> u64 {
        self.selection().map_or(self.cursor, |r| r.start)
    }

    /// The data inspector's readings at [`Editor::inspect_at`], each marked
    /// if it reads past the end of the selection.
    pub fn inspect(&self) -> Vec<Reading> {
        let at = self.inspect_at();
        let bytes = self.doc.buffer().slice(at..at + READS as u64);
        let mut readings = inspect::inspect(&bytes, self.endian);
        if let Some(range) = self.selection() {
            let selected = range.end - range.start;
            for r in &mut readings {
                r.beyond = r.size as u64 > selected;
            }
        }
        readings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(bytes: &[u8]) -> Editor {
        Editor::new(Document::from_bytes(bytes.to_vec()))
    }

    fn bytes(e: &Editor) -> Vec<u8> {
        e.doc().buffer().slice(0..e.doc().len())
    }

    #[test]
    fn typing_hex_overwrites_a_digit_at_a_time() {
        let mut e = editor(&[0x00, 0x11, 0x22]);
        e.type_char('a');
        assert_eq!(bytes(&e), [0xa0, 0x11, 0x22]);
        assert!(e.half_typed());
        e.type_char('B');
        assert_eq!(bytes(&e), [0xab, 0x11, 0x22]);
        assert_eq!(e.cursor(), 1);
        e.type_char('z');
        assert_eq!(bytes(&e), [0xab, 0x11, 0x22]);
        e.type_char('f');
        assert_eq!(bytes(&e), [0xab, 0xf1, 0x22]);
        // One undo takes the whole run back.
        assert!(e.undo());
        assert_eq!(bytes(&e), [0x00, 0x11, 0x22]);
        assert_eq!(e.cursor(), 0);
        assert!(e.redo());
        assert_eq!(bytes(&e), [0xab, 0xf1, 0x22]);
    }

    #[test]
    fn typing_past_the_end_appends_even_in_overwrite() {
        let mut e = editor(&[1]);
        e.move_to(1, false);
        e.type_char('4');
        e.type_char('2');
        assert_eq!(bytes(&e), [1, 0x42]);
        assert_eq!(e.cursor(), 2);
    }

    #[test]
    fn insert_mode_inserts_and_removes() {
        let mut e = editor(b"ac");
        e.set_mode(Mode::Insert);
        e.set_pane(Pane::Text);
        e.move_to(1, false);
        e.type_char('b');
        assert_eq!(bytes(&e), b"abc");
        e.set_pane(Pane::Hex);
        e.type_char('2');
        e.type_char('1');
        assert_eq!(bytes(&e), b"ab!c");
        e.backspace();
        e.backspace();
        assert_eq!(bytes(&e), b"ac");
        e.delete().unwrap();
        assert_eq!(bytes(&e), b"a");
    }

    #[test]
    fn backspace_takes_back_a_half_typed_inserted_byte() {
        let mut e = editor(b"xy");
        e.set_mode(Mode::Insert);
        e.move_to(1, false);
        e.type_char('f');
        assert_eq!(bytes(&e), [b'x', 0xf0, b'y']);
        e.backspace();
        assert_eq!(bytes(&e), b"xy");
        assert_eq!(e.cursor(), 1);
    }

    #[test]
    fn overwrite_keeps_the_length() {
        let mut e = editor(b"abc");
        e.move_to(2, false);
        e.backspace();
        assert_eq!(e.cursor(), 1);
        assert_eq!(e.delete(), Err(Refusal::Overwriting));
        assert_eq!(bytes(&e), b"abc");
    }

    #[test]
    fn selections_cover_both_ends() {
        let mut e = editor(b"0123456789");
        e.move_to(2, false);
        e.move_by(3, true);
        assert_eq!(e.selection(), Some(2..6));
        e.move_by(-5, true);
        assert_eq!(e.selection(), Some(0..3));
        assert_eq!(e.copy(Style::Text).unwrap(), "012");
        e.move_by(1, false);
        assert_eq!(e.selection(), None);
        assert_eq!(e.copy(Style::Text).unwrap(), "1");
    }

    #[test]
    fn typing_over_a_selection() {
        let mut e = editor(b"abcdef");
        e.set_pane(Pane::Text);
        e.select(1..4);
        e.type_char('X');
        assert_eq!(bytes(&e), b"aXcdef");
        e.set_mode(Mode::Insert);
        e.select(1..4);
        e.type_char('Y');
        assert_eq!(bytes(&e), b"aYef");
    }

    #[test]
    fn paste_hex_or_text() {
        let mut e = editor(b"....");
        e.move_to(1, false);
        e.paste("0x41, 0x42").unwrap();
        assert_eq!(bytes(&e), b".AB.");
        assert_eq!(e.selection(), Some(1..3));
        assert!(matches!(e.paste("hello"), Err(Refusal::BadPaste(_))));
        e.set_mode(Mode::Insert);
        e.set_pane(Pane::Text);
        e.move_to(0, false);
        e.paste("hi").unwrap();
        assert_eq!(bytes(&e), b"hi.AB.");
    }

    #[test]
    fn cut_needs_insert_and_a_selection() {
        let mut e = editor(b"abcdef");
        e.select(1..3);
        assert_eq!(e.cut(Style::Hex), Err(Refusal::Overwriting));
        e.set_mode(Mode::Insert);
        assert_eq!(e.cut(Style::Hex).unwrap(), "6263");
        assert_eq!(bytes(&e), b"adef");
        assert_eq!(e.cut(Style::Hex), Err(Refusal::NoSelection));
    }

    #[test]
    fn go_to_and_find() {
        let mut e = editor(b"..MZ....MZ..");
        assert_eq!(e.go_to("0x8", false), Ok(8));
        assert_eq!(e.go_to("+2", false), Ok(10));
        assert_eq!(e.go_to("end+1", false), Err(Refusal::PastEnd(13, 12)));
        let mz = Needle::hex("4d 5a").unwrap();
        e.move_to(0, false);
        assert_eq!(e.find(&mz, Direction::Forward).unwrap().at, 2);
        assert_eq!(e.selection(), Some(2..4));
        assert_eq!(e.find(&mz, Direction::Forward).unwrap().at, 8);
        let wrapped = e.find(&mz, Direction::Forward).unwrap();
        assert_eq!(
            wrapped,
            Found {
                at: 2,
                wrapped: true
            }
        );
        assert_eq!(e.find(&mz, Direction::Backward).unwrap().at, 8);
        let none = Needle::text("PE", false).unwrap();
        assert_eq!(e.find(&none, Direction::Forward), Err(Refusal::NotFound));
    }

    #[test]
    fn rows_move_by_the_width() {
        let mut e = editor(&[0; 40]);
        e.set_width(16);
        e.move_to(5, false);
        e.move_rows(1, false);
        assert_eq!(e.cursor(), 21);
        e.row_end(false);
        assert_eq!(e.cursor(), 31);
        e.move_rows(1, false);
        assert_eq!(e.cursor(), 40);
        e.move_rows(-10, false);
        assert_eq!(e.cursor(), 0);
    }

    #[test]
    fn fill_and_insert_bytes() {
        let mut e = editor(b"abcdef");
        assert_eq!(e.fill(0), Err(Refusal::NoSelection));
        e.select(1..3);
        e.fill(b'.').unwrap();
        assert_eq!(bytes(&e), b"a..def");
        e.move_to(6, false);
        e.insert_bytes(0, 2);
        assert_eq!(bytes(&e), b"a..def\0\0");
        assert!(e.undo());
        assert!(e.undo());
        assert_eq!(bytes(&e), b"abcdef");
    }

    #[test]
    fn the_inspector_reads_at_the_cursor() {
        let mut e = editor(&[0, 0x34, 0x12]);
        e.move_to(1, false);
        let u16 = e.inspect().into_iter().find(|r| r.name == "u16").unwrap();
        assert_eq!(u16.value.unwrap(), "4660");
        e.set_endian(Endian::Big);
        let u16 = e.inspect().into_iter().find(|r| r.name == "u16").unwrap();
        assert_eq!(u16.value.unwrap(), "13330");
    }
}
