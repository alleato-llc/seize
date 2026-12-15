//! The `seize` binary, run as a person or a script runs it.

use std::path::Path;
use std::process::{Command, Output};

fn seize(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_seize"))
        .args(args)
        // Only the built-in formats: never the user's own folder.
        .env("SEIZE_FORMATS", "/no/such/seize/formats")
        .output()
        .expect("seize runs")
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn file(dir: &Path, name: &str, bytes: &[u8]) -> String {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn dump_without_colour_reads_like_xxd() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "a", b"Hello, world!\n\0\xffMore");
    let out = seize(&["dump", &f, "--color", "never"]);
    assert!(out.status.success());
    assert_eq!(
        stdout(&out),
        "00000000  48 65 6c 6c 6f 2c 20 77  6f 72 6c 64 21 0a 00 ff  |Hello, world!...|\n\
         00000010  4d 6f 72 65                                       |More|\n"
    );
    let part = seize(&["dump", &f, "-s", "0x10", "-n", "2", "--color", "never"]);
    assert!(
        stdout(&part).starts_with("00000010  4d 6f  "),
        "{}",
        stdout(&part)
    );
    let colour = seize(&["dump", &f, "--color", "always"]);
    assert!(stdout(&colour).contains("\x1b[36m48"));
}

#[test]
fn find_prints_offsets_and_exits_1_when_nothing_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "a", b"..MZ\x90..MZ\x00");
    let out = seize(&["find", &f, "4d 5a ??"]);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "00000002\n00000007\n");
    let text = seize(&["find", &f, "mz", "--text", "-i", "--json"]);
    assert_eq!(
        stdout(&text),
        "{\"length\":2,\"matches\":[2,7],\"more\":false}\n"
    );
    let none = seize(&["find", &f, "PE", "--text"]);
    assert_eq!(none.status.code(), Some(1));
    let bad = seize(&["find", &f, "4d5"]);
    assert_eq!(bad.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("odd number"));
}

#[test]
fn diff_lists_runs_and_exits_1_when_they_differ() {
    let dir = tempfile::tempdir().unwrap();
    let a = file(dir.path(), "a", b"abcdefgh");
    let b = file(dir.path(), "b", b"aXYdefgh!");
    let out = seize(&["diff", &a, &b]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stdout(&out),
        "00000001  2 bytes\n  - 62 63\n  + 58 59\n\
         00000008  1 bytes\n  - (none)\n  + 21\n\
         lengths differ: 8 and 9 bytes\n"
    );
    let same = seize(&["diff", &a, &a, "--json"]);
    assert!(same.status.success());
    assert!(stdout(&same).contains("\"same\":true"));
}

#[test]
fn patch_writes_inserts_and_deletes_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "a", b"hello world");
    assert!(seize(&["patch", &f, "0", "4a"]).status.success());
    assert_eq!(std::fs::read(&f).unwrap(), b"Jello world");
    assert!(seize(&["patch", &f, "end", "21", "--insert"])
        .status
        .success());
    assert_eq!(std::fs::read(&f).unwrap(), b"Jello world!");
    assert!(seize(&["patch", &f, "5", "--delete", "6"]).status.success());
    assert_eq!(std::fs::read(&f).unwrap(), b"Jello!");
    let out = dir.path().join("b");
    let to = out.to_string_lossy();
    assert!(seize(&["patch", &f, "0", "6a", "--out", &to])
        .status
        .success());
    assert_eq!(std::fs::read(&out).unwrap(), b"jello!");
    assert_eq!(std::fs::read(&f).unwrap(), b"Jello!");
    let past = seize(&["patch", &f, "100", "00"]);
    assert_eq!(past.status.code(), Some(2));
}

#[test]
fn inspect_and_as() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "a", &[0x34, 0x12, 0, 0]);
    let out = stdout(&seize(&["inspect", &f, "0"]));
    assert!(out.contains("u16              4660\n"), "{out}");
    let be = stdout(&seize(&["inspect", &f, "0", "-b", "--json"]));
    assert!(be.contains("\"u16\":\"13330\""), "{be}");
    assert!(be.contains("\"u64\":null"), "{be}");
    let c = stdout(&seize(&["as", "c", &f, "-n", "2"]));
    assert_eq!(c, "{ 0x34, 0x12 }\n");
    let b64 = stdout(&seize(&["as", "base64", &f]));
    assert_eq!(b64, "NBIAAA==\n");
}

#[test]
fn info_names_the_kind() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "a", b"\x89PNG\r\n\x1a\n\0\0");
    let out = stdout(&seize(&["info", &f, "--json"]));
    assert_eq!(
        out,
        "{\"extension\":\"png\",\"format\":\"png\",\"kind\":\"PNG image\",\"size\":10}\n"
    );
    let missing = seize(&["info", "/no/such/file"]);
    assert_eq!(missing.status.code(), Some(2));
}

/// A gzip header: a name, then eight bytes of body, the CRC and the length.
fn gzip() -> Vec<u8> {
    let mut b = vec![0x1f, 0x8b, 8, 0b1000, 0x78, 0x56, 0x34, 0x12, 0, 3];
    b.extend_from_slice(b"notes.txt\0");
    b.extend_from_slice(&[0xcb, 0x48, 0, 0, 0x20, 0x30, 0x3a, 0x36, 6, 0, 0, 0]);
    b
}

#[test]
fn parse_lists_fields_found_by_the_first_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "a.gz", &gzip());
    let out = seize(&["parse", &f]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "00000000        32  gzip: gzip");
    for want in [
        "00000003        1b      has_name: b1 = true",
        "00000004         4    mod_time: u4le = 305419896 (0x12345678)",
        "00000009         1    os: u1 = unix (3)",
    ] {
        assert!(lines.contains(&want), "{want:?} in {text}");
    }
    // One field, no levels in.
    let flags = stdout(&seize(&["parse", &f, "--field", "flags", "-d", "0"]));
    assert_eq!(flags, "00000003         1  flags: flags\n");
}

#[test]
fn parse_as_json() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "a.gz", &gzip());
    let out = stdout(&seize(&["parse", &f, "--json", "--field", "os"]));
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["format"], "gzip");
    assert_eq!(v["fields"]["path"], "os");
    assert_eq!(v["fields"]["offset"], 9);
    assert_eq!(v["fields"]["value"], 3);
    assert_eq!(v["fields"]["enum"], "unix");
    assert_eq!(v["fields"]["text"], "unix (3)");
    let field = |depth: &str| {
        let out = stdout(&seize(&["parse", &f, "--json", "-d", depth]));
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        v["fields"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == "flags")
            .unwrap()
            .clone()
    };
    assert!(
        field("1").get("fields").is_none(),
        "-d 1: the root's fields only"
    );
    let flags = field("2");
    let has_name = flags["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "has_name")
        .unwrap();
    assert_eq!(has_name["bits"], serde_json::json!([28, 29]));
    assert_eq!(has_name["value"], true);
}

#[test]
fn parse_with_a_format_named_or_a_ksy_file() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "data", &[1, 2, 3]);
    let ksy = file(
        dir.path(),
        "mine.ksy",
        b"meta: {id: mine}\nseq: [{id: a, type: u1}, {id: rest, size-eos: true}]",
    );
    let out = stdout(&seize(&["parse", &f, "--format", &ksy]));
    assert_eq!(
        out,
        "00000000         3  mine: mine\n00000000         1    a: u1 = 1\n00000001         2    rest: bytes = 02 03 (2 bytes)\n"
    );
    let gz = file(dir.path(), "x", &gzip());
    assert!(stdout(&seize(&["parse", &gz, "-f", "gzip", "-d", "0"])).contains("gzip: gzip"));
}

#[test]
fn parse_marks_fields_read_from_decoded_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "data", &[0xfe, 0xfd, 9]);
    let ksy = file(
        dir.path(),
        "x.ksy",
        b"meta: {id: x}\nseq:\n  - {id: a, size: 2, type: pair, process: xor(0xff)}\n  - {id: c, type: u1}\ntypes:\n  pair:\n    seq: [{id: n, type: u1}, {id: m, type: u1}]\n",
    );
    let out = stdout(&seize(&["parse", &f, "-f", &ksy]));
    assert_eq!(
        out,
        "00000000         3  x: x\n00000000         2    a: pair (xor)\n      +0         1      n: u1 = 1\n      +1         1      m: u1 = 2\n00000002         1    c: u1 = 9\n"
    );
    let json: serde_json::Value = serde_json::from_str(&stdout(&seize(&[
        "parse", &f, "-f", &ksy, "--json", "--field", "a.m",
    ])))
    .unwrap();
    assert_eq!(json["fields"]["decoded_from"], "a");
    assert_eq!(json["fields"]["offset"], 1);
}

#[test]
fn formats_lists_the_built_in_ones() {
    let out = stdout(&seize(&["formats"]));
    assert!(
        out.lines()
            .any(|l| l.starts_with("png ") && l.ends_with("[built-in]")),
        "{out}"
    );
    let json = stdout(&seize(&["formats", "--json"]));
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(v
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["id"] == "elf" && f["license"] == "CC0-1.0"));
}
