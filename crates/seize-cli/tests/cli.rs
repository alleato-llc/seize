//! The `seize` binary, run as a person or a script runs it.

use std::path::Path;
use std::process::{Command, Output};

fn seize(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_seize"))
        .args(args)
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
        "{\"extension\":\"png\",\"kind\":\"PNG image\",\"size\":10}\n"
    );
    let missing = seize(&["info", "/no/such/file"]);
    assert_eq!(missing.status.code(), Some(2));
}
