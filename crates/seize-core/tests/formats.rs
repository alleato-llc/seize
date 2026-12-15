//! The formats seize ships with: each loads, is found from a file's first
//! bytes, and reads a real header without problems.

use seize_core::structure::formats::BUILTIN;
use seize_core::structure::{load, Formats, Limits, Source, Tree, Value};
use seize_core::Buffer;

fn read(formats: &Formats, bytes: &[u8], extension: Option<&str>) -> Option<Tree> {
    let buffer = Buffer::from_bytes(bytes.to_vec());
    let spec = formats.detect(&buffer, extension)?;
    Some(formats.parse(spec, &buffer, Limits::default()))
}

fn value(t: &Tree, path: &str) -> Value {
    t.nodes[t.find(path).unwrap_or_else(|| panic!("no {path}"))]
        .value
        .clone()
}

fn problems(t: &Tree) -> Vec<String> {
    t.problems()
        .map(|i| format!("{}: {}", t.path(i), t.nodes[i].problem.as_ref().unwrap()))
        .collect()
}

#[test]
fn every_builtin_format_loads_under_its_own_id() {
    for (id, text) in BUILTIN {
        let spec = load(text).unwrap_or_else(|e| panic!("{id}.ksy: {e}"));
        assert_eq!(&spec.id, id);
        let licence = spec.license.as_deref().unwrap_or("none");
        assert!(["CC0-1.0", "MIT"].contains(&licence), "{id}: {licence}");
    }
    let formats = Formats::builtin();
    assert_eq!(formats.len(), BUILTIN.len());
    // Every import is among them.
    for (spec, _) in formats.list() {
        let (_, missing) = seize_core::structure::imports(
            spec,
            &formats
                .list()
                .iter()
                .map(|(s, _)| (*s).clone())
                .collect::<Vec<_>>(),
        );
        assert!(missing.is_empty(), "{}: {missing:?}", spec.id);
    }
}

fn elf64_header() -> Vec<u8> {
    let mut b = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0];
    b.extend_from_slice(&[0; 8]);
    b.extend_from_slice(&3u16.to_le_bytes()); // shared object
    b.extend_from_slice(&0x3eu16.to_le_bytes()); // x86-64
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&0x1000u64.to_le_bytes()); // entry
    b.extend_from_slice(&0u64.to_le_bytes()); // no program headers
    b.extend_from_slice(&0u64.to_le_bytes()); // no section headers
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&64u16.to_le_bytes());
    b.extend_from_slice(&56u16.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    b.extend_from_slice(&64u16.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    b
}

#[test]
fn an_elf_header_reads_in_its_own_byte_order() {
    let formats = Formats::builtin();
    let t = read(&formats, &elf64_header(), None).expect("found as ELF");
    assert_eq!(t.format, "elf");
    assert_eq!(problems(&t), Vec::<String>::new());
    let machine = t.find("header.machine").expect("machine");
    assert_eq!(t.nodes[machine].ty, "u2le");
    assert_eq!(t.show(machine), "x86_64 (62)");
    assert_eq!(value(&t, "header.entry_point"), Value::Int(0x1000));
}

#[test]
fn headers_are_found_by_their_first_bytes() {
    let formats = Formats::builtin();
    let found = |bytes: &[u8], ext: Option<&str>| {
        formats
            .detect(&Buffer::from_bytes(bytes.to_vec()), ext)
            .map(|s| s.id.clone())
    };
    assert_eq!(found(b"\x89PNG\r\n\x1a\n", None).as_deref(), Some("png"));
    assert_eq!(found(b"GIF89a", None).as_deref(), Some("gif"));
    assert_eq!(found(b"\x1f\x8b\x08\0", None).as_deref(), Some("gzip"));
    assert_eq!(found(b"PK\x03\x04", None).as_deref(), Some("zip"));
    assert_eq!(
        found(b"SQLite format 3\0", None).as_deref(),
        Some("sqlite3")
    );
    assert_eq!(found(&elf64_header(), None).as_deref(), Some("elf"));
    assert_eq!(found(b"\xcf\xfa\xed\xfe", None).as_deref(), Some("mach_o"));
    assert_eq!(found(b"BM\0\0", None).as_deref(), Some("bmp"));
    assert_eq!(found(b"MZ\0\0", None).as_deref(), Some("microsoft_pe"));
    assert_eq!(found(b"\0\0\0\0", None), None);
    assert_eq!(found(b"", None), None);
}

#[test]
fn a_gzip_header_reads_whole() {
    let mut b = vec![0x1f, 0x8b, 8, 0b1000, 0, 0, 0, 0, 0, 3];
    b.extend_from_slice(b"notes.txt\0");
    b.extend_from_slice(&[0xcb, 0x48, 0, 0, 0x20, 0x30, 0x3a, 0x36, 6, 0, 0, 0]);
    let t = read(&Formats::builtin(), &b, None).expect("found as gzip");
    assert_eq!(problems(&t), Vec::<String>::new());
    assert_eq!(value(&t, "flags.has_name"), Value::Bool(true));
    assert_eq!(t.show(t.find("os").unwrap()), "unix (3)");
    assert_eq!(value(&t, "len_uncompressed"), Value::Int(6));
}

#[test]
fn a_format_of_your_own_takes_the_place_of_a_builtin_one() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("gzip.ksy"),
        "meta: {id: gzip}\nseq: [{id: magic, contents: [0x1f, 0x8b]}, {id: mine, type: u1}]",
    )
    .unwrap();
    std::fs::write(dir.path().join("broken.ksy"), "meta: {id: Broken}").unwrap();
    std::fs::write(dir.path().join("notes.txt"), "not a format").unwrap();
    let mut formats = Formats::builtin();
    let problems = formats.load_dir(dir.path());
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0].contains("broken.ksy: meta.id: 'Broken' is not an id"),
        "{problems:?}"
    );
    assert_eq!(formats.len(), BUILTIN.len());
    let (spec, source) = formats
        .list()
        .into_iter()
        .find(|(s, _)| s.id == "gzip")
        .unwrap();
    assert_eq!(source, &Source::File(dir.path().join("gzip.ksy")));
    let t = formats.parse(
        spec,
        &Buffer::from_bytes(vec![0x1f, 0x8b, 9]),
        Limits::default(),
    );
    assert_eq!(value(&t, "mine"), Value::Int(9));
    // A folder that is not there has no formats, and is no error.
    assert!(formats.load_dir(&dir.path().join("none")).is_empty());
}
