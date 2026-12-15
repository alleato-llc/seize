//! A file's structure, from a Kaitai Struct format (`.ksy`): named fields
//! over its bytes.
//!
//! - [`ksy`]: a `.ksy` read and checked into a [`Spec`].
//! - [`kexpr`]: Kaitai's expression language.
//! - [`parse`](mod@parse): a [`Spec`] walked over a [`Buffer`] into a [`Tree`],
//!   within [`Limits`].
//! - [`tree`]: the fields, and the field at an offset or on screen.
//! - [`formats`]: the formats built in and your own, by id.
//! - [`outline`]: a document's fields as the window and terminal list them.
//!
//! seize interprets the `.ksy` itself rather than compiling it. What it
//! does not handle yet (`sizeof<>`, processors written for compiled
//! parsers) is reported on the field it affects, and the rest of the file
//! is still read. `tests/kaitai` runs Kaitai's own tests against it.

pub mod formats;
pub mod kexpr;
pub mod ksy;
pub mod outline;
pub mod parse;
pub mod tree;

pub use formats::{Formats, Source};
pub use ksy::{load, KsyError, Spec};
pub use outline::{Outline, Row, PAUSE, QUICK_FIELDS};
pub use parse::{parse, parse_and_eval, parse_with, Limits};

pub use tree::{Node, Tree, Value};

use ksy::{Repeat, TypeRef, TypeSpec};

use crate::Buffer;

/// The bytes a file in `spec`'s format starts with: the `contents` of its
/// first field, following a first field of a type of its own inwards.
pub fn signature(spec: &Spec) -> Option<&[u8]> {
    let mut t: &TypeSpec = &spec.root;
    let mut path: Vec<&TypeSpec> = vec![t];
    for _ in 0..8 {
        let first = t.seq.first()?;
        // A repeat until the end or until a condition has its first item
        // first; one of a count might have none.
        if first.cond.is_some() || matches!(first.repeat, Repeat::Expr(_)) {
            return None;
        }
        if let Some(contents) = &first.contents {
            return Some(contents);
        }
        let TypeRef::User { name, .. } = &first.ty else {
            return None;
        };
        // The type as seen from here: this type's own, then outwards.
        let parts: Vec<&str> = name.split("::").collect();
        let found = path.iter().rev().find_map(|scope| {
            let mut t = *scope;
            for part in &parts {
                t = t.get_type(part)?;
            }
            Some(t)
        })?;
        t = found;
        path.push(t);
    }
    None
}

/// The format among `specs` that `buffer` is in: the one with the longest
/// [`signature`] the file starts with; failing that, one without a
/// signature whose extensions include `extension`.
pub fn detect<'s>(specs: &'s [Spec], buffer: &Buffer, extension: Option<&str>) -> Option<&'s Spec> {
    let longest = specs
        .iter()
        .filter_map(|s| signature(s).map(<[u8]>::len))
        .max()
        .unwrap_or(0);
    let head = buffer.slice(0..longest as u64);
    let by_signature = specs
        .iter()
        .filter_map(|s| signature(s).map(|sig| (s, sig)))
        .filter(|(_, sig)| !sig.is_empty() && head.starts_with(sig))
        .max_by_key(|(_, sig)| sig.len())
        .map(|(s, _)| s);
    if by_signature.is_some() {
        return by_signature;
    }
    let extension = extension?.to_lowercase();
    specs
        .iter()
        .find(|s| signature(s).is_none() && s.extensions.contains(&extension))
}

/// The id an import names: the last part of its path
/// (`/common/vlq_base128_le` is `vlq_base128_le`).
pub fn import_id(import: &str) -> &str {
    import.rsplit('/').next().unwrap_or(import)
}

/// The formats `spec` imports, and theirs in turn, found among `among` by
/// id; and the imports not found.
pub fn imports<'s>(spec: &Spec, among: &'s [Spec]) -> (Vec<&'s Spec>, Vec<String>) {
    let mut found: Vec<&'s Spec> = Vec::new();
    let mut missing = Vec::new();
    let mut wanted: Vec<String> = spec.imports.clone();
    while let Some(import) = wanted.pop() {
        let id = import_id(&import);
        if id == spec.id || found.iter().any(|s| s.id == id) || missing.contains(&import) {
            continue;
        }
        match among.iter().find(|s| s.id == id) {
            Some(s) => {
                found.push(s);
                wanted.extend(s.imports.iter().cloned());
            }
            None => missing.push(import),
        }
    }
    (found, missing)
}
