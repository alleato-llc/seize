//! The piece table against a plain `Vec` under random edits and undo, and
//! documents saved to and opened from real files.

use proptest::prelude::*;
use seize_core::document::Kind;
use seize_core::{Buffer, Document};

#[derive(Clone, Debug)]
enum Op {
    Insert(u64, Vec<u8>),
    Delete(u64, u64),
    Overwrite(u64, Vec<u8>),
    Undo,
    Redo,
}

fn op() -> impl Strategy<Value = Op> {
    let bytes = proptest::collection::vec(any::<u8>(), 1..8);
    prop_oneof![
        (0u64..80, bytes.clone()).prop_map(|(a, b)| Op::Insert(a, b)),
        (0u64..80, 0u64..20).prop_map(|(a, n)| Op::Delete(a, n)),
        (0u64..80, bytes).prop_map(|(a, b)| Op::Overwrite(a, b)),
        Just(Op::Undo),
        Just(Op::Redo),
    ]
}

/// What an edit does to a plain vector.
fn model(v: &mut Vec<u8>, op: &Op) {
    match op {
        Op::Insert(at, b) => {
            let at = (*at as usize).min(v.len());
            v.splice(at..at, b.iter().copied());
        }
        Op::Delete(at, n) => {
            let end = ((at + n) as usize).min(v.len());
            let at = (*at as usize).min(end);
            v.drain(at..end);
        }
        Op::Overwrite(at, b) => {
            let at = (*at as usize).min(v.len());
            let end = (at + b.len()).min(v.len());
            v.splice(at..end, b.iter().copied());
        }
        Op::Undo | Op::Redo => unreachable!(),
    }
}

proptest! {
    #[test]
    fn the_piece_table_agrees_with_a_vec(
        start in proptest::collection::vec(any::<u8>(), 0..64),
        ops in proptest::collection::vec(op(), 0..60),
    ) {
        let mut doc = Document::from_bytes(start.clone());
        // Every version so far, and which is showing.
        let mut versions = vec![start];
        let mut now = 0usize;
        for op in &ops {
            match op {
                Op::Undo => {
                    if doc.undo().is_some() { now -= 1; }
                }
                Op::Redo => {
                    if doc.redo().is_some() { now += 1; }
                }
                edit => {
                    let mut v = versions[now].clone();
                    model(&mut v, edit);
                    let before = doc.len();
                    match edit {
                        Op::Insert(at, b) => doc.insert(*at, b, Kind::Other, 0),
                        Op::Delete(at, n) => doc.delete(*at..at + n, Kind::Other, 0),
                        Op::Overwrite(at, b) => doc.overwrite(*at, b, Kind::Other, 0),
                        _ => unreachable!(),
                    }
                    // An edit that changed nothing is no step.
                    let nothing = matches!(edit, Op::Delete(at, n) if *n == 0 || *at >= before);
                    if !nothing {
                        versions.truncate(now + 1);
                        versions.push(v);
                        now += 1;
                    }
                }
            }
            let b = doc.buffer();
            prop_assert_eq!(&b.slice(0..b.len()), &versions[now]);
            // Reading in pieces agrees with reading whole.
            let mid = b.len() / 2;
            let mut joined = b.slice(0..mid);
            joined.extend(b.chunks(mid..b.len()).flatten());
            prop_assert_eq!(&joined, &versions[now]);
        }
    }
}

#[test]
fn saving_writes_the_edits_and_keeps_undo() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    std::fs::write(&path, b"hello world").unwrap();

    let mut doc = Document::open(&path).unwrap();
    assert!(!doc.is_dirty());
    doc.overwrite(0, b"J", Kind::Other, 0);
    doc.insert(11, b"!", Kind::Other, 0);
    assert!(doc.is_dirty());
    doc.save().unwrap();
    assert!(!doc.is_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), b"Jello world!");

    // The open buffer still reads the old file's mapping, so undo works.
    doc.undo();
    assert!(doc.is_dirty());
    assert_eq!(doc.buffer().slice(0..20), b"Jello world");
    doc.redo();
    assert!(!doc.is_dirty());
    // No temporary is left behind.
    let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
    assert_eq!(names.len(), 1);
}

#[cfg(unix)]
#[test]
fn saving_keeps_the_files_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run.sh");
    std::fs::write(&path, b"#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut doc = Document::open(&path).unwrap();
    doc.insert(10, b"true\n", Kind::Other, 0);
    doc.save().unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o755);
}

#[test]
fn new_documents_are_untitled_until_saved_as() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = Document::new();
    assert_eq!(doc.name(), "Untitled");
    assert!(!doc.is_dirty());
    doc.insert(0, b"x", Kind::Typing, 0);
    assert!(doc.is_dirty());
    assert!(doc.save().is_err());
    let path = dir.path().join("new.bin");
    doc.save_as(&path).unwrap();
    assert_eq!(doc.name(), "new.bin");
    assert_eq!(std::fs::read(&path).unwrap(), b"x");
}

#[test]
fn empty_files_and_folders() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty");
    std::fs::write(&empty, b"").unwrap();
    assert!(Buffer::open(&empty).unwrap().is_empty());
    assert!(Document::open(dir.path()).is_err());
    assert!(Document::open(&dir.path().join("missing")).is_err());
}

#[test]
fn undo_is_bounded() {
    let mut doc = Document::from_bytes(vec![0; 4]);
    for i in 0..seize_core::document::UNDO_LIMIT + 10 {
        doc.overwrite(0, &[i as u8], Kind::Other, 0);
    }
    let mut undone = 0;
    while doc.undo().is_some() {
        undone += 1;
    }
    assert_eq!(undone, seize_core::document::UNDO_LIMIT);
}

#[test]
fn every_change_to_the_bytes_counts_even_joined_typing() {
    use seize_core::document::Kind;
    let mut doc = seize_core::Document::from_bytes(vec![0; 4]);
    assert_eq!(doc.changes(), 0);
    doc.set_byte(0, 0x10, Kind::Typing, 0, 0);
    doc.amend_byte(0, 0x1b, Kind::Typing, 0, 1);
    doc.set_byte(1, 0x20, Kind::Typing, 1, 1);
    assert_eq!(doc.changes(), 3, "one undo step, three changes");
    doc.undo();
    assert_eq!(doc.changes(), 4);
    doc.redo();
    assert_eq!(doc.changes(), 5);
    doc.undo();
    doc.undo();
    assert_eq!(doc.changes(), 6, "nothing left to undo changes nothing");
}
