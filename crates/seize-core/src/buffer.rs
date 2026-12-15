//! The bytes being edited: a piece table over the file as it was opened.
//!
//! The file is mapped, never copied, and never written while it is open.
//! Every byte typed, pasted or inserted is appended to one growing `added`
//! buffer, and the document is a list of [`Piece`]s, each a run of either
//! the original or the added bytes. An insert or a delete only splits and
//! drops pieces, so it costs the same in a 4 GB file as in a 4 KB one, and
//! a version of the document is just its list of pieces, which is what
//! undo keeps.
//!
//! Finding the piece under an offset walks the list, so a cost grows with
//! the number of edits, not with the file. Typing at one place extends one
//! piece rather than adding a piece a key.

use std::fs::File;
use std::io::{self, Write};
use std::ops::Range;
use std::path::Path;

use memmap2::Mmap;

/// The file's bytes as opened: mapped, or held (an empty file cannot be
/// mapped, and tests build buffers from bytes).
enum Original {
    Mapped(Mmap),
    Held(Vec<u8>),
}

impl Original {
    fn bytes(&self) -> &[u8] {
        match self {
            Original::Mapped(map) => map,
            Original::Held(bytes) => bytes,
        }
    }
}

/// Where a piece's bytes are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Original,
    Added,
}

/// A run of bytes from one source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Piece {
    source: Source,
    start: usize,
    len: usize,
}

/// One version of the document: its pieces and their total length. Cheap
/// to keep (a few words a piece); restoring one is how undo works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Version {
    pieces: Vec<Piece>,
    len: u64,
}

/// The document's bytes.
pub struct Buffer {
    original: Original,
    added: Vec<u8>,
    pieces: Vec<Piece>,
    len: u64,
}

impl std::fmt::Debug for Buffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Buffer")
            .field("len", &self.len)
            .field("pieces", &self.pieces.len())
            .finish()
    }
}

impl Buffer {
    /// A buffer holding `bytes`.
    pub fn from_bytes(bytes: Vec<u8>) -> Buffer {
        Buffer::over(Original::Held(bytes))
    }

    /// The file at `path`, mapped. The file must not be truncated by another
    /// program while it is open: a mapped page that is gone cannot be read.
    pub fn open(path: &Path) -> io::Result<Buffer> {
        let file = File::open(path)?;
        let meta = file.metadata()?;
        if meta.is_dir() {
            return Err(io::Error::other("it is a folder, not a file"));
        }
        if meta.len() == 0 {
            return Ok(Buffer::from_bytes(Vec::new()));
        }
        // SAFETY of the map: memmap2 marks it unsafe because another process
        // can change the file under it. seize never writes the file it has
        // open (saving writes a new file and renames it over), and says in
        // its documentation that the file must not be truncated meanwhile.
        #[allow(unsafe_code)]
        let map = unsafe { Mmap::map(&file)? };
        Ok(Buffer::over(Original::Mapped(map)))
    }

    fn over(original: Original) -> Buffer {
        let len = original.bytes().len();
        let pieces = if len == 0 {
            Vec::new()
        } else {
            vec![Piece {
                source: Source::Original,
                start: 0,
                len,
            }]
        };
        Buffer {
            original,
            added: Vec::new(),
            pieces,
            len: len as u64,
        }
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn bytes_of(&self, piece: &Piece) -> &[u8] {
        let all = match piece.source {
            Source::Original => self.original.bytes(),
            Source::Added => &self.added,
        };
        &all[piece.start..piece.start + piece.len]
    }

    /// The byte at `offset`, if there is one.
    pub fn get(&self, offset: u64) -> Option<u8> {
        self.chunks(offset..offset.saturating_add(1))
            .next()
            .map(|c| c[0])
    }

    /// The bytes in `range`, cut to the end of the buffer.
    pub fn slice(&self, range: Range<u64>) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(range.end.saturating_sub(range.start).min(1 << 20) as usize);
        for chunk in self.chunks(range) {
            out.extend_from_slice(chunk);
        }
        out
    }

    /// The bytes in `range`, cut to the end of the buffer, as the runs they
    /// are stored in: what searching and saving read, with no copy.
    pub fn chunks(&self, range: Range<u64>) -> Chunks<'_> {
        let end = range.end.min(self.len);
        Chunks {
            buffer: self,
            index: 0,
            at: 0,
            from: range.start.min(end),
            to: end,
        }
    }

    /// For each byte in `range` (cut to the end), whether it was typed,
    /// pasted or inserted since the file was opened, rather than read from
    /// it.
    pub fn edited(&self, range: Range<u64>) -> Vec<bool> {
        let end = range.end.min(self.len);
        let mut out = Vec::with_capacity(end.saturating_sub(range.start) as usize);
        let mut at = 0u64;
        for piece in &self.pieces {
            let next = at + piece.len as u64;
            if next > range.start && at < end {
                let from = range.start.max(at);
                let to = end.min(next);
                let added = piece.source == Source::Added;
                out.extend(std::iter::repeat_n(added, (to - from) as usize));
            }
            if next >= end {
                break;
            }
            at = next;
        }
        out
    }

    /// Put `bytes` at `at`, moving everything from there along. `at` past
    /// the end means the end.
    pub fn insert(&mut self, at: u64, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let at = at.min(self.len);
        let start = self.added.len();
        self.added.extend_from_slice(bytes);
        let new = Piece {
            source: Source::Added,
            start,
            len: bytes.len(),
        };
        self.len += bytes.len() as u64;

        let mut offset = 0u64;
        for i in 0..self.pieces.len() {
            let piece = self.pieces[i];
            let end = offset + piece.len as u64;
            if at == end {
                // Typing on from the last thing typed grows its piece.
                if piece.source == Source::Added && piece.start + piece.len == start {
                    self.pieces[i].len += bytes.len();
                    return;
                }
            } else if at < end {
                if at == offset {
                    self.pieces.insert(i, new);
                } else {
                    let cut = (at - offset) as usize;
                    let left = Piece { len: cut, ..piece };
                    let right = Piece {
                        start: piece.start + cut,
                        len: piece.len - cut,
                        ..piece
                    };
                    self.pieces.splice(i..=i, [left, new, right]);
                }
                return;
            }
            offset = end;
        }
        self.pieces.push(new);
    }

    /// Remove the bytes in `range` (cut to the end).
    pub fn delete(&mut self, range: Range<u64>) {
        let end = range.end.min(self.len);
        let start = range.start.min(end);
        if start == end {
            return;
        }
        let mut kept = Vec::with_capacity(self.pieces.len() + 1);
        let mut offset = 0u64;
        for piece in &self.pieces {
            let piece_end = offset + piece.len as u64;
            if piece_end <= start || offset >= end {
                kept.push(*piece);
            } else {
                if offset < start {
                    kept.push(Piece {
                        len: (start - offset) as usize,
                        ..*piece
                    });
                }
                if piece_end > end {
                    let skip = (end - offset) as usize;
                    kept.push(Piece {
                        start: piece.start + skip,
                        len: piece.len - skip,
                        ..*piece
                    });
                }
            }
            offset = piece_end;
        }
        self.pieces = kept;
        self.len -= end - start;
    }

    /// Write `bytes` over what is at `at`, adding to the end what runs past
    /// it.
    pub fn overwrite(&mut self, at: u64, bytes: &[u8]) {
        let at = at.min(self.len);
        self.delete(at..at.saturating_add(bytes.len() as u64));
        self.insert(at, bytes);
    }

    /// Every byte, in order, to `out`.
    pub fn write_to(&self, out: &mut impl Write) -> io::Result<()> {
        for chunk in self.chunks(0..self.len) {
            out.write_all(chunk)?;
        }
        Ok(())
    }

    pub(crate) fn version(&self) -> Version {
        Version {
            pieces: self.pieces.clone(),
            len: self.len,
        }
    }

    pub(crate) fn restore(&mut self, version: Version) {
        self.pieces = version.pieces;
        self.len = version.len;
    }

    /// How many runs the document is in: one for a file as opened.
    pub fn pieces(&self) -> usize {
        self.pieces.len()
    }
}

/// The runs of a range of a [`Buffer`], borrowed.
pub struct Chunks<'a> {
    buffer: &'a Buffer,
    index: usize,
    /// The offset where piece `index` starts.
    at: u64,
    from: u64,
    to: u64,
}

impl<'a> Iterator for Chunks<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        while self.from < self.to {
            let piece = self.buffer.pieces.get(self.index)?;
            let end = self.at + piece.len as u64;
            if end <= self.from {
                self.index += 1;
                self.at = end;
                continue;
            }
            let bytes = self.buffer.bytes_of(piece);
            let lo = (self.from - self.at) as usize;
            let hi = (self.to.min(end) - self.at) as usize;
            self.from = self.at + hi as u64;
            return Some(&bytes[lo..hi]);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(buffer: &Buffer) -> Vec<u8> {
        buffer.slice(0..buffer.len())
    }

    #[test]
    fn inserting_splits_a_piece_and_typing_on_extends_one() {
        let mut b = Buffer::from_bytes(b"hello world".to_vec());
        b.insert(5, b",");
        assert_eq!(all(&b), b"hello, world");
        assert_eq!(b.pieces(), 3);
        b.insert(6, b" there");
        b.insert(12, b"!");
        assert_eq!(all(&b), b"hello, there! world");
        // The two later inserts went on from the first: still three pieces.
        assert_eq!(b.pieces(), 3);
    }

    #[test]
    fn deleting_across_pieces() {
        let mut b = Buffer::from_bytes(b"0123456789".to_vec());
        b.insert(5, b"abc");
        // 01234abc56789 without 34abc5.
        b.delete(3..9);
        assert_eq!(all(&b), b"0126789");
        assert_eq!(b.len(), 7);
        b.delete(4..100);
        assert_eq!(all(&b), b"0126");
    }

    #[test]
    fn overwriting_past_the_end_grows_it() {
        let mut b = Buffer::from_bytes(b"abcd".to_vec());
        b.overwrite(2, b"XYZ");
        assert_eq!(all(&b), b"abXYZ");
    }

    #[test]
    fn edited_marks_the_added_bytes() {
        let mut b = Buffer::from_bytes(b"aaaa".to_vec());
        b.overwrite(1, b"B");
        assert_eq!(b.edited(0..4), [false, true, false, false]);
        assert_eq!(b.edited(2..10), [false, false]);
    }

    #[test]
    fn an_empty_buffer_takes_inserts() {
        let mut b = Buffer::from_bytes(Vec::new());
        assert_eq!(b.get(0), None);
        b.insert(10, b"hi");
        assert_eq!(all(&b), b"hi");
    }
}
