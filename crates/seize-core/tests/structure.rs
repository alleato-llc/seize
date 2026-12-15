//! Kaitai formats read over whole files: the kinds of header people open a
//! hex editor to look at.

use seize_core::structure::{detect, load, parse, signature, Tree, Value};
use seize_core::Buffer;

fn tree(ksy: &str, bytes: &[u8]) -> Tree {
    let spec = load(ksy).unwrap_or_else(|e| panic!("{e}"));
    parse(&spec, &Buffer::from_bytes(bytes.to_vec()))
}

fn at<'t>(tree: &'t Tree, path: &str) -> &'t seize_core::structure::Node {
    let i = tree
        .find(path)
        .unwrap_or_else(|| panic!("no {path} in {:#?}", tree.nodes));
    &tree.nodes[i]
}

fn shown(tree: &Tree, path: &str) -> String {
    tree.show(tree.find(path).unwrap_or_else(|| panic!("no {path}")))
}

fn no_problems(tree: &Tree) {
    let problems: Vec<String> = tree
        .problems()
        .map(|i| {
            format!(
                "{}: {}",
                tree.path(i),
                tree.nodes[i].problem.as_ref().unwrap()
            )
        })
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");
    assert_eq!(tree.stopped, None);
}

const BMP: &str = r#"
meta:
  id: bmp
  file-extension: bmp
  endian: le
seq:
  - id: file_hdr
    type: file_header
  - id: dib_header_size
    type: u4
  - id: width
    type: s4
  - id: height
    type: s4
    doc: Negative when the rows run top down.
  - id: planes
    type: u2
    valid: 1
  - id: bits_per_pixel
    type: u2
  - id: compression
    type: u4
    enum: compressions
instances:
  top_down:
    value: height < 0
types:
  file_header:
    seq:
      - id: magic
        contents: "BM"
      - id: file_size
        type: u4
      - id: reserved
        size: 4
      - id: ofs_bitmap
        type: u4
enums:
  compressions:
    0: rgb
    1: rle8
    3: bitfields
"#;

fn bmp_header() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&1000u32.to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&640i32.to_le_bytes());
    b.extend_from_slice(&(-480i32).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(&3u32.to_le_bytes());
    b
}

#[test]
fn a_bmp_header_reads_field_by_field() {
    let t = tree(BMP, &bmp_header());
    no_problems(&t);
    assert_eq!(t.format, "bmp");
    assert_eq!(shown(&t, "file_hdr.magic"), "42 4d (2 bytes)");
    assert_eq!(shown(&t, "file_hdr.file_size"), "1000 (0x3e8)");
    assert_eq!(at(&t, "file_hdr.ofs_bitmap").range, 10..14);
    assert_eq!(at(&t, "file_hdr").range, 0..14);
    assert_eq!(at(&t, "width").value, Value::Int(640));
    assert_eq!(at(&t, "height").value, Value::Int(-480));
    assert_eq!(at(&t, "height").ty, "s4le");
    assert!(at(&t, "height").doc.is_some());
    assert_eq!(shown(&t, "compression"), "bitfields (3)");
    assert_eq!(at(&t, "top_down").value, Value::Bool(true));
    assert_eq!(t.root().unwrap().range, 0..34);
}

#[test]
fn the_field_at_an_offset_is_the_innermost() {
    let t = tree(BMP, &bmp_header());
    assert_eq!(t.path(t.at(0).unwrap()), "file_hdr.magic");
    assert_eq!(t.path(t.at(7).unwrap()), "file_hdr.reserved");
    assert_eq!(t.path(t.at(29).unwrap()), "bits_per_pixel");
    assert_eq!(t.path(t.at(33).unwrap()), "compression");
    assert_eq!(t.at(34), None);
    let on_screen: Vec<String> = t.within(8..20).map(|i| t.path(i)).collect();
    assert_eq!(
        on_screen,
        [
            "file_hdr.reserved",
            "file_hdr.ofs_bitmap",
            "dib_header_size",
            "width"
        ]
    );
}

#[test]
fn a_wrong_signature_stops_with_what_was_found() {
    let mut bytes = bmp_header();
    bytes[0] = b'X';
    let t = tree(BMP, &bytes);
    let magic = at(&t, "file_hdr.magic");
    assert_eq!(
        magic.problem.as_deref(),
        Some("expected 42 4d, found 58 4d")
    );
    // Nothing after it is read: without a size, nothing has a known place.
    assert!(t.find("width").is_none());
}

#[test]
fn a_failed_check_is_reported() {
    let mut bytes = bmp_header();
    bytes[26] = 2; // planes
    let t = tree(BMP, &bytes);
    assert_eq!(
        at(&t, "planes").problem.as_deref(),
        Some("not valid: expected 1")
    );
}

#[test]
fn a_short_file_says_how_short() {
    let t = tree(BMP, &bmp_header()[..20]);
    let width = at(&t, "width");
    assert_eq!(
        width.problem.as_deref(),
        Some("needs 4 bytes, but only 2 left")
    );
    assert_eq!(width.range, 18..20);
}

const PNG: &str = r#"
meta:
  id: png
  endian: be
seq:
  - id: magic
    contents: [0x89, PNG, 0x0d, 0x0a, 0x1a, 0x0a]
  - id: chunks
    type: chunk
    repeat: until
    repeat-until: _.type == "IEND" or _io.eof
types:
  chunk:
    seq:
      - id: len
        type: u4
      - id: type
        type: str
        size: 4
        encoding: ASCII
      - id: body
        size: len
        type:
          switch-on: type
          cases:
            '"IHDR"': ihdr
            '"tEXt"': text
      - id: crc
        size: 4
  ihdr:
    seq:
      - id: width
        type: u4
      - id: height
        type: u4
      - id: bit_depth
        type: u1
      - id: color_type
        type: u1
        enum: color_type
  text:
    seq:
      - id: keyword
        type: strz
        encoding: ISO-8859-1
      - id: text
        type: str
        size-eos: true
        encoding: ISO-8859-1
enums:
  color_type:
    0: greyscale
    2: truecolor
    6: truecolor_alpha
"#;

fn chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut c = (body.len() as u32).to_be_bytes().to_vec();
    c.extend_from_slice(kind);
    c.extend_from_slice(body);
    c.extend_from_slice(&[0xaa; 4]);
    c
}

fn png() -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&1920u32.to_be_bytes());
    ihdr.extend_from_slice(&1080u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    b.extend(chunk(b"IHDR", &ihdr));
    b.extend(chunk(b"tEXt", b"Title\0Hello"));
    b.extend(chunk(b"IDAT", &[1, 2, 3]));
    b.extend(chunk(b"IEND", &[]));
    b
}

#[test]
fn png_chunks_switch_on_their_type() {
    let t = tree(PNG, &png());
    no_problems(&t);
    assert_eq!(at(&t, "chunks").value, Value::Array(4));
    assert_eq!(
        at(&t, "chunks[0].type").value,
        Value::Str {
            text: "IHDR".into(),
            whole: true
        }
    );
    assert_eq!(at(&t, "chunks[0].body").ty, "ihdr");
    assert_eq!(shown(&t, "chunks[0].body.width"), "1920 (0x780)");
    assert_eq!(
        shown(&t, "chunks[0].body.color_type"),
        "truecolor_alpha (6)"
    );
    assert_eq!(shown(&t, "chunks[1].body.keyword"), "\"Title\"");
    assert_eq!(shown(&t, "chunks[1].body.text"), "\"Hello\"");
    // No case for IDAT: its body is raw bytes.
    assert_eq!(at(&t, "chunks[2].body").ty, "bytes");
    assert_eq!(shown(&t, "chunks[2].body"), "01 02 03 (3 bytes)");
    assert_eq!(at(&t, "chunks[3].type").range.start, png().len() as u64 - 8);
}

#[test]
fn a_bad_chunk_body_stops_inside_its_size_only() {
    let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
    b.extend(chunk(b"IHDR", &[0, 0, 0, 1])); // too short for an ihdr
    b.extend(chunk(b"IEND", &[]));
    let t = tree(PNG, &b);
    assert_eq!(
        at(&t, "chunks[0].body.height").problem.as_deref(),
        Some("needs 4 bytes, but only 0 left")
    );
    // The chunk carries on after its body, and the list after the chunk.
    assert_eq!(at(&t, "chunks[0].body").range, 16..20);
    assert_eq!(at(&t, "chunks[0].crc").range, 20..24);
    assert_eq!(
        at(&t, "chunks[1].type").value,
        Value::Str {
            text: "IEND".into(),
            whole: true
        }
    );
}

const GZIP: &str = r#"
meta:
  id: gzip
  endian: le
seq:
  - id: magic
    contents: [0x1f, 0x8b]
  - id: method
    type: u1
  - id: flags
    type: flags
  - id: mtime
    type: u4
  - id: extra_flags
    type: u1
  - id: os
    type: u1
  - id: name
    type: strz
    encoding: ISO-8859-1
    if: flags.has_name
types:
  flags:
    seq:
      - id: reserved
        type: b3
      - id: has_comment
        type: b1
      - id: has_name
        type: b1
      - id: has_extra
        type: b1
      - id: has_header_crc
        type: b1
      - id: is_text
        type: b1
"#;

#[test]
fn gzip_flags_are_bits() {
    let mut b = vec![0x1f, 0x8b, 8, 0b0000_1001];
    b.extend_from_slice(&[0, 0, 0, 0, 0, 3]);
    b.extend_from_slice(b"notes.txt\0");
    let t = tree(GZIP, &b);
    no_problems(&t);
    assert_eq!(at(&t, "flags.has_name").value, Value::Bool(true));
    assert_eq!(at(&t, "flags.is_text").value, Value::Bool(true));
    assert_eq!(at(&t, "flags.has_extra").value, Value::Bool(false));
    assert_eq!(at(&t, "flags.reserved").bits, Some(24..27));
    assert_eq!(at(&t, "flags.has_name").bits, Some(28..29));
    assert_eq!(at(&t, "flags.has_name").range, 3..4);
    assert_eq!(at(&t, "flags").range, 3..4);
    assert_eq!(at(&t, "mtime").range, 4..8);
    assert_eq!(shown(&t, "name"), "\"notes.txt\"");
    assert_eq!(at(&t, "name").range, 10..20);

    // Without the flag, there is no name.
    b[3] = 0;
    let t = tree(GZIP, &b[..10]);
    no_problems(&t);
    assert!(t.find("name").is_none());
}

#[test]
fn little_endian_bits_read_from_the_low_bit() {
    let ksy =
        "meta: {id: x, bit-endian: le}\nseq:\n  - {id: low, type: b4}\n  - {id: high, type: b12}\n";
    let t = tree(ksy, &[0xab, 0xcd]);
    no_problems(&t);
    assert_eq!(at(&t, "low").value, Value::Int(0xb));
    assert_eq!(at(&t, "high").value, Value::Int(0xcda));
    let ksy = "meta: {id: x}\nseq:\n  - {id: high, type: b4}\n  - {id: low, type: b12}\n";
    let t = tree(ksy, &[0xab, 0xcd]);
    assert_eq!(at(&t, "high").value, Value::Int(0xa));
    assert_eq!(at(&t, "low").value, Value::Int(0xbcd));
}

#[test]
fn counted_tables_and_parents() {
    let ksy = r#"
meta: {id: table, endian: be}
seq:
  - id: count
    type: u2
  - id: entry_size
    type: u1
  - id: entries
    type: entry
    size: entry_size
    repeat: expr
    repeat-expr: count
types:
  entry:
    seq:
      - id: tag
        type: u1
      - id: small
        type: u1
        valid:
          max: 2
    instances:
      scaled:
        value: tag * _parent.entry_size
"#;
    let t = tree(ksy, &[0, 3, 4, 7, 0, 0xff, 0xff, 8, 1, 0, 0, 9, 2, 0, 0]);
    no_problems(&t);
    assert_eq!(at(&t, "entries").value, Value::Array(3));
    assert_eq!(at(&t, "entries[1]").range, 7..11);
    assert_eq!(at(&t, "entries[2].scaled").value, Value::Int(36));
    assert_eq!(t.path(t.at(5).unwrap()), "entries[0]");
}

#[test]
fn index_counts_the_items_of_a_repeat() {
    let ksy = "meta: {id: x}\nseq:\n  - {id: runs, size: _index, repeat: expr, repeat-expr: 4}\n  - {id: rest, type: u1}\n";
    let t = tree(ksy, &[1, 2, 2, 3, 3, 3, 9]);
    no_problems(&t);
    assert_eq!(at(&t, "runs[0]").range, 0..0);
    assert_eq!(at(&t, "runs[3]").range, 3..6);
    assert_eq!(at(&t, "rest").value, Value::Int(9));
}

#[test]
fn detection_by_signature_then_extension() {
    let bmp = load(BMP).unwrap();
    let png_spec = load(PNG).unwrap();
    let plain =
        load("meta: {id: plain, file-extension: [dat, BIN]}\nseq: [{id: x, type: u1}]").unwrap();
    assert_eq!(signature(&bmp), Some(&b"BM"[..]));
    assert_eq!(signature(&png_spec).map(<[u8]>::len), Some(8));
    assert_eq!(signature(&plain), None);
    let specs = [bmp, png_spec, plain];
    let found = |bytes: &[u8], ext| {
        detect(&specs, &Buffer::from_bytes(bytes.to_vec()), ext).map(|s| s.id.as_str())
    };
    assert_eq!(found(&png(), None), Some("png"));
    assert_eq!(found(&bmp_header(), Some("png")), Some("bmp"));
    assert_eq!(found(b"\0\0", Some("bin")), Some("plain"));
    assert_eq!(found(b"\0\0", None), None);
    assert_eq!(found(b"", Some("bmp")), None);
}

#[test]
fn the_byte_order_is_worked_out_from_the_file() {
    // As ELF does: a byte in the header says how the rest is ordered, and
    // types inside take the order of the struct around them.
    let ksy = r#"
meta: {id: elfish}
seq:
  - {id: order, type: u1, enum: order}
  - {id: header, type: header}
types:
  header:
    meta:
      endian:
        switch-on: _root.order
        cases:
          'order::le': le
          'order::be': be
    seq:
      - {id: machine, type: u2}
      - {id: inner, type: inner}
    types:
      inner:
        seq:
          - {id: entry, type: u4}
enums:
  order: {1: le, 2: be}
"#;
    let t = tree(ksy, &[1, 0x3e, 0, 1, 0, 0, 0]);
    no_problems(&t);
    assert_eq!(at(&t, "header.machine").value, Value::Int(0x3e));
    assert_eq!(at(&t, "header.machine").ty, "u2le");
    assert_eq!(at(&t, "header.inner.entry").value, Value::Int(1));
    let t = tree(ksy, &[2, 0, 0x3e, 0, 0, 0, 1]);
    no_problems(&t);
    assert_eq!(at(&t, "header.machine").value, Value::Int(0x3e));
    assert_eq!(at(&t, "header.inner.entry").ty, "u4be");
}

#[test]
fn instances_read_from_a_position_and_later_fields() {
    let ksy = r#"
meta: {id: t, endian: le}
seq:
  - {id: flags, type: flags}
  - {id: ofs_name, type: u1}
  - {id: mode, type: u1}
types:
  flags:
    seq:
      - {id: raw, type: u1}
    instances:
      fast:
        value: _parent.mode == 2
instances:
  name:
    pos: ofs_name
    type: strz
    encoding: ASCII
  table:
    pos: 6
    type: entry(_index * 10)
    repeat: expr
    repeat-expr: 2
"#;
    // An entry with a param, read twice from position 6.
    let ksy = format!("{ksy}\n") + "    \n";
    let ksy = ksy.replace(
        "types:\n  flags:",
        "types:\n  entry:\n    params: [{id: base}]\n    seq: [{id: v, type: u1}]\n    instances: {total: {value: base + v}}\n  flags:",
    );
    let t = tree(&ksy, &[0, 3, 2, b'h', b'i', 0, 5, 7]);
    no_problems(&t);
    // An instance may use a field read after its struct, as in ZIP.
    assert_eq!(at(&t, "flags.fast").value, Value::Bool(true));
    assert_eq!(
        at(&t, "name").value,
        Value::Str {
            text: "hi".into(),
            whole: true
        }
    );
    assert_eq!(at(&t, "name").range, 3..6);
    assert_eq!(at(&t, "table[1].v").range, 7..8);
    assert_eq!(at(&t, "table[0].total").value, Value::Int(5));
    assert_eq!(at(&t, "table[1].total").value, Value::Int(17));
}

#[test]
fn imported_types_come_from_their_own_format() {
    let date = load(
        "meta: {id: dos_date, endian: be}\nseq: [{id: day, type: u2}]\nenums: {kind: {1: one}}",
    )
    .unwrap();
    let zipish = load(
        "meta: {id: z, endian: le, imports: [/common/dos_date]}\nseq:\n  - {id: when, type: dos_date}\n  - {id: k, type: u1, enum: dos_date::kind}\n",
    )
    .unwrap();
    let all = [date.clone(), zipish.clone()];
    let (found, missing) = seize_core::structure::imports(&zipish, &all);
    assert_eq!(found.len(), 1);
    assert!(missing.is_empty());
    let t = seize_core::structure::parse_with(
        &zipish,
        &found,
        &Buffer::from_bytes(vec![0, 7, 1]),
        Default::default(),
    );
    no_problems(&t);
    // Big-endian, as its own format says, inside a little-endian one.
    assert_eq!(at(&t, "when.day").value, Value::Int(7));
    assert_eq!(shown(&t, "k"), "one (1)");
}

/// A chunk whose body is zlib, read as a type: the fields come from the
/// decoded bytes, and say so.
const PACKED: &str = r#"
meta: {id: packed, endian: be}
seq:
  - {id: len, type: u2}
  - {id: body, size: len, type: body, process: zlib}
  - {id: key, size: 2}
  - {id: hidden, size: 4, process: xor(key)}
  - {id: spun, size: 1, process: rol(4)}
  - {id: unspun, size: 1, process: ror(12)}
types:
  body:
    seq:
      - {id: count, type: u1}
      - {id: names, type: strz, encoding: ASCII, repeat: expr, repeat-expr: count}
    instances:
      left: {value: '_io.size - _io.pos'}
      tail: {pos: 1, size: 3, type: str, encoding: ASCII}
instances:
  first: {value: 'body.names[0]'}
"#;

fn packed() -> (Vec<u8>, Vec<u8>) {
    let body = b"\x02abc\0de\0".to_vec();
    let zipped = miniz_oxide::deflate::compress_to_vec_zlib(&body, 6);
    let mut file = (zipped.len() as u16).to_be_bytes().to_vec();
    file.extend_from_slice(&zipped);
    file.extend_from_slice(&[0x0f, 0xf0]);
    file.extend_from_slice(&[b'h' ^ 0x0f, b'i' ^ 0xf0, b'!' ^ 0x0f, b'?' ^ 0xf0]);
    file.push(0x12u8.rotate_right(4));
    file.push(0x34u8.rotate_left(4));
    (file, zipped)
}

#[test]
fn process_decodes_and_reads_the_type_from_what_it_decoded() {
    let (file, zipped) = packed();
    let t = tree(PACKED, &file);
    no_problems(&t);
    let body = at(&t, "body");
    assert_eq!(body.ty, "body (zlib)");
    assert_eq!(body.range, 2..2 + zipped.len() as u64);
    assert_eq!(body.decoded, None);
    // Inside, offsets count in the decoded bytes.
    let names = t.find("body.names[1]").unwrap();
    assert_eq!(t.nodes[names].range, 5..8);
    assert_eq!(t.nodes[names].decoded, t.find("body"));
    assert_eq!(shown(&t, "body.names[1]"), "\"de\"");
    assert_eq!(t.place(names), 2..2 + zipped.len() as u64);
    assert_eq!(t.place_text(names), "3 bytes at 0x5 of what body decoded");
    // _io inside is the decoded stream; pos instances read from it.
    assert_eq!(shown(&t, "body.left"), "0");
    assert_eq!(shown(&t, "body.tail"), "\"abc\"");
    assert_eq!(shown(&t, "first"), "\"abc\"");
    // The cursor in the packed bytes finds the packed field, never a
    // field of the decoded bytes, and the tint is the same.
    assert_eq!(t.at(3), t.find("body"));
    assert!(t
        .within(0..file.len() as u64)
        .all(|i| t.nodes[i].decoded.is_none()));
    // xor with a key from a field, rol and ror.
    assert_eq!(at(&t, "hidden").ty, "bytes (xor)");
    assert_eq!(shown(&t, "hidden"), "68 69 21 3f (4 bytes)");
    assert_eq!(shown(&t, "spun"), "12 (1 byte)");
    assert_eq!(shown(&t, "unspun"), "34 (1 byte)");
}

#[test]
fn processed_bytes_are_whole_in_expressions() {
    let ksy = r#"
meta: {id: t}
seq:
  - {id: a, size: 4, process: 'xor([1, 2])'}
  - {id: b, size: 1, if: 'a == [0x41, 0x42, 0x43, 0x44]'}
instances:
  c: {value: a.length}
"#;
    let t = tree(ksy, &[0x40, 0x40, 0x42, 0x46, 9]);
    no_problems(&t);
    assert_eq!(shown(&t, "b"), "09 (1 byte)");
    assert_eq!(shown(&t, "c"), "4");
}
