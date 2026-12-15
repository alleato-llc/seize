//! What a parse produces: named fields over byte ranges, and the lookups
//! a frontend needs (the field at the cursor, the fields on screen).

use std::ops::Range;

/// One field, struct or array.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// The field's id, or `[3]` for an array's item.
    pub name: String,
    /// What it was read as: `u4le`, `str`, `b3`, a type's name, `u1[]`.
    pub ty: String,
    /// The bytes it covers: in the file, or for a field read from decoded
    /// bytes, in those. Empty for a value instance.
    pub range: Range<u64>,
    /// For a bit field, the bits it covers, counted from the start of the
    /// file (bit 0 is the first byte's first bit as the field reads them).
    pub bits: Option<Range<u64>>,
    pub value: Value,
    pub doc: Option<String>,
    /// Why it was not read, or not read whole, or failed its check.
    pub problem: Option<String>,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub depth: usize,
    /// For a field read from bytes a `process` decoded: the field that
    /// decoded them. Its `range` (and `bits`) count in those bytes, so it
    /// has no place of its own in the file; [`Tree::place`] gives the
    /// bytes it stands for.
    pub decoded: Option<usize>,
}

/// A field's value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Struct,
    Array(usize),
    Int(i128),
    Float(f64),
    Bool(bool),
    /// Text decoded from its bytes; `whole` is false when only the start
    /// was decoded.
    Str {
        text: String,
        whole: bool,
    },
    /// Raw bytes: `len` of them from `at` (none for a computed value), of
    /// which `head` are kept.
    Bytes {
        at: Option<u64>,
        len: u64,
        head: Vec<u8>,
    },
    Enum {
        value: i128,
        name: Option<String>,
    },
    /// A computed value of a kind with no field of its own, as text.
    Text(String),
    /// Nothing was read.
    Missing,
}

/// How many bytes of a bytes field [`Tree::show`] writes out.
pub const SHOWN: usize = 16;

/// A parsed file: its fields, root first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    /// The format's id.
    pub format: String,
    pub nodes: Vec<Node>,
    /// Why the parse ended early as a whole (a limit), if it did.
    pub stopped: Option<String>,
    /// Nodes with bytes, by where they start.
    order: Vec<usize>,
    /// For each place in `order`, the furthest end so far.
    reach: Vec<u64>,
}

impl Tree {
    pub(crate) fn new(format: String, nodes: Vec<Node>, stopped: Option<String>) -> Tree {
        let mut order: Vec<usize> = (0..nodes.len())
            .filter(|&i| !nodes[i].range.is_empty() && nodes[i].decoded.is_none())
            .collect();
        order.sort_by_key(|&i| (nodes[i].range.start, nodes[i].depth));
        let mut furthest = 0;
        let reach = order
            .iter()
            .map(|&i| {
                furthest = furthest.max(nodes[i].range.end);
                furthest
            })
            .collect();
        Tree {
            format,
            nodes,
            stopped,
            order,
            reach,
        }
    }

    pub fn root(&self) -> Option<&Node> {
        self.nodes.first()
    }

    /// The bytes of the file a node stands for: its own, or for a field
    /// read from decoded bytes, those of the field that decoded them.
    pub fn place(&self, index: usize) -> Range<u64> {
        let mut at = index;
        while let Some(owner) = self.nodes[at].decoded {
            at = owner;
        }
        self.nodes[at].range.clone()
    }

    /// Where a node is, as words: `4 bytes at 0x10`, `3 bits at 0x2.5`,
    /// `worked out, not read`, or for a field read from decoded bytes,
    /// `4 bytes at 0x10 of what chunk.data decoded`.
    pub fn place_text(&self, index: usize) -> String {
        let node = &self.nodes[index];
        let mut text = match &node.bits {
            Some(b) => {
                let n = b.end - b.start;
                let unit = if n == 1 { "bit" } else { "bits" };
                format!("{n} {unit} at {:#x}.{}", b.start / 8, b.start % 8)
            }
            None if node.range.is_empty() => return "worked out, not read".into(),
            None => {
                let n = node.range.end - node.range.start;
                let unit = if n == 1 { "byte" } else { "bytes" };
                format!("{n} {unit} at {:#x}", node.range.start)
            }
        };
        if let Some(owner) = node.decoded {
            text.push_str(&format!(" of what {} decoded", self.path(owner)));
        }
        text
    }

    /// Every node with bytes of the file in `range`, by where they start
    /// (fields read from decoded bytes are not among them).
    pub fn overlapping(&self, range: Range<u64>) -> impl Iterator<Item = usize> + '_ {
        let first = self.reach.partition_point(|&end| end <= range.start);
        self.order[first..]
            .iter()
            .copied()
            .take_while(move |&i| self.nodes[i].range.start < range.end)
            .filter(move |&i| self.nodes[i].range.end > range.start)
    }

    /// The fields with no fields inside them that have bytes in `range`:
    /// what to tint on the rows on screen.
    pub fn within(&self, range: Range<u64>) -> impl Iterator<Item = usize> + '_ {
        self.overlapping(range)
            .filter(|&i| self.nodes[i].children.is_empty())
    }

    /// The innermost field covering `offset`.
    pub fn at(&self, offset: u64) -> Option<usize> {
        self.overlapping(offset..offset.saturating_add(1))
            .max_by_key(|&i| {
                let n = &self.nodes[i];
                (n.depth, std::cmp::Reverse(n.range.end - n.range.start))
            })
    }

    /// Where a node is: `header.chunks[2].len`.
    pub fn path(&self, index: usize) -> String {
        let mut parts = Vec::new();
        let mut at = Some(index);
        while let Some(i) = at {
            let node = &self.nodes[i];
            if node.parent.is_some() {
                parts.push(node.name.as_str());
            }
            at = node.parent;
        }
        let mut out = String::new();
        for part in parts.iter().rev() {
            if !out.is_empty() && !part.starts_with('[') {
                out.push('.');
            }
            out.push_str(part);
        }
        out
    }

    /// The node at `path` (as [`Tree::path`] writes it); the root for "".
    pub fn find(&self, path: &str) -> Option<usize> {
        let mut at = 0;
        self.nodes.first()?;
        let mut rest = path;
        while !rest.is_empty() {
            rest = rest.strip_prefix('.').unwrap_or(rest);
            let (part, tail) = if let Some(after) = rest.strip_prefix('[') {
                let close = after.find(']')?;
                (&rest[..close + 2], &after[close + 1..])
            } else {
                let end = rest.find(['.', '[']).unwrap_or(rest.len());
                (&rest[..end], &rest[end..])
            };
            at = *self.nodes[at]
                .children
                .iter()
                .find(|&&c| self.nodes[c].name == part)?;
            rest = tail;
        }
        Some(at)
    }

    /// Every node with a problem.
    pub fn problems(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.nodes.len()).filter(|&i| self.nodes[i].problem.is_some())
    }

    /// A node's value as one line.
    pub fn show(&self, index: usize) -> String {
        show_value(&self.nodes[index].value)
    }
}

/// A value as one line.
pub fn show_value(value: &Value) -> String {
    match value {
        Value::Struct | Value::Missing => String::new(),
        Value::Array(1) => "1 item".into(),
        Value::Array(n) => format!("{n} items"),
        Value::Int(n) if (0..10).contains(n) => n.to_string(),
        Value::Int(n) if *n < 0 => n.to_string(),
        Value::Int(n) => format!("{n} (0x{n:x})"),
        Value::Float(f) => f.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Str { text, whole } => {
            let quoted = format!("{text:?}");
            if *whole {
                quoted
            } else {
                format!("{}…", &quoted[..quoted.len() - 1])
            }
        }
        Value::Bytes { len, head, .. } => {
            let hex: Vec<String> = head
                .iter()
                .take(SHOWN)
                .map(|b| format!("{b:02x}"))
                .collect();
            let more = if *len as usize > SHOWN { " …" } else { "" };
            let unit = if *len == 1 { "byte" } else { "bytes" };
            format!("{}{more} ({len} {unit})", hex.join(" "))
        }
        Value::Enum {
            value,
            name: Some(name),
        } => format!("{name} ({value})"),
        Value::Enum { value, name: None } => format!("{value} (not in the enum)"),
        Value::Text(text) => text.clone(),
    }
}
