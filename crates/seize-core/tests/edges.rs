//! The core at its edges: empty inputs, the ends of the file, the ends of
//! the number ranges, and saves that cannot happen.

use seize_core::copy::{render, Style};
use seize_core::diff::diff;
use seize_core::document::Kind;
use seize_core::editor::Refusal;
use seize_core::expr::{evaluate, Context, ExprError};
use seize_core::inspect::{inspect, Endian, Reading};
use seize_core::search::{
    find, find_all, find_backward, find_forward, matches_over, Direction, Needle,
};
use seize_core::{Buffer, Document, Editor, Mode, Pane};

fn buffer(bytes: &[u8]) -> Buffer {
    Buffer::from_bytes(bytes.to_vec())
}

fn value(readings: &[Reading], name: &str) -> Option<String> {
    readings
        .iter()
        .find(|r| r.name == name)
        .unwrap()
        .value
        .clone()
}

// Search.

#[test]
fn searching_an_empty_buffer_finds_nothing() {
    let b = buffer(b"");
    let n = Needle::text("a", false).unwrap();
    assert_eq!(find_forward(&b, &n, 0), None);
    assert_eq!(find_backward(&b, &n, 0), None);
    assert_eq!(find(&b, &n, 0, Direction::Forward), None);
    assert_eq!(find(&b, &n, 0, Direction::Backward), None);
    assert_eq!(find_all(&b, &n, 0..0, 10), (vec![], false));
    assert!(matches_over(&b, &n, 0..100).is_empty());
}

#[test]
fn a_needle_longer_than_the_buffer_finds_nothing() {
    let b = buffer(b"abc");
    let n = Needle::text("abcd", false).unwrap();
    assert_eq!(find(&b, &n, 0, Direction::Forward), None);
    assert_eq!(find(&b, &n, 3, Direction::Backward), None);
    assert_eq!(find_all(&b, &n, 0..3, 10), (vec![], false));
}

#[test]
fn matches_at_the_very_ends() {
    let b = buffer(b"ab....ab");
    let n = Needle::text("ab", false).unwrap();
    assert_eq!(find_forward(&b, &n, 0), Some(0));
    assert_eq!(find_forward(&b, &n, 1), Some(6));
    assert_eq!(find_forward(&b, &n, 7), None);
    assert_eq!(find_forward(&b, &n, 100), None);
    assert_eq!(find_backward(&b, &n, 8), Some(6));
    assert_eq!(find_backward(&b, &n, 6), Some(0));
    assert_eq!(find_backward(&b, &n, 0), None);
    // From past the end, backwards, is from the end.
    assert_eq!(find_backward(&b, &n, 100), Some(6));
    // A wildcard search reaches the ends too.
    let w = Needle::hex("61 ??").unwrap();
    assert_eq!(find_all(&b, &w, 0..8, 10).0, [0, 6]);
    assert_eq!(matches_over(&b, &n, 7..8), vec![6..8]);
}

#[test]
fn a_single_match_is_found_from_anywhere_and_does_not_wrap_onto_itself() {
    let b = buffer(b"..x..");
    let n = Needle::text("x", false).unwrap();
    let f = find(&b, &n, 2, Direction::Forward).unwrap();
    assert_eq!((f.at, f.wrapped), (2, false));
    let f = find(&b, &n, 3, Direction::Forward).unwrap();
    assert_eq!((f.at, f.wrapped), (2, true));
    let f = find(&b, &n, 2, Direction::Backward).unwrap();
    assert_eq!((f.at, f.wrapped), (2, true));
}

#[test]
fn find_all_says_when_it_stopped_at_the_limit() {
    let b = buffer(b"aaaa");
    let n = Needle::text("a", false).unwrap();
    assert_eq!(find_all(&b, &n, 0..4, 4), (vec![0, 1, 2, 3], false));
    assert_eq!(find_all(&b, &n, 0..4, 3), (vec![0, 1, 2], true));
    assert_eq!(find_all(&b, &n, 0..4, 0), (vec![], true));
    // Only within the range asked for.
    assert_eq!(find_all(&b, &n, 1..3, 10).0, [1, 2]);
}

#[test]
fn case_folding_is_ascii_only_and_never_for_hex() {
    let b = buffer("Ärger".as_bytes());
    assert!(find_forward(&b, &Needle::text("ärger", true).unwrap(), 0).is_none());
    assert!(find_forward(&b, &Needle::text("RGER", true).unwrap(), 0).is_some());
    let hex = Needle::hex("72").unwrap();
    assert_eq!(find_forward(&buffer(b"R"), &hex, 0), None);
}

// Expressions.

#[test]
fn expressions_at_the_ends_of_their_range() {
    let at = |s: &str| {
        evaluate(
            s,
            Context {
                here: 0,
                end: u64::MAX,
            },
        )
    };
    assert_eq!(at("end"), Ok(u64::MAX));
    assert_eq!(at("end + 1"), Err(ExprError::TooLarge));
    assert_eq!(at("0"), Ok(0));
    assert_eq!(at("0 - 1"), Err(ExprError::Negative(-1)));
    assert_eq!(at("1 % 0"), Err(ExprError::DivideByZero));
    assert_eq!(at("7 % 4"), Ok(3));
    assert_eq!(at("1 << 63"), Ok(1 << 63));
    assert_eq!(at("1 << 64"), Err(ExprError::TooLarge));
    assert_eq!(at("1 << -1"), Err(ExprError::TooLarge));
    assert_eq!(at("1 >> 200"), Err(ExprError::TooLarge));
    assert_eq!(
        at("0xffffffffffffffff * 0xffffffffffffffff"),
        Err(ExprError::TooLarge)
    );
    // A leading sign is from the cursor (here 0); two minuses cancel.
    assert_eq!(at("--5"), Ok(5));
    assert_eq!(at("0x"), Err(ExprError::BadNumber("0x".into())));
    assert_eq!(at("k"), Err(ExprError::Unexpected("k".into())));
    assert_eq!(at("   "), Err(ExprError::Empty));
    assert_eq!(at(")"), Err(ExprError::Unexpected(")".into())));
    assert_eq!(at("(1))"), Err(ExprError::Unexpected(")".into())));
    assert_eq!(at("()"), Err(ExprError::Unexpected(")".into())));
}

// The inspector.

#[test]
fn the_inspector_with_nothing_to_read() {
    for reading in inspect(&[], Endian::Little) {
        assert_eq!(reading.value, None, "{}", reading.name);
    }
}

#[test]
fn the_inspector_at_the_ends_of_the_types() {
    let r = inspect(&i64::MIN.to_le_bytes(), Endian::Little);
    assert_eq!(value(&r, "i64").unwrap(), i64::MIN.to_string());
    assert_eq!(value(&r, "u64").unwrap(), (1u64 << 63).to_string());
    let r = inspect(&[0xff; 8], Endian::Little);
    assert_eq!(value(&r, "u64").unwrap(), u64::MAX.to_string());
    assert_eq!(value(&r, "i64").unwrap(), "-1");
    assert_eq!(value(&r, "f64").unwrap(), "NaN");
    let r = inspect(&f32::INFINITY.to_be_bytes(), Endian::Big);
    assert_eq!(value(&r, "f32").unwrap(), "inf");
    // Exactly enough bytes for a type, and one short.
    assert!(value(&inspect(&[0; 4], Endian::Little), "u32").is_some());
    assert!(value(&inspect(&[0; 3], Endian::Little), "u32").is_none());
    assert!(value(&inspect(&[0; 16], Endian::Little), "GUID").is_some());
    assert!(value(&inspect(&[0; 15], Endian::Little), "GUID").is_none());
    // A UTF-8 sequence cut short, and an overlong one.
    assert!(value(&inspect(&[0xe2, 0x82], Endian::Little), "UTF-8").is_none());
    assert!(value(&inspect(&[0xc0, 0x80], Endian::Little), "UTF-8").is_none());
}

#[test]
fn leb128_at_sixty_four_bits() {
    use seize_core::inspect::{sleb128, uleb128};
    let max = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];
    assert_eq!(uleb128(&max), Some((u64::MAX, 10)));
    let over = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02];
    assert_eq!(uleb128(&over), None);
    assert_eq!(uleb128(&[]), None);
    let min = [0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x7f];
    assert_eq!(sleb128(&min), Some((i64::MIN, 10)));
    assert_eq!(sleb128(&[0x80; 11]), None);
}

// Copying, diffing.

#[test]
fn copying_nothing() {
    for style in Style::ALL {
        let out = render(&[], style);
        let expected = match style {
            Style::C => "{}",
            Style::Rust => "[]",
            Style::Python => "b\"\"",
            _ => "",
        };
        assert_eq!(out, expected, "{style}");
    }
}

#[test]
fn copying_exactly_a_line_of_array_stays_on_one() {
    let twelve = [0u8; 12];
    assert!(!render(&twelve, Style::Rust).contains('\n'));
    assert!(render(&[0u8; 13], Style::Rust).contains('\n'));
}

#[test]
fn diffing_empty_files() {
    let empty = buffer(b"");
    assert!(diff(&empty, &empty, 10).same());
    let d = diff(&empty, &buffer(b"abc"), 10);
    assert_eq!(d.runs.len(), 1);
    assert_eq!(d.runs[0], 0..3);
    assert_eq!(d.bytes, 3);
    let d = diff(&buffer(b"abc"), &empty, 10);
    assert_eq!(d.runs.len(), 1);
    assert_eq!(d.runs[0], 0..3);
    // No room for even one run.
    let d = diff(&buffer(b"a"), &buffer(b"b"), 0);
    assert!(d.runs.is_empty() && d.more);
}

// The editor at the ends of the file.

fn editor(bytes: &[u8]) -> Editor {
    Editor::new(Document::from_bytes(bytes.to_vec()))
}

fn all(e: &Editor) -> Vec<u8> {
    e.doc().buffer().slice(0..e.doc().len())
}

#[test]
fn an_empty_document() {
    let mut e = editor(b"");
    e.select_all();
    assert_eq!(e.selection(), None);
    assert_eq!(e.target(), None);
    assert_eq!(e.copy(Style::Hex), Err(Refusal::NoSelection));
    assert!(!e.undo());
    assert!(!e.redo());
    e.move_by(5, false);
    assert_eq!(e.cursor(), 0);
    e.set_mode(Mode::Insert);
    e.backspace();
    assert_eq!(e.delete(), Ok(()));
    assert!(e.doc().is_empty());
    assert!(!e.doc().can_undo(), "nothing happened, so nothing to undo");
    assert_eq!(e.go_to("0", false), Ok(0));
    assert_eq!(e.go_to("1", false), Err(Refusal::PastEnd(1, 0)));
}

#[test]
fn movement_stops_at_both_ends() {
    let mut e = editor(&[0; 10]);
    e.move_by(-1, false);
    assert_eq!(e.cursor(), 0);
    e.move_by(i64::MIN, false);
    assert_eq!(e.cursor(), 0);
    e.move_by(i64::MAX, false);
    assert_eq!(e.cursor(), 10, "one past the last byte, to append");
    e.move_rows(i64::MAX, false);
    assert_eq!(e.cursor(), 10);
    e.move_rows(i64::MIN, false);
    assert_eq!(e.cursor(), 0);
    e.move_to(u64::MAX, false);
    assert_eq!(e.cursor(), 10);
    // A selection reaching past the end covers only bytes.
    e.move_to(8, false);
    e.move_to(10, true);
    assert_eq!(e.selection(), Some(8..10));
}

#[test]
fn widths_other_than_the_offered_ones_are_ignored() {
    let mut e = editor(&[0; 10]);
    for bad in [0, 1, 7, 17, 64] {
        e.set_width(bad);
        assert_eq!(e.width(), 16);
    }
    e.set_width(32);
    assert_eq!(e.width(), 32);
}

#[test]
fn insert_mode_at_both_ends() {
    let mut e = editor(b"bc");
    e.set_mode(Mode::Insert);
    e.backspace();
    assert_eq!(all(&e), b"bc", "backspace at the start does nothing");
    e.set_pane(Pane::Text);
    e.type_char('a');
    assert_eq!(all(&e), b"abc");
    e.move_to(u64::MAX, false);
    e.delete().unwrap();
    assert_eq!(all(&e), b"abc", "delete at the end does nothing");
    e.type_char('d');
    assert_eq!(all(&e), b"abcd");
    // Control characters are not typed.
    assert!(!e.type_char('\n'));
    assert_eq!(all(&e), b"abcd");
}

#[test]
fn a_half_typed_byte_then_moving_keeps_it() {
    let mut e = editor(&[0x12, 0x34]);
    e.type_char('f');
    e.move_by(1, false);
    assert_eq!(all(&e), [0xf2, 0x34]);
    assert!(!e.half_typed());
    // Typing text after a half byte goes after it.
    let mut e = editor(&[0x00, 0x00]);
    e.type_char('4');
    e.set_pane(Pane::Text);
    assert!(!e.half_typed(), "switching column ends the byte");
}

#[test]
fn pasting_and_filling_at_the_ends() {
    let mut e = editor(b"ab");
    assert!(matches!(e.paste(""), Err(Refusal::BadPaste(_))));
    assert!(matches!(e.paste("  ,  "), Err(Refusal::BadPaste(_))));
    assert!(matches!(e.paste("4"), Err(Refusal::BadPaste(_))));
    // Overwriting past the end grows the file.
    e.move_to(1, false);
    e.paste("41 42 43").unwrap();
    assert_eq!(all(&e), b"aABC");
    // Undo after a refused paste takes back the last real edit.
    assert!(e.undo());
    assert_eq!(all(&e), b"ab");
    e.select_all();
    e.fill(0xff).unwrap();
    assert_eq!(all(&e), [0xff, 0xff]);
    e.insert_bytes(0, 0);
    assert_eq!(all(&e), [0xff, 0xff], "inserting none is nothing");
}

#[test]
fn undo_after_a_new_edit_cannot_redo() {
    let mut e = editor(b"a");
    e.set_pane(Pane::Text);
    e.type_char('b');
    e.undo();
    e.type_char('c');
    assert!(!e.redo());
    assert_eq!(all(&e), b"c");
}

// Saving that cannot happen.

#[cfg(unix)]
#[test]
fn a_failed_save_keeps_the_file_and_the_changes() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    std::fs::write(&path, b"old").unwrap();
    let mut doc = Document::open(&path).unwrap();
    doc.overwrite(0, b"new", Kind::Other, 0);
    // The folder cannot be written: no temporary, so no save.
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
    let result = doc.save();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(result.is_err());
    assert!(doc.is_dirty(), "still unsaved");
    assert_eq!(std::fs::read(&path).unwrap(), b"old");
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "no temporary left"
    );
}

#[test]
fn saving_into_a_folder_that_does_not_exist_fails_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = Document::from_bytes(b"x".to_vec());
    let path = dir.path().join("missing").join("a.bin");
    assert!(doc.save_as(&path).is_err());
    assert_eq!(doc.path(), None, "not saved anywhere");
    assert!(doc.is_dirty());
}

#[test]
fn an_empty_document_saves_an_empty_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("empty");
    let mut doc = Document::new();
    doc.save_as(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"");
    // And it opens again.
    assert!(Document::open(&path).unwrap().is_empty());
}

// Selections against the sizes of types, and against what can be copied.

fn reading(e: &Editor, name: &str) -> Reading {
    e.inspect().into_iter().find(|r| r.name == name).unwrap()
}

#[test]
fn the_inspector_reads_from_where_a_selection_starts() {
    let mut e = editor(&[1, 0, 0, 0, 2, 0, 0, 0]);
    // Selected forwards: the cursor ends on the last byte, but the value
    // selected starts at the first.
    e.move_to(0, false);
    e.move_by(3, true);
    assert_eq!(e.cursor(), 3);
    assert_eq!(e.inspect_at(), 0);
    assert_eq!(reading(&e, "u32").value.as_deref(), Some("1"));
    // Backwards, the same bytes read the same.
    e.move_to(3, false);
    e.move_by(-3, true);
    assert_eq!(reading(&e, "u32").value.as_deref(), Some("1"));
    // No selection: at the cursor.
    e.move_to(4, false);
    assert_eq!(reading(&e, "u32").value.as_deref(), Some("2"));
}

#[test]
fn readings_wider_than_the_selection_are_marked() {
    let mut e = editor(&[0; 32]);
    e.select(0..4);
    for (name, beyond) in [
        ("u8", false),
        ("u16", false),
        ("u32", false),
        ("f32", false),
        ("u64", true),
        ("f64", true),
        ("Unix time (i64)", true),
        ("GUID", true),
    ] {
        assert_eq!(
            reading(&e, name).beyond,
            beyond,
            "{name} in 4 selected bytes"
        );
    }
    // One byte: only the one-byte readings are inside it.
    e.select(0..1);
    assert!(!reading(&e, "u8").beyond);
    assert!(reading(&e, "u16").beyond);
    // Without a selection nothing is "beyond": there is nothing to exceed.
    e.move_to(0, false);
    assert!(e.inspect().iter().all(|r| !r.beyond));
    // A reading with no value reads nothing, so is never beyond.
    let mut short = editor(&[0, 0]);
    short.select(0..1);
    let u32 = reading(&short, "u32");
    assert_eq!((u32.value, u32.size, u32.beyond), (None, 0, false));
}

#[test]
fn variable_length_readings_measure_what_they_read() {
    let mut e = editor(&[0xe5, 0x8e, 0x26, 0x00]);
    e.select(0..2);
    let leb = reading(&e, "ULEB128");
    assert_eq!(
        (leb.size, leb.beyond),
        (3, true),
        "the LEB runs one byte past"
    );
    e.select(0..3);
    assert!(!reading(&e, "ULEB128").beyond);
    let mut text = editor("é".as_bytes());
    text.select(0..1);
    let utf8 = reading(&text, "UTF-8");
    assert_eq!((utf8.size, utf8.beyond), (2, true));
}

#[test]
fn copying_more_than_the_clipboard_takes_is_refused_and_cut_removes_nothing() {
    use seize_core::copy::CLIPBOARD_LIMIT;
    let mut e = editor(&vec![0u8; CLIPBOARD_LIMIT as usize + 1]);
    e.select(0..CLIPBOARD_LIMIT);
    assert!(e.copy(Style::Hex).is_ok(), "exactly the limit copies");
    e.select_all();
    let too_much = Refusal::TooLarge(CLIPBOARD_LIMIT + 1, CLIPBOARD_LIMIT);
    assert_eq!(e.copy(Style::C), Err(too_much.clone()));
    e.set_mode(Mode::Insert);
    assert_eq!(e.cut(Style::Hex), Err(too_much));
    assert_eq!(e.doc().len(), CLIPBOARD_LIMIT + 1, "nothing was cut");
    assert!(!e.doc().can_undo());
}

// Structure: .ksy files refused with a reason, and parses at their limits.

mod structure {
    use seize_core::structure::{load, parse, parse_with, Limits, Tree, Value};
    use seize_core::Buffer;

    fn refused(ksy: &str) -> String {
        load(ksy).expect_err("should be refused").to_string()
    }

    fn tree(ksy: &str, bytes: &[u8]) -> Tree {
        let spec = load(ksy).unwrap_or_else(|e| panic!("{e}"));
        parse(&spec, &Buffer::from_bytes(bytes.to_vec()))
    }

    fn one(fields: &str) -> String {
        format!("meta: {{id: t, endian: le}}\nseq:\n{fields}")
    }

    fn value(t: &Tree, path: &str) -> Value {
        t.nodes[t.find(path).unwrap_or_else(|| panic!("no {path}"))]
            .value
            .clone()
    }

    fn problem(t: &Tree, path: &str) -> String {
        let node = &t.nodes[t.find(path).unwrap_or_else(|| panic!("no {path}"))];
        node.problem.clone().unwrap_or_default()
    }

    #[test]
    fn ksy_files_that_are_refused() {
        let cases = [
            ("", "the file is empty"),
            ("[1, 2]", "a .ksy is a map of keys"),
            ("meta: {id: x\n", "not YAML"),
            ("seq: []", "meta: a format needs meta with an id"),
            ("meta: {id: Bad}", "meta.id: 'Bad' is not an id"),
            ("meta: {id: x}\nfrobnicate: 1", "frobnicate: is not a key"),
            (
                &one("  - {id: a, type: u3}"),
                "seq[0].type: 'u3' is not a size",
            ),
            (
                &one("  - {id: a, type: b0}"),
                "seq[0].type: 'b0' is not a size",
            ),
            (
                &one("  - {id: a, type: u4, size: 4}"),
                "seq[0]: a number has its own size",
            ),
            (
                &one("  - {id: a, size: 2, size-eos: true}"),
                "cannot both be given",
            ),
            (
                &one("  - {id: a, type: str, encoding: ASCII}"),
                "a str needs size",
            ),
            (&one("  - {id: a}"), "raw bytes need size"),
            (
                &one("  - {id: a, type: u1, contents: [1]}"),
                "contents cannot have a type",
            ),
            (
                &one("  - {id: a, size: 1, terminator: 256}"),
                "256 is not a byte",
            ),
            (&one("  - {id: a, contents: [-1]}"), "-1 is not a byte"),
            (
                &one("  - {id: a, type: u1, repeat: forever}"),
                "'forever' is not expr, eos or until",
            ),
            (
                &one("  - {id: a, type: u1, repeat: expr}"),
                "repeat: expr needs repeat-expr",
            ),
            (
                &one("  - {id: a, size: 'len +'}"),
                "seq[0].size: 'len +': the expression ends too soon",
            ),
            (&one("  - {id: a, process: zlib}"), "raw bytes need size"),
            (&one("  - {id: a, size-eos: yes}"), "expected true or false"),
            (
                "meta: {id: x, endian: middle}",
                "meta.endian: 'middle' is not le or be",
            ),
            (
                "meta: {id: x}\nenums: {e: {one: a}}",
                "enums.e: 'one' is not a number",
            ),
        ];
        for (ksy, expected) in cases {
            let message = refused(ksy);
            assert!(
                message.contains(expected),
                "{ksy:?}: {message:?} lacks {expected:?}"
            );
        }
    }

    #[test]
    fn an_empty_file_reads_nothing_and_says_why() {
        let t = tree(&one("  - {id: a, type: u2}"), b"");
        assert_eq!(problem(&t, "a"), "needs 2 bytes, but only 0 left");
        assert_eq!(t.nodes[t.find("a").unwrap()].range, 0..0);
        // A format of no fields reads an empty file whole.
        let t = tree("meta: {id: t}", b"");
        assert_eq!(t.nodes.len(), 1);
        assert_eq!(t.problems().count(), 0);
    }

    #[test]
    fn a_file_that_ends_on_its_last_field_has_no_problems() {
        let t = tree(
            &one("  - {id: a, type: u4}\n  - {id: rest, size-eos: true}"),
            &[1, 0, 0, 0],
        );
        assert_eq!(t.problems().count(), 0);
        assert_eq!(
            value(&t, "rest"),
            Value::Bytes {
                at: Some(4),
                len: 0,
                head: vec![]
            }
        );
    }

    #[test]
    fn the_ends_of_each_number_range() {
        let ksy = one(
            "  - {id: u8max, type: u8}\n  - {id: s8min, type: s8}\n  - {id: s1min, type: s1}\n  - {id: s2be, type: s2be}\n  - {id: b64, type: b64}\n  - {id: f, type: f4}\n",
        );
        let mut b = vec![0xff; 8];
        b.extend_from_slice(&i64::MIN.to_le_bytes());
        b.push(0x80);
        b.extend_from_slice(&[0xff, 0xfe]);
        b.extend_from_slice(&[0xff; 8]);
        b.extend_from_slice(&1.5f32.to_le_bytes());
        let t = tree(&ksy, &b);
        assert_eq!(t.problems().count(), 0);
        assert_eq!(value(&t, "u8max"), Value::Int(u64::MAX as i128));
        assert_eq!(value(&t, "s8min"), Value::Int(i64::MIN as i128));
        assert_eq!(value(&t, "s1min"), Value::Int(-128));
        assert_eq!(value(&t, "s2be"), Value::Int(-2));
        assert_eq!(value(&t, "b64"), Value::Int(u64::MAX as i128));
        assert_eq!(value(&t, "f"), Value::Float(1.5));
        assert_eq!(
            t.show(t.find("u8max").unwrap()),
            "18446744073709551615 (0xffffffffffffffff)"
        );
    }

    #[test]
    fn bits_at_the_very_end_and_past_it() {
        let t = tree(
            &one("  - {id: a, type: b7}\n  - {id: last, type: b1}\n  - {id: over, type: b1}"),
            &[1],
        );
        assert_eq!(value(&t, "last"), Value::Bool(true));
        assert_eq!(problem(&t, "over"), "needs 1 bit, but only 0 left");
    }

    #[test]
    fn a_runaway_repeat_stops_at_the_field_limit() {
        let ten_mib = vec![0u8; 10 << 20];
        let spec = load(&one("  - {id: bytes, type: u1, repeat: eos}")).unwrap();
        let limits = Limits {
            fields: 1000,
            ..Limits::default()
        };
        let t = parse_with(&spec, &[], &Buffer::from_bytes(ten_mib), limits);
        assert_eq!(t.nodes.len(), 1000);
        assert_eq!(t.stopped.as_deref(), Some("stopped after 1000 fields"));
        // The array still says how far it got.
        assert_eq!(value(&t, "bytes"), Value::Array(998));
    }

    #[test]
    fn a_repeat_that_never_moves_is_stopped() {
        let t = tree(&one("  - {id: none, size: 0, repeat: eos}"), &[1, 2]);
        assert_eq!(
            problem(&t, "none"),
            "an item read nothing, so repeating would never end"
        );
        let spec = load(&one(
            "  - {id: none, size: 0, repeat: until, repeat-until: 'false'}",
        ))
        .unwrap();
        let limits = Limits {
            fields: 50,
            ..Limits::default()
        };
        let t = parse_with(&spec, &[], &Buffer::from_bytes(vec![1]), limits);
        assert_eq!(t.stopped.as_deref(), Some("stopped after 50 fields"));
    }

    #[test]
    fn a_type_inside_itself_stops_at_the_depth_limit() {
        let ksy = "meta: {id: t}\nseq: [{id: n, type: node}]\ntypes:\n  node:\n    seq: [{id: next, type: node}]\n";
        let t = tree(ksy, &[]);
        let deepest = t.problems().next().unwrap();
        assert_eq!(
            t.nodes[deepest].problem.as_deref(),
            Some("nested more than 64 deep")
        );
    }

    #[test]
    fn a_value_that_depends_on_itself_says_so() {
        let ksy = "meta: {id: t}\ninstances:\n  a: {value: b + 1}\n  b: {value: a + 1}\n";
        let t = tree(ksy, &[]);
        assert_eq!(problem(&t, "a"), "'a' depends on itself");
    }

    #[test]
    fn terminators_looked_for_within_the_limit() {
        let spec = load(&one("  - {id: s, type: strz, encoding: UTF-8}")).unwrap();
        let limits = Limits {
            scan: 16,
            ..Limits::default()
        };
        let t = parse_with(&spec, &[], &Buffer::from_bytes(vec![b'a'; 100]), limits);
        assert_eq!(problem(&t, "s"), "no terminator 0x00 in the first 16 bytes");
        let t = tree(&one("  - {id: s, type: strz, encoding: UTF-8}"), b"abc");
        assert_eq!(problem(&t, "s"), "no terminator 0x00 before the end");
        let t = tree(
            &one("  - {id: s, type: strz, encoding: UTF-8, eos-error: false}"),
            b"abc",
        );
        assert_eq!(
            value(&t, "s"),
            Value::Str {
                text: "abc".into(),
                whole: true
            }
        );
        let t = tree(
            &one(
                "  - {id: s, type: str, size: 6, terminator: 0, pad-right: 0x20, encoding: ASCII}",
            ),
            b"ab\0c  ",
        );
        assert_eq!(
            value(&t, "s"),
            Value::Str {
                text: "ab".into(),
                whole: true
            }
        );
    }

    #[test]
    fn bad_values_in_expressions_are_reported_on_the_field() {
        let cases = [
            (
                "  - {id: n, type: s1}\n  - {id: a, size: n}",
                vec![0xff],
                "a",
                "size is -1: a size cannot be negative",
            ),
            (
                "  - {id: n, type: u1}\n  - {id: a, size: 4 / n}",
                vec![0],
                "a",
                "size: division by zero",
            ),
            (
                "  - {id: a, type: u1, if: 1}",
                vec![0],
                "a",
                "if: needs true or false, not a number",
            ),
            (
                "  - {id: a, size: missing}",
                vec![0],
                "a",
                "size: there is no field 'missing'",
            ),
            (
                "  - {id: a, size: later}\n  - {id: later, type: u1}",
                vec![0],
                "a",
                "size: 'later' was not read: its if was false, or it comes later",
            ),
            (
                "  - {id: a, type: u1, repeat: expr, repeat-expr: -1}",
                vec![0],
                "a",
                "repeat-expr is -1: a count cannot be negative",
            ),
            (
                "  - {id: a, type: u1, enum: nowhere}",
                vec![0],
                "a",
                "there is no enum 'nowhere'",
            ),
            (
                "  - {id: a, type: 'blob(1, 2)'}\ntypes: {blob: {params: [{id: x}]}}",
                vec![0],
                "a",
                "'blob' takes 1 params, but was given 2",
            ),
            (
                "  - {id: a, type: blob(nope)}\ntypes: {blob: {params: [{id: x}]}}",
                vec![0],
                "a",
                "param x: there is no field 'nope'",
            ),
            (
                "  - {id: a, type: u1}\ninstances: {far: {pos: 5, type: u1}}",
                vec![0],
                "far",
                "pos 5 is outside its stream of 1 bytes",
            ),
            (
                "  - {id: a, type: u1, valid: {any-of: [1, 2]}}",
                vec![0],
                "a",
                "not valid: not one of the values allowed",
            ),
            (
                "  - {id: a, type: u1, valid: {min: 1}}",
                vec![0],
                "a",
                "not valid: below the least allowed, 1",
            ),
        ];
        for (fields, bytes, path, expected) in cases {
            let t = tree(&one(fields), &bytes);
            assert_eq!(problem(&t, path), expected, "{fields}");
        }
    }

    #[test]
    fn a_switch_with_no_case_and_no_size_reads_nothing() {
        let t = tree(
            &one("  - {id: a, type: {switch-on: 1, cases: {2: u1}}}\n  - {id: b, type: u1}"),
            &[7],
        );
        assert_eq!(t.problems().count(), 0);
        assert_eq!(value(&t, "a"), Value::Missing);
        assert_eq!(value(&t, "b"), Value::Int(7));
    }

    #[test]
    fn what_is_not_supported_yet_is_shown_raw_with_why() {
        // A type from an import that is not there.
        let ksy = "meta: {id: t, imports: [/common/vlq]}\nseq:\n  - {id: a, type: vlq, size: 1}\n  - {id: b, type: u1}\n";
        let t = tree(ksy, &[1, 2]);
        assert_eq!(
            problem(&t, "a"),
            "there is no type 'vlq' (it may be in an import not found: /common/vlq)"
        );
        assert_eq!(value(&t, "b"), Value::Int(2));
        // A processor written for Kaitai's compiled parsers: the bytes as
        // they are.
        let t = tree(&one("  - {id: a, size: 2, process: my_cipher(3)}"), &[1, 2]);
        assert_eq!(
            problem(&t, "a"),
            "not decoded: 'my_cipher' is a processor written for Kaitai's compiled parsers"
        );
        assert!(matches!(
            value(&t, "a"),
            Value::Bytes {
                at: Some(0),
                len: 2,
                ..
            }
        ));
        // No byte order at all, and one whose switch has no case.
        let t = tree("meta: {id: t}\nseq: [{id: a, type: u2}]", &[0, 0]);
        assert!(problem(&t, "a").contains("needs a byte order"));
        let ksy = "meta: {id: t, endian: {switch-on: 3, cases: {1: le}}}\nseq: [{id: a, type: u2}]";
        let t = tree(ksy, &[0, 0]);
        assert_eq!(t.nodes[0].problem.as_deref(), Some("endian: no case for 3"));
        // An encoding seize does not know: shown as bytes.
        let t = tree(
            &one("  - {id: a, type: str, size: 2, encoding: EBCDIC}"),
            &[0xc1, 0xc2],
        );
        assert_eq!(
            problem(&t, "a"),
            "the encoding EBCDIC is not supported yet; shown as bytes"
        );
        assert!(matches!(value(&t, "a"), Value::Bytes { len: 2, .. }));
    }

    #[test]
    fn process_that_cannot_be_decoded_says_why_and_reading_goes_on() {
        // Not zlib at all, then a type read from it: shown raw, and the
        // field after still read.
        let ksy = "meta: {id: t}\nseq:\n  - {id: a, size: 2, process: zlib}\n  - {id: b, size: 2, type: x, process: zlib}\n  - {id: c, type: u1}\ntypes:\n  x:\n    seq: [{id: n, type: u1}]\n";
        let t = tree(ksy, &[1, 2, 3, 4, 5]);
        assert_eq!(problem(&t, "a"), "not decoded: not zlib data, or cut short");
        assert_eq!(problem(&t, "b"), "not decoded: not zlib data, or cut short");
        assert!(matches!(
            value(&t, "b"),
            Value::Bytes {
                at: Some(2),
                len: 2,
                ..
            }
        ));
        assert_eq!(value(&t, "c"), Value::Int(5));
        // A key that is not a key.
        let t = tree(&one("  - {id: a, size: 2, process: 'xor([])'}"), &[1, 2]);
        assert_eq!(problem(&t, "a"), "not decoded: xor: the key is empty");
        let t = tree(&one("  - {id: a, size: 2, process: 'xor(\"k\")'}"), &[1, 2]);
        assert_eq!(
            problem(&t, "a"),
            "not decoded: xor: needs an int or bytes, not text"
        );
        let t = tree(&one("  - {id: a, size: 2, process: rol(nope)}"), &[1, 2]);
        assert_eq!(problem(&t, "a"), "not decoded: there is no field 'nope'");
    }

    #[test]
    fn process_is_bounded_whatever_the_format_says() {
        // 64 KiB of zeros packs into a few hundred bytes; with 4 KiB to
        // decode it is refused, not inflated.
        let zeros = miniz_oxide::deflate::compress_to_vec_zlib(&[0u8; 65536], 9);
        let ksy = one("  - {id: a, size-eos: true, process: zlib}");
        let spec = load(&ksy).unwrap();
        let limits = Limits {
            decode: 4096,
            ..Limits::default()
        };
        let t = parse_with(&spec, &[], &Buffer::from_bytes(zeros.clone()), limits);
        assert_eq!(
            problem(&t, "a"),
            "not decoded: it unpacks to more than the 4096 bytes seize decodes in one parse"
        );
        // Input past the limit is not even read.
        let limits = Limits {
            decode: 16,
            ..Limits::default()
        };
        let t = parse_with(&spec, &[], &Buffer::from_bytes(vec![0; 17]), limits);
        assert_eq!(
            problem(&t, "a"),
            "not decoded: 17 bytes is more than the 16 bytes seize decodes in one parse"
        );
        // The limit is for the parse, not each field: the second xor is
        // refused once the first has used it up.
        let spec = load(&one(
            "  - {id: a, size: 8, process: xor(1)}\n  - {id: b, size: 8, process: xor(1)}",
        ))
        .unwrap();
        let limits = Limits {
            decode: 20,
            ..Limits::default()
        };
        let t = parse_with(&spec, &[], &Buffer::from_bytes(vec![0; 16]), limits);
        assert_eq!(t.nodes[t.find("a").unwrap()].problem, None);
        assert_eq!(
            problem(&t, "b"),
            "not decoded: 8 bytes is more than the 20 bytes seize decodes in one parse"
        );
        // With the default limit, the 64 KiB comes out whole.
        let t = tree(&ksy, &zeros);
        assert!(matches!(
            value(&t, "a"),
            Value::Bytes {
                at: None,
                len: 65536,
                ..
            }
        ));
    }

    #[test]
    fn sizeof_a_type_with_no_fixed_size_says_why() {
        let ksy = "meta: {id: t}\nseq: [{id: n, type: u1}]\ninstances:\n  a: {value: 'sizeof<v>'}\n  b: {value: 'sizeof<nope>'}\n  c: {value: 'bitsizeof<f>'}\n  d: {value: 'sizeof<strz>'}\ntypes:\n  v:\n    seq: [{id: s, size: _parent.n}]\n  f:\n    seq: [{id: x, type: b3}, {id: y, type: b2}]\n";
        let t = tree(ksy, &[1]);
        assert_eq!(problem(&t, "a"), "the size of 'v' is not fixed");
        assert_eq!(problem(&t, "b"), "there is no type 'nope'");
        assert_eq!(value(&t, "c"), Value::Int(5));
        assert_eq!(problem(&t, "d"), "the size of 'strz' is not fixed");
    }

    #[test]
    fn a_parent_that_is_not_a_struct_is_refused_on_its_field() {
        let ksy = "meta: {id: t}\nseq:\n  - {id: a, type: x, parent: 3}\n  - {id: b, type: x, parent: nope}\ntypes:\n  x:\n    seq: [{id: n, type: u1}]\n";
        let t = tree(ksy, &[1, 2]);
        assert_eq!(problem(&t, "a"), "parent: needs a struct, not a number");
        let t = tree(&ksy.replace("parent: 3", "parent: _root"), &[1, 2]);
        assert_eq!(problem(&t, "b"), "parent: there is no field 'nope'");
    }

    #[test]
    fn process_written_wrong_is_refused() {
        for (process, why) in [
            ("'zlib(1)'", "zlib takes no arguments"),
            ("xor", "xor takes 1 argument, but was given 0"),
            ("'rol(1, 2)'", "rol takes 1 argument, but was given 2"),
            ("'xor(1'", "'xor(1': a '(' is not closed"),
            ("'9x'", "'9x' is not a processor"),
        ] {
            let ksy = one(&format!("  - {{id: a, size: 1, process: {process}}}"));
            let e = load(&ksy).unwrap_err().to_string();
            assert_eq!(e, format!("seq[0].process: {why}"), "{process}");
        }
        let e = load(&one("  - {id: a, type: u1, process: zlib}"))
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("process needs size, size-eos or terminator"),
            "{e}"
        );
    }

    #[test]
    fn sizes_of_fields_and_of_types_still_being_read() {
        let ksy = r#"
meta: {id: t, endian: le}
seq:
  - {id: hdr, type: hdr}
  - {id: rest, size: hdr.len - hdr._sizeof}
types:
  hdr:
    seq:
      - {id: len, type: u2}
      - {id: flags, type: b4}
      - {id: kind, type: b4}
      - {id: pad, size: 2}
      - {id: whole, type: u1, valid: {eq: _sizeof}}
"#;
        let t = tree(ksy, &[8, 0, 0, 0, 0, 6, 1, 2]);
        let problems: Vec<_> = t.problems().map(|i| t.nodes[i].problem.clone()).collect();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            value(&t, "rest"),
            Value::Bytes {
                at: Some(6),
                len: 2,
                head: vec![1, 2]
            }
        );
    }
}
