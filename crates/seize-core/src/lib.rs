//! seize's core: everything a hex editor decides, with no window and no
//! terminal.
//!
//! - [`buffer`]: the bytes, a piece table over the mapped file.
//! - [`document`]: a buffer, its file, undo and redo, atomic saves.
//! - [`editor`]: a cursor, a selection and what keys do to a document.
//! - [`search`]: hex (with `??`), text and UTF-16 needles, found in windows.
//! - [`inspect`]: what the bytes at the cursor read as.
//! - [`expr`]: offsets as arithmetic, for Go to.
//! - [`copy`]: bytes written as hex, array literals, base64 or text.
//! - [`dump`]: rows of hex and characters, and byte classes for colour.
//! - [`magic`]: the file's kind from its signature.
//! - [`diff`]: where two files differ.
//! - [`viewport`]: which rows are on screen, kept round the cursor.
//! - [`structure`]: a file's fields, from a Kaitai Struct `.ksy` format.

// The one `unsafe` is mapping the file, in `buffer`.
#![deny(unsafe_code)]

pub mod buffer;
pub mod copy;
pub mod diff;
pub mod document;
pub mod dump;
pub mod editor;
pub mod expr;
pub mod inspect;
pub mod magic;
pub mod search;
pub mod structure;
pub mod viewport;

pub use buffer::Buffer;
pub use document::Document;
pub use editor::{Editor, Mode, Pane, Refusal};
