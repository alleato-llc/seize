//! A file being edited: its [`Buffer`], where it is saved, and its undo
//! history.
//!
//! Undo keeps whole versions of the piece list, not inverse edits: a version
//! is a few words a piece, and restoring one cannot drift from what was
//! there. Saving writes a new file beside the old one and renames it over,
//! so an interrupted save leaves the old file whole; the open buffer keeps
//! reading the old file's mapping, which stays valid after the rename, so
//! undo still works after a save.

use std::io::{self, BufWriter, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::buffer::{Buffer, Version};

/// How many steps undo keeps. Each is a copy of the piece list.
pub const UNDO_LIMIT: usize = 1000;

/// What an edit was, so that typing on in the same place joins the step
/// before it and one undo takes back a word rather than a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Typing,
    Erasing,
    /// Anything else: always a step of its own.
    Other,
}

/// One step that undo can take back: the version before it, and where the
/// cursor was.
#[derive(Clone, Debug)]
struct Step {
    before: Version,
    cursor: u64,
    revision: u64,
}

/// A file being edited.
#[derive(Debug)]
pub struct Document {
    buffer: Buffer,
    path: Option<PathBuf>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Which version is showing: every edit makes a new number, undo and
    /// redo go back to the number they had.
    revision: u64,
    next_revision: u64,
    saved: Option<u64>,
    /// How many times the bytes have changed, undo and redo included.
    changes: u64,
    /// The last edit's kind and the offset where the next edit of that kind
    /// would join it.
    last: Option<(Kind, u64)>,
}

impl Document {
    /// An empty, never-saved document.
    pub fn new() -> Document {
        Document::with(Buffer::from_bytes(Vec::new()), None, false)
    }

    /// A never-saved document holding `bytes`.
    pub fn from_bytes(bytes: Vec<u8>) -> Document {
        Document::with(Buffer::from_bytes(bytes), None, false)
    }

    /// The file at `path`.
    pub fn open(path: &Path) -> io::Result<Document> {
        Ok(Document::with(
            Buffer::open(path)?,
            Some(path.to_path_buf()),
            true,
        ))
    }

    fn with(buffer: Buffer, path: Option<PathBuf>, saved: bool) -> Document {
        Document {
            buffer,
            path,
            undo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
            next_revision: 1,
            saved: saved.then_some(0),
            changes: 0,
            last: None,
        }
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub fn len(&self) -> u64 {
        self.buffer.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The file's name, or "Untitled".
    pub fn name(&self) -> String {
        self.path
            .as_deref()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_string())
    }

    /// How many times the bytes have changed: every edit, undo and redo
    /// counts, a keystroke that joins the step before included. What was
    /// worked out from the bytes at one count still holds while it is the
    /// same. Another document counts from 0 too.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// Whether there are changes that are not in the file. A document that
    /// was never saved counts as changed once it holds anything.
    pub fn is_dirty(&self) -> bool {
        match self.saved {
            Some(saved) => saved != self.revision,
            None => self.revision != 0 || !self.buffer.is_empty(),
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Start an edit of `kind` at `at`, the cursor standing at `cursor`:
    /// keep the version before it for undo, unless it carries on the edit
    /// before. `joins_at` is where the next edit of the same kind would
    /// carry on from.
    fn begin(&mut self, kind: Kind, at: u64, cursor: u64, joins_at: u64) {
        let joins = kind != Kind::Other && self.last == Some((kind, at)) && self.redo.is_empty();
        if !joins {
            self.undo.push(Step {
                before: self.buffer.version(),
                cursor,
                revision: self.revision,
            });
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
            self.revision = self.next_revision;
            self.next_revision += 1;
        }
        self.redo.clear();
        self.last = Some((kind, joins_at));
        self.changes += 1;
    }

    /// Insert `bytes` at `at`.
    pub fn insert(&mut self, at: u64, bytes: &[u8], kind: Kind, cursor: u64) {
        if bytes.is_empty() {
            return;
        }
        let end = at + bytes.len() as u64;
        self.begin(kind, at, cursor, end);
        self.buffer.insert(at, bytes);
    }

    /// Write `bytes` over what is at `at`.
    pub fn overwrite(&mut self, at: u64, bytes: &[u8], kind: Kind, cursor: u64) {
        if bytes.is_empty() {
            return;
        }
        let end = at + bytes.len() as u64;
        self.begin(kind, at, cursor, end);
        self.buffer.overwrite(at, bytes);
    }

    /// Change the one byte at `at` (adding it, at the end), the next edit
    /// of `kind` joining at `then`: `at` itself after the first of two hex
    /// digits, the next byte after the second.
    pub fn set_byte(&mut self, at: u64, byte: u8, kind: Kind, cursor: u64, then: u64) {
        self.begin(kind, at, cursor, then);
        self.buffer.overwrite(at, &[byte]);
    }

    /// Change the byte at `at` as part of the edit just made (the second of
    /// two hex digits), the next edit of `kind` joining at `then`. Begins a
    /// step of its own only if the edit before was not of `kind`.
    pub fn amend_byte(&mut self, at: u64, byte: u8, kind: Kind, cursor: u64, then: u64) {
        match self.last {
            Some((last, _)) if last == kind && self.redo.is_empty() => {
                self.last = Some((kind, then));
                self.changes += 1;
            }
            _ => self.begin(kind, at, cursor, then),
        }
        self.buffer.overwrite(at, &[byte]);
    }

    /// Remove the bytes in `range`. Erasing backwards joins at the range's
    /// start; forwards (Delete) at the same place.
    pub fn delete(&mut self, range: Range<u64>, kind: Kind, cursor: u64) {
        let end = range.end.min(self.len());
        if range.start >= end {
            return;
        }
        let at = if cursor > range.start {
            end
        } else {
            range.start
        };
        self.begin(kind, at, cursor, range.start);
        self.buffer.delete(range.start..end);
    }

    /// End the run that edits are joined into, so the next edit is a step
    /// of its own (after the cursor moves, say).
    pub fn seal(&mut self) {
        self.last = None;
    }

    /// Take back the last step. Returns where the cursor was before it.
    pub fn undo(&mut self) -> Option<u64> {
        let step = self.undo.pop()?;
        let now = Step {
            before: self.buffer.version(),
            cursor: step.cursor,
            revision: self.revision,
        };
        self.buffer.restore(step.before);
        self.revision = step.revision;
        self.changes += 1;
        self.redo.push(now);
        self.last = None;
        Some(step.cursor)
    }

    /// Put back the last step undone. Returns where the cursor was before
    /// it.
    pub fn redo(&mut self) -> Option<u64> {
        let step = self.redo.pop()?;
        let now = Step {
            before: self.buffer.version(),
            cursor: step.cursor,
            revision: self.revision,
        };
        self.buffer.restore(step.before);
        self.revision = step.revision;
        self.changes += 1;
        self.undo.push(now);
        self.last = None;
        Some(step.cursor)
    }

    /// Write the document to its file.
    pub fn save(&mut self) -> io::Result<()> {
        let path = self
            .path
            .clone()
            .ok_or_else(|| io::Error::other("the document has no file yet: save it as one"))?;
        self.save_as(&path)
    }

    /// Write the document to `path`, which it is then saved in. The file
    /// is written beside `path` and renamed over it, so a failed save
    /// leaves what was there.
    pub fn save_as(&mut self, path: &Path) -> io::Result<()> {
        write_atomically(path, &self.buffer)?;
        self.path = Some(path.to_path_buf());
        self.saved = Some(self.revision);
        self.last = None;
        Ok(())
    }
}

impl Default for Document {
    fn default() -> Document {
        Document::new()
    }
}

/// Write `buffer` to a temporary file beside `path`, then rename it over
/// `path`, keeping the old file's permissions.
pub fn write_atomically(path: &Path, buffer: &Buffer) -> io::Result<()> {
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let permissions = std::fs::metadata(path).ok().map(|m| m.permissions());
    let mut temp = tempfile::Builder::new()
        .prefix(".seize-")
        .tempfile_in(dir)?;
    {
        let mut out = BufWriter::with_capacity(1 << 20, temp.as_file_mut());
        buffer.write_to(&mut out)?;
        out.flush()?;
    }
    temp.as_file().sync_all()?;
    if let Some(permissions) = permissions {
        temp.as_file().set_permissions(permissions)?;
    }
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}
