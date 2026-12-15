//! A document's structure as the window and the terminal show it: its
//! fields read again when the bytes change, listed as rows, some open, one
//! picked; the field at the cursor, and the next and previous field.
//!
//! Which fields are open and which is picked are kept by path
//! (`chunks[2].len`), so they last when the document is read again after an
//! edit.

use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

use super::formats::Formats;
use super::parse::Limits;
use super::tree::Tree;
use crate::Document;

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

    /// Read `doc` again if its bytes changed since it was last read.
    /// Returns whether it was read.
    pub fn refresh(&mut self, doc: &Document) -> bool {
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
            let node = &tree.nodes[index];
            let covered = selected == Some(&node.range) || node.range.is_empty();
            match node.parent {
                Some(parent) if covered && parent != 0 => index = parent,
                _ => break,
            }
        }
        if tree.nodes[index].range.is_empty() {
            return None;
        }
        self.pick(index);
        Some(index)
    }

    /// The bytes a field covers.
    pub fn span(&self, index: usize) -> Option<Range<u64>> {
        Some(self.tree.as_ref()?.nodes.get(index)?.range.clone())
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
        let dir = std::env::temp_dir().join(format!("seize-outline-{}", std::process::id()));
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
