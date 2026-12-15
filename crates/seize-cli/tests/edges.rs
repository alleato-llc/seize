//! The `seize` binary given what it should refuse, and the ends of what it
//! takes.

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

fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).unwrap()
}

fn stderr(o: &Output) -> String {
    String::from_utf8(o.stderr.clone()).unwrap()
}

fn file(dir: &Path, name: &str, bytes: &[u8]) -> String {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

/// Refused with exit code 2 and a message containing `says`.
fn refused(o: &Output, says: &str) {
    assert_eq!(o.status.code(), Some(2), "stderr: {}", stderr(o));
    assert!(
        stderr(o).contains(says),
        "wanted {says:?} in {:?}",
        stderr(o)
    );
    assert!(o.stdout.is_empty(), "nothing on stdout: {:?}", stdout(o));
}

#[test]
fn no_command_or_an_unknown_one_is_a_usage_error() {
    refused(&seize(&[]), "Usage");
    refused(&seize(&["frobnicate"]), "unrecognized subcommand");
}

#[test]
fn dump_width_is_one_to_sixty_four() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "a", &[0xab; 70]);
    refused(&seize(&["dump", &f, "-w", "0"]), "width is 1 to 64");
    refused(&seize(&["dump", &f, "-w", "65"]), "width is 1 to 64");
    let one = seize(&["dump", &f, "-w", "1", "-n", "2", "--color", "never"]);
    assert_eq!(stdout(&one), "00000000  ab  |.|\n00000001  ab  |.|\n");
    let wide = seize(&["dump", &f, "-w", "64", "--color", "never"]);
    assert_eq!(stdout(&wide).lines().count(), 2);
}

#[test]
fn dump_ranges_at_and_past_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "a", b"0123456789");
    refused(&seize(&["dump", &f, "-s", "11"]), "past the end");
    refused(&seize(&["dump", &f, "-s", "1 +"]), "ends too soon");
    refused(&seize(&["dump", &f, "-n", "zz"]), "not a number");
    // At the end: nothing to show, and that is fine.
    let at_end = seize(&["dump", &f, "-s", "end"]);
    assert!(at_end.status.success() && at_end.stdout.is_empty());
    let none = seize(&["dump", &f, "-n", "0"]);
    assert!(none.status.success() && none.stdout.is_empty());
    // A length past the end is cut to it.
    let cut = seize(&["dump", &f, "-s", "8", "-n", "100", "--color", "never"]);
    assert!(
        stdout(&cut).starts_with("00000008  38 39  "),
        "{}",
        stdout(&cut)
    );
    let last = seize(&["dump", &f, "-s", "end-1", "--color", "never"]);
    assert!(stdout(&last).ends_with("|9|\n"));
}

#[test]
fn an_empty_file_dumps_nothing_and_finds_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "empty", b"");
    let dump = seize(&["dump", &f]);
    assert!(dump.status.success() && dump.stdout.is_empty());
    assert_eq!(seize(&["find", &f, "00"]).status.code(), Some(1));
    let info = seize(&["info", &f, "--json"]);
    assert_eq!(
        stdout(&info),
        "{\"extension\":null,\"format\":null,\"kind\":null,\"size\":0}\n"
    );
    refused(&seize(&["inspect", &f, "0"]), "past the last byte");
    let a = seize(&["as", "hex", &f]);
    assert_eq!(stdout(&a), "\n");
}

#[test]
fn folders_and_missing_files_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().to_string_lossy().into_owned();
    refused(&seize(&["dump", &d]), "folder");
    refused(&seize(&["info", "/no/such/file"]), "cannot open");
    refused(
        &seize(&["patch", "/no/such/file", "0", "00"]),
        "cannot open",
    );
    refused(&seize(&["diff", &d, &d]), "folder");
}

#[test]
fn find_refuses_bad_patterns_and_mixed_flags() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "a", b"aaaa");
    refused(&seize(&["find", &f, "?? ??"]), "matches everywhere");
    refused(&seize(&["find", &f, "6?"]), "only as '??'");
    refused(&seize(&["find", &f, "", "--text"]), "nothing to find");
    refused(
        &seize(&["find", &f, "a", "--text", "--utf16"]),
        "cannot be used with",
    );
    // The limit stops it, and says so on stderr.
    let capped = seize(&["find", &f, "a", "--text", "--limit", "2"]);
    assert!(capped.status.success());
    assert_eq!(stdout(&capped), "00000000\n00000001\n");
    assert!(stderr(&capped).contains("stopped at 2"));
    let json = seize(&["find", &f, "a", "-t", "-l", "2", "--json"]);
    assert!(stdout(&json).contains("\"more\":true"));
    let wide = file(dir.path(), "w", b"H\0i\0");
    assert_eq!(
        stdout(&seize(&["find", &wide, "Hi", "--utf16"])),
        "00000000\n"
    );
}

#[test]
fn diff_with_a_limit_says_there_is_more() {
    let dir = tempfile::tempdir().unwrap();
    let a = file(dir.path(), "a", b"a.b.c");
    let b = file(dir.path(), "b", b"x.y.z");
    let out = seize(&["diff", &a, &b, "--limit", "1"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stdout(&out).ends_with("... and more (--limit)\n"),
        "{}",
        stdout(&out)
    );
    let json = seize(&["diff", &a, &b, "-l", "1", "--json"]);
    assert!(stdout(&json).contains("\"more\":true"));
    // Long runs show their first sixteen bytes.
    let x = file(dir.path(), "x", &[0; 20]);
    let y = file(dir.path(), "y", &[1; 20]);
    let long = stdout(&seize(&["diff", &x, &y]));
    assert!(
        long.contains("00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 ...\n"),
        "{long}"
    );
}

#[test]
fn patch_refuses_and_leaves_the_file_alone() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "a", b"abc");
    let unchanged = |f: &str| assert_eq!(std::fs::read(f).unwrap(), b"abc");
    refused(&seize(&["patch", &f, "0", ""]), "no bytes");
    refused(&seize(&["patch", &f, "0", "zz"]), "not a hex digit");
    refused(&seize(&["patch", &f, "0", "a"]), "odd number");
    refused(&seize(&["patch", &f, "4", "00"]), "past the end");
    refused(
        &seize(&["patch", &f, "1", "--delete", "3"]),
        "runs past the end",
    );
    refused(&seize(&["patch", &f, "0"]), "required");
    refused(
        &seize(&["patch", &f, "0", "00", "-i", "-d", "1"]),
        "cannot be used with",
    );
    let missing = dir.path().join("no").join("out.bin");
    refused(
        &seize(&["patch", &f, "0", "00", "--out", &missing.to_string_lossy()]),
        "cannot write",
    );
    unchanged(&f);
}

#[test]
fn patch_at_the_end_appends_and_deleting_to_the_end_is_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "a", b"abc");
    assert!(seize(&["patch", &f, "end", "64"]).status.success());
    assert_eq!(std::fs::read(&f).unwrap(), b"abcd");
    assert!(seize(&["patch", &f, "1", "--delete", "end-1"])
        .status
        .success());
    assert_eq!(std::fs::read(&f).unwrap(), b"a");
    assert!(seize(&["patch", &f, "0", "--delete", "0"]).status.success());
    assert_eq!(std::fs::read(&f).unwrap(), b"a");
}

#[test]
fn inspect_at_the_last_byte_reads_what_fits() {
    let dir = tempfile::tempdir().unwrap();
    let f = file(dir.path(), "a", &[1, 2, 0xff]);
    let out = stdout(&seize(&["inspect", &f, "end-1"]));
    assert!(out.contains("u8               255\n"), "{out}");
    assert!(out.contains("u16              -\n"), "{out}");
    refused(&seize(&["inspect", &f, "end"]), "past the last byte");
    // A leading minus is an offset, not a flag.
    refused(&seize(&["inspect", &f, "-1"]), "before the start");
    refused(&seize(&["dump", &f, "-s", "-4"]), "before the start");
    refused(&seize(&["dump", &f, "-n", "-1"]), "before the start");
    refused(&seize(&["patch", &f, "-1", "00"]), "before the start");
}

#[test]
fn as_refuses_more_than_64_mib_unless_asked_for_less() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big");
    let big = std::fs::File::create(&path).unwrap();
    big.set_len((64 << 20) + 1).unwrap();
    let f = path.to_string_lossy().into_owned();
    refused(&seize(&["as", "hex", &f]), "pass --length");
    assert_eq!(stdout(&seize(&["as", "hex", &f, "-n", "2"])), "0000\n");
    assert!(seize(&["as", "hex", &f, "-s", "end-64m"]).status.success());
    refused(&seize(&["as", "nope", &f]), "invalid value");
}

#[test]
fn parse_refusals_and_files_no_format_fits() {
    let dir = tempfile::tempdir().unwrap();
    let text = file(dir.path(), "notes.txt", b"just text");
    let none = seize(&["parse", &text]);
    assert_eq!(none.status.code(), Some(1), "no format fits: not found");
    assert!(stderr(&none).contains("no format fits"));
    assert!(none.stdout.is_empty());
    let empty = file(dir.path(), "empty", b"");
    assert_eq!(seize(&["parse", &empty]).status.code(), Some(1));
    refused(&seize(&["parse", &text, "-f", "nope"]), "no format 'nope'");
    let bad = file(
        dir.path(),
        "bad.ksy",
        b"meta: {id: x}\nseq: [{id: a, type: u3}]",
    );
    refused(
        &seize(&["parse", &text, "-f", &bad]),
        "seq[0].type: 'u3' is not a size Kaitai has",
    );
    refused(
        &seize(&["parse", &text, "-f", "/no/such.ksy"]),
        "cannot read /no/such.ksy",
    );
    refused(
        &seize(&["parse", "/no/such/file", "-f", "png"]),
        "cannot open",
    );
    let gz = file(dir.path(), "a.gz", &[0x1f, 0x8b, 8, 0]);
    refused(
        &seize(&["parse", &gz, "--field", "nowhere"]),
        "no field 'nowhere'",
    );
}

#[test]
fn parse_marks_problems_and_says_how_many() {
    let dir = tempfile::tempdir().unwrap();
    // A gzip header cut short after its flags.
    let gz = file(dir.path(), "a.gz", &[0x1f, 0x8b, 8, 0, 1]);
    let out = seize(&["parse", &gz]);
    assert!(out.status.success());
    assert!(
        stdout(&out).contains("mod_time: u4le  ! needs 4 bytes, but only 1 left"),
        "{}",
        stdout(&out)
    );
    assert!(
        stderr(&out).contains("1 field has a problem (marked !)"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_broken_format_of_your_own_is_skipped_with_why() {
    let dir = tempfile::tempdir().unwrap();
    file(dir.path(), "broken.ksy", b"meta: {id: Broken}");
    file(
        dir.path(),
        "mine.ksy",
        b"meta: {id: mine}\nseq: [{id: a, type: u1}]",
    );
    let out = Command::new(env!("CARGO_BIN_EXE_seize"))
        .args(["formats"])
        .env("SEIZE_FORMATS", dir.path())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        stderr(&out).contains("skipping a format:"),
        "{}",
        stderr(&out)
    );
    assert!(stderr(&out).contains("broken.ksy: meta.id: 'Broken' is not an id"));
    let mine = dir.path().join("mine.ksy");
    let listed = stdout(&out);
    let line = listed
        .lines()
        .find(|l| l.starts_with("mine "))
        .expect("mine is listed");
    assert!(line.ends_with(&format!("[{}]", mine.display())), "{line}");
}
