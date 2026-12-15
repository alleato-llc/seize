//! A document's structure as the window and the terminal show it: its
//! fields read again when the bytes change, listed as rows, some open, one
//! picked; the field at the cursor, and the next and previous field.
//!
//! Which fields are open and which is picked are kept by path
//! (`chunks[2].len`), so they last when the document is read again after an
//! edit.
//!
//! Reading again costs what the tree costs, not what the edit does. A tree
//! of up to [`QUICK_FIELDS`] fields is read again after every edit; a
//! bigger one waits until typing has paused for [`PAUSE`]
//! ([`Outline::refresh_when_idle`]), and keeps showing the fields as they
//! were until then.

use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;
use std::time::{Duration, Instant};

use super::formats::Formats;
use super::parse::Limits;
use super::tree::Tree;
use crate::Document;

/// The most fields a tree may have to be read again at once after an
/// edit: a few milliseconds' work.
pub const QUICK_FIELDS: usize = 5_000;

/// How long typing must pause before a bigger tree is read again.
pub const PAUSE: Duration = Duration::from_millis(250);

/// One row of the list: a field, how deep it is (0 for the root's own
/// fields), whether it has fields and whether they are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub index: usize,
    pub depth: usize,
    pub has_fields: bool,
    pub open: bool,
}

/// The fields of the document being edited.
#[derive(Debug)]
pub struct Outline {
    formats: Formats,
    /// The format asked for, by id; `None` finds it from the file.
    asked: Option<String>,
    tree: Option<Tree>,
    /// The document's [`Document::changes`] when it was read.
    read_at: Option<u64>,
    /// Why there is no tree.
    why: Option<String>,
    /// Fields shown open, by path, and the same by index in `tree`.
    open: HashSet<String>,
    open_at: HashSet<usize>,
    /// The field picked, by path.
    picked: Option<String>,
    limits: Limits,
    /// A read held back while typing goes on: the document's changes as
    /// last seen, and when they were first seen.
    waiting: Option<(u64, Instant)>,
}

impl Outline {
    pub fn new(formats: Formats) -> Outline {
        Outline {
            formats,
            asked: None,
            tree: None,
            read_at: None,
            why: None,
            open: HashSet::new(),
            open_at: HashSet::new(),
            picked: None,
            limits: Limits::default(),
            waiting: None,
        }
    }

    pub fn formats(&self) -> &Formats {
        &self.formats
    }

    /// Forget everything about the last document: another is open.
    pub fn reset(&mut self) {
        self.asked = None;
        self.tree = None;
        self.read_at = None;
        self.why = None;
        self.open.clear();
        self.open_at.clear();
        self.picked = None;
        self.waiting = None;
    }

    /// Read `doc` with `format` (an id, or a `.ksy` file), or with the one
    /// its first bytes fit if `format` is empty. Returns the format's id.
    pub fn use_format(&mut self, format: &str, doc: &Document) -> Result<String, String> {
        let format = format.trim();
        let id = if format.is_empty() {
            None
        } else if format.ends_with(".ksy") || Path::new(format).is_file() {
            Some(self.formats.load_file(Path::new(format))?.id.clone())
        } else if self.formats.get(format).is_some() {
            Some(format.to_owned())
        } else {
            return Err(format!("There is no format '{format}'"));
        };
        self.asked = id;
        self.read_at = None;
        self.refresh(doc);
        match (&self.tree, &self.why) {
            (Some(tree), _) => Ok(tree.format.clone()),
            (None, Some(why)) => Err(why.clone()),
            (None, None) => Err("Nothing was read".into()),
        }
    }

    /// Read `doc` again if its bytes changed since it was last read, as
    /// after an edit: at once if the tree is small, else only once the
    /// changes have stopped for [`PAUSE`] (by `now`). Returns whether it
    /// was read.
    pub fn refresh_when_idle(&mut self, doc: &Document, now: Instant) -> bool {
        let changes = doc.changes();
        if self.read_at == Some(changes) {
            self.waiting = None;
            return false;
        }
        let big = self
            .tree
            .as_ref()
            .is_some_and(|t| t.nodes.len() > QUICK_FIELDS);
        if big && self.read_at.is_some() {
            match self.waiting {
                Some((seen, since)) if seen == changes => {
                    if now.saturating_duration_since(since) < PAUSE {
                        return false;
                    }
                }
                _ => {
                    self.waiting = Some((changes, now));
                    return false;
                }
            }
        }
        self.refresh(doc)
    }

    /// How long from `now` until a read held back by
    /// [`Outline::refresh_when_idle`] is due; none when none is.
    pub fn due(&self, now: Instant) -> Option<Duration> {
        let (_, since) = self.waiting?;
        Some(PAUSE.saturating_sub(now.saturating_duration_since(since)))
    }

    /// Read `doc` again now if its bytes changed since it was last read:
    /// before anything is done with its fields. Returns whether it was
    /// read.
    pub fn refresh(&mut self, doc: &Document) -> bool {
        self.waiting = None;
        if self.read_at == Some(doc.changes()) {
            return false;
        }
        self.read_at = Some(doc.changes());
        let buffer = doc.buffer();
        let spec = match &self.asked {
            Some(id) => self.formats.get(id),
            None => {
                let extension = doc
                    .path()
                    .and_then(|p| p.extension())
                    .map(|e| e.to_string_lossy().into_owned());
                self.formats.detect(buffer, extension.as_deref())
            }
        };
        let Some(spec) = spec else {
            self.tree = None;
            self.why = Some("No format fits this file".into());
            self.open_at.clear();
            return true;
        };
        let tree = self.formats.parse(spec, buffer, self.limits);
        self.open_at = (0..tree.nodes.len())
            .filter(|&i| !tree.nodes[i].children.is_empty() && self.open.contains(&tree.path(i)))
            .collect();
        self.tree = Some(tree);
        self.why = None;
        true
    }

    pub fn tree(&self) -> Option<&Tree> {
        self.tree.as_ref()
    }

    /// Why there are no fields, once read.
    pub fn why_none(&self) -> Option<&str> {
        self.why.as_deref()
    }

    /// The fields to list: the root's, and inside each open one its own.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let Some(tree) = &self.tree else {
            return rows;
        };
        let Some(root) = tree.root() else {
            return rows;
        };
        let mut stack: Vec<(usize, usize)> = root.children.iter().rev().map(|&c| (c, 0)).collect();
        while let Some((index, depth)) = stack.pop() {
            let node = &tree.nodes[index];
            let has_fields = !node.children.is_empty();
            let open = has_fields && self.open_at.contains(&index);
            rows.push(Row {
                index,
                depth,
                has_fields,
                open,
            });
            if open {
                stack.extend(node.children.iter().rev().map(|&c| (c, depth + 1)));
            }
        }
        rows
    }

    /// Show or hide the fields inside `index`.
    pub fn toggle(&mut self, index: usize) {
        let Some(tree) = &self.tree else { return };
        if tree.nodes.get(index).is_none_or(|n| n.children.is_empty()) {
            return;
        }
        let path = tree.path(index);
        if self.open_at.remove(&index) {
            self.open.remove(&path);
        } else {
            self.open_at.insert(index);
            self.open.insert(path);
        }
    }

    /// Pick `index`, opening the fields it is inside.
    pub fn pick(&mut self, index: usize) {
        let Some(tree) = &self.tree else { return };
        if index >= tree.nodes.len() {
            return;
        }
        let mut at = tree.nodes[index].parent;
        while let Some(i) = at {
            if tree.nodes[i].parent.is_some() && self.open_at.insert(i) {
                self.open.insert(tree.path(i));
            }
            at = tree.nodes[i].parent;
        }
        self.picked = Some(tree.path(index));
    }

    /// The field picked.
    pub fn picked(&self) -> Option<usize> {
        let tree = self.tree.as_ref()?;
        let path = self.picked.as_deref()?;
        tree.find(path).filter(|&i| i != 0)
    }

    /// Pick the innermost field at `offset`: the cursor moved there.
    pub fn follow(&mut self, offset: u64) {
        if let Some(i) = self.tree.as_ref().and_then(|t| t.at(offset)) {
            if i != 0 {
                self.pick(i);
            }
        }
    }

    /// Pick the row `delta` rows from the one picked (the first row if
    /// none is), and return it.
    pub fn step(&mut self, delta: i64) -> Option<usize> {
        let rows = self.rows();
        if rows.is_empty() {
            return None;
        }
        let here = self
            .picked()
            .and_then(|p| rows.iter().position(|r| r.index == p));
        let next = match here {
            Some(at) => (at as i64 + delta).clamp(0, rows.len() as i64 - 1) as usize,
            None => 0,
        };
        let index = rows[next].index;
        self.pick(index);
        Some(index)
    }

    /// The field to select, picked: the one picked, or, when `selected`
    /// already covers it (or it has no bytes), the field around it.
    pub fn to_select(&mut self, selected: Option<&Range<u64>>) -> Option<usize> {
        let tree = self.tree.as_ref()?;
        let mut index = self.picked()?;
        loop {
            let place = tree.place(index);
            let covered = selected == Some(&place) || place.is_empty();
            match tree.nodes[index].parent {
                Some(parent) if covered && parent != 0 => index = parent,
                _ => break,
            }
        }
        if tree.place(index).is_empty() {
            return None;
        }
        self.pick(index);
        Some(index)
    }

    /// The bytes of the file a field covers, or, for one read from
    /// decoded bytes, those it was decoded from ([`Tree::place`]).
    pub fn span(&self, index: usize) -> Option<Range<u64>> {
        let tree = self.tree.as_ref()?;
        tree.nodes.get(index)?;
        Some(tree.place(index))
    }

    /// Where the next field with no fields inside it starts after
    /// `offset`, or the last one before it when not `forward`.
    pub fn next_field(&self, offset: u64, forward: bool) -> Option<u64> {
        let tree = self.tree.as_ref()?;
        let leaves = tree.within(0..u64::MAX).map(|i| tree.nodes[i].range.start);
        if forward {
            leaves.filter(|&s| s > offset).min()
        } else {
            leaves.filter(|&s| s < offset).max()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure::{Formats, Source};

    fn outline() -> (Outline, Document) {
        let mut formats = Formats::new();
        // One folder a call: tests run side by side.
        static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("seize-outline-{}-{call}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ksy = dir.join("pair.ksy");
        std::fs::write(
            &ksy,
            "meta: {id: pair}\nseq:\n  - {id: magic, contents: [0xab]}\n  - {id: head, type: head}\n  - {id: tail, type: u1}\ntypes:\n  head:\n    seq: [{id: a, type: u1}, {id: b, type: u1}]\n",
        )
        .unwrap();
        formats.load_file(&ksy).unwrap();
        assert!(matches!(formats.list()[0].1, Source::File(_)));
        (
            Outline::new(formats),
            Document::from_bytes(vec![0xab, 1, 2, 3]),
        )
    }

    #[test]
    fn a_big_tree_waits_for_typing_to_pause() {
        use crate::document::Kind;
        let mut formats = Formats::new();
        let dir = std::env::temp_dir().join(format!("seize-outline-big-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ksy = dir.join("many.ksy");
        std::fs::write(
            &ksy,
            "meta: {id: many}\nseq: [{id: b, type: u1, repeat: eos}]\n",
        )
        .unwrap();
        formats.load_file(&ksy).unwrap();
        let mut o = Outline::new(formats);
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);

        // Small: read again at once, every time.
        let mut doc = Document::from_bytes(vec![0; 10]);
        o.use_format("many", &doc).unwrap();
        doc.overwrite(0, &[1], Kind::Other, 0);
        assert!(o.refresh_when_idle(&doc, at(0)));
        assert_eq!(o.due(at(0)), None);

        // Big: an edit is held back while typing goes on...
        let mut doc = Document::from_bytes(vec![0; QUICK_FIELDS + 1]);
        o.reset();
        o.use_format("many", &doc).unwrap();
        doc.overwrite(0, &[1], Kind::Other, 0);
        assert!(!o.refresh_when_idle(&doc, at(0)));
        assert_eq!(o.tree().unwrap().show(2), "0", "the fields as they were");
        assert_eq!(o.due(at(100)), Some(PAUSE - Duration::from_millis(100)));
        doc.overwrite(1, &[2], Kind::Other, 1);
        assert!(
            !o.refresh_when_idle(&doc, at(200)),
            "another key: wait again"
        );
        assert!(!o.refresh_when_idle(&doc, at(400)));
        assert_eq!(o.due(at(450)), Some(Duration::ZERO));
        // ...and read once it pauses.
        assert!(o.refresh_when_idle(&doc, at(450)));
        assert_eq!(o.due(at(450)), None);
        assert_eq!(o.tree().unwrap().show(2), "1");
        assert!(!o.refresh_when_idle(&doc, at(900)), "nothing changed");

        // Doing something with the fields reads them now.
        doc.overwrite(0, &[7], Kind::Other, 0);
        assert!(!o.refresh_when_idle(&doc, at(1000)));
        assert!(o.refresh(&doc));
        assert_eq!(o.due(at(1000)), None);
        assert_eq!(o.tree().unwrap().show(2), "7");
    }

    #[test]
    fn rows_open_and_follow_the_cursor() {
        let (mut o, doc) = outline();
        assert!(o.refresh(&doc));
        assert!(!o.refresh(&doc), "nothing changed");
        let tree = o.tree().unwrap();
        let names = |o: &Outline| -> Vec<String> {
            o.rows()
                .iter()
                .map(|r| {
                    format!(
                        "{}{}",
                        "  ".repeat(r.depth),
                        o.tree().unwrap().path(r.index)
                    )
                })
                .collect()
        };
        assert_eq!(tree.format, "pair");
        assert_eq!(names(&o), ["magic", "head", "tail"]);
        o.follow(2);
        assert_eq!(names(&o), ["magic", "head", "  head.a", "  head.b", "tail"]);
        assert_eq!(o.tree().unwrap().path(o.picked().unwrap()), "head.b");
        assert_eq!(o.span(o.picked().unwrap()), Some(2..3));
        assert_eq!(
            o.step(1).map(|i| o.tree().unwrap().path(i)),
            Some("tail".into())
        );
        assert_eq!(
            o.step(-10).map(|i| o.tree().unwrap().path(i)),
            Some("magic".into())
        );
        let head = o.tree().unwrap().find("head").unwrap();
        o.toggle(head);
        assert_eq!(names(&o), ["magic", "head", "tail"]);
        assert_eq!(o.next_field(0, true), Some(1));
        // Selecting widens: the field, then the one around it.
        o.follow(1);
        let a = o.to_select(None).unwrap();
        assert_eq!(o.span(a), Some(1..2));
        let head = o.to_select(Some(&(1..2))).unwrap();
        assert_eq!(o.span(head), Some(1..3));
        assert_eq!(
            o.to_select(Some(&(1..3))),
            Some(head),
            "the root is not selected"
        );
        assert_eq!(o.next_field(3, true), None);
        assert_eq!(o.next_field(3, false), Some(2));
    }

    #[test]
    fn what_is_open_lasts_through_an_edit() {
        let (mut o, mut doc) = outline();
        o.refresh(&doc);
        o.follow(1);
        doc.overwrite(3, &[9], crate::document::Kind::Typing, 3);
        assert!(o.refresh(&doc));
        assert_eq!(o.rows().len(), 5);
        assert_eq!(o.tree().unwrap().path(o.picked().unwrap()), "head.a");
        // An edit that breaks the signature leaves no format.
        doc.overwrite(0, &[0], crate::document::Kind::Typing, 0);
        o.refresh(&doc);
        assert!(o.tree().is_none());
        assert_eq!(o.why_none(), Some("No format fits this file"));
        assert!(o.rows().is_empty());
        assert_eq!(
            o.use_format("nope", &doc),
            Err("There is no format 'nope'".into())
        );
        // Named, it is read even so, and says why it stops.
        assert_eq!(o.use_format("pair", &doc), Ok("pair".into()));
        let tree = o.tree().unwrap();
        assert!(tree.problems().next().is_some());
    }
}
