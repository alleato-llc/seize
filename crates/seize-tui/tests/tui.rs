//! The terminal editor end to end: open, edit, find, copy, save, quit.

mod common;

use common::Session;
use ratatui::crossterm::event::KeyCode;
use seize_core::search::Query;
use seize_core::{Mode, Pane};
use seize_tui::app::Prompt;

#[test]
fn it_shows_the_file_as_rows_with_an_inspector() {
    let mut s = Session::with(b"Hello, world!\n\0\xffMore");
    let screen = s.screen(120, 30);
    assert!(screen[0].contains("seize \u{2014} a.bin"), "{}", screen[0]);
    assert!(
        screen[2].starts_with(
            "00000000  48 65 6c 6c 6f 2c 20 77  6f 72 6c 64 21 0a 00 ff  |Hello, world!...|"
        ),
        "{}",
        screen[2]
    );
    assert!(
        screen[3].starts_with("00000010  4d 6f 72 65"),
        "{}",
        screen[3]
    );
    assert!(s.shows("Inspector (LE)"));
    assert!(s.shows("u8       72"));
    // The status line says the file opened, then where the cursor is.
    assert!(s.shows("Opened "));
    s.press(KeyCode::Right);
    assert!(s.shows("0x1 (1)"));
    assert!(s.shows("^S save"));
    assert!(
        s.screen(120, 30)[29].trim_end().ends_with("^E endian"),
        "the keys fit 120 columns"
    );
}

#[test]
fn typing_hex_and_saving() {
    let mut s = Session::with(b"hello");
    s.type_text("4a");
    assert_eq!(s.bytes(), b"Jello");
    assert!(s.shows("a.bin \u{2022}"));
    s.ctrl('s');
    assert_eq!(std::fs::read(s.path("a.bin")).unwrap(), b"Jello");
    assert!(!s.app.editor.doc().is_dirty());
    assert!(s.shows("Saved"));
}

#[test]
fn insert_mode_text_column_and_undo() {
    let mut s = Session::with(b"ac");
    s.ctrl('r');
    assert_eq!(s.app.editor.mode(), Mode::Insert);
    s.press(KeyCode::Tab);
    assert_eq!(s.app.editor.pane(), Pane::Text);
    s.press(KeyCode::Right);
    s.type_text("b");
    assert_eq!(s.bytes(), b"abc");
    s.press(KeyCode::Backspace);
    assert_eq!(s.bytes(), b"ac");
    s.ctrl('z');
    assert_eq!(s.bytes(), b"abc");
    s.ctrl('y');
    assert_eq!(s.bytes(), b"ac");
    s.press(KeyCode::Insert);
    assert_eq!(s.app.editor.mode(), Mode::Overwrite);
}

#[test]
fn find_next_previous_and_kinds() {
    let mut s = Session::with(b"..MZ....mz..");
    s.ctrl('f');
    assert_eq!(s.app.prompt, Some(Prompt::Find));
    assert!(s.shows("Find Hex"));
    s.answer("4d 5a");
    assert_eq!(s.app.editor.selection(), Some(2..4));
    s.ctrl('n');
    assert!(s.shows("wrapped round"));
    // Text, either case.
    s.ctrl('f');
    assert_eq!(s.app.input, "4d 5a", "the last search is there to edit");
    s.press(KeyCode::Tab);
    assert_eq!(s.app.query, Query::Text);
    assert!(s.shows("Find Text (Tab: kind, either case (^T))"));
    for _ in 0..5 {
        s.press(KeyCode::Backspace);
    }
    s.answer("MZ");
    assert_eq!(s.app.editor.selection(), Some(8..10));
    s.ctrl('p');
    assert_eq!(s.app.editor.selection(), Some(2..4));
    s.press(KeyCode::F(3));
    assert_eq!(s.app.editor.selection(), Some(8..10));
    s.shift(KeyCode::F(3));
    assert_eq!(s.app.editor.selection(), Some(2..4));
    // Exact case: only the capitals.
    s.ctrl('f');
    s.app.handle_key(ratatui::crossterm::event::KeyEvent::new(
        KeyCode::Char('t'),
        ratatui::crossterm::event::KeyModifiers::CONTROL,
    ));
    assert!(!s.app.ignore_case);
    s.press(KeyCode::Enter);
    s.ctrl('n');
    assert_eq!(s.app.editor.selection(), Some(2..4), "mz no longer matches");
}

#[test]
fn go_to_moves_and_scrolls() {
    let mut s = Session::with(&[0; 4096]);
    s.screen(120, 20);
    s.ctrl('g');
    s.answer("end - 16");
    assert_eq!(s.app.editor.cursor(), 4080);
    let screen = s.screen(120, 20);
    assert!(
        screen.iter().any(|l| l.starts_with("00000ff0")),
        "the cursor's row shows"
    );
}

#[test]
fn copy_paste_and_copy_as() {
    let mut s = Session::with(b"ABCD");
    s.shift(KeyCode::Right);
    s.ctrl('c');
    assert_eq!(s.app.clipboard.as_deref(), Some("41 42"));
    assert_eq!(s.app.outbox, ["41 42"]);
    s.press(KeyCode::Right);
    s.ctrl('v');
    assert_eq!(s.bytes(), b"ABAB");
    s.ctrl('a');
    s.ctrl('k');
    s.answer("rust");
    assert_eq!(s.app.clipboard.as_deref(), Some("[0x41, 0x42, 0x41, 0x42]"));
    assert_eq!(
        seize_tui::osc52("hi"),
        "\x1b]52;c;aGk=\x07",
        "the terminal's clipboard gets base64"
    );
    // A paste from the terminal goes in as the column reads it.
    s.press(KeyCode::Home);
    s.app.handle_paste("7a 7a");
    assert_eq!(s.bytes(), b"zzAB");
}

#[test]
fn cut_in_insert_mode() {
    let mut s = Session::with(b"abcd");
    s.ctrl('r');
    s.shift(KeyCode::Right);
    s.ctrl('x');
    assert_eq!(s.bytes(), b"cd");
    assert_eq!(s.app.clipboard.as_deref(), Some("61 62"));
}

#[test]
fn quitting_asks_only_about_unsaved_changes() {
    let mut s = Session::with(b"x");
    s.ctrl('q');
    assert!(s.app.should_quit());

    let mut s = Session::with(b"x");
    s.type_text("00");
    s.ctrl('q');
    assert!(!s.app.should_quit());
    assert!(s.shows("a.bin has unsaved changes. s: save and quit, d: discard, Esc: cancel"));
    s.press(KeyCode::Esc);
    assert!(!s.app.should_quit() && s.app.prompt.is_none());
    s.ctrl('q');
    s.press(KeyCode::Char('s'));
    assert!(s.app.should_quit());
    assert_eq!(std::fs::read(s.path("a.bin")).unwrap(), b"\0");

    let mut s = Session::with(b"x");
    s.type_text("00");
    s.ctrl('q');
    s.press(KeyCode::Char('d'));
    assert!(s.app.should_quit());
    assert_eq!(std::fs::read(s.path("a.bin")).unwrap(), b"x");
}

#[test]
fn opening_another_file_asks_first() {
    let mut s = Session::with(b"one");
    let other = s.path("b.bin");
    std::fs::write(&other, b"two").unwrap();
    s.type_text("00");
    s.ctrl('o');
    assert!(s.shows("s: save and open"));
    s.press(KeyCode::Char('d'));
    assert_eq!(s.app.prompt, Some(Prompt::Open));
    s.answer(&other.to_string_lossy());
    assert_eq!(s.bytes(), b"two");
    assert!(s.shows("seize \u{2014} b.bin"));
}

#[test]
fn a_new_document_is_saved_as_a_name() {
    let mut s = Session::new();
    s.type_text("cafe");
    s.ctrl('s');
    assert_eq!(s.app.prompt, Some(Prompt::SaveAs));
    let path = s.path("new.bin");
    s.answer(&path.to_string_lossy());
    assert_eq!(std::fs::read(&path).unwrap(), [0xca, 0xfe]);
    assert!(s.shows("seize \u{2014} new.bin"));
}

#[test]
fn width_and_endian() {
    let mut s = Session::with(&[0x34, 0x12, 0, 0]);
    assert!(s.shows("u16      4660"));
    s.ctrl('e');
    assert!(s.shows("Inspector (BE)"));
    assert!(s.shows("u16      13330"));
    for expected in [24, 32, 8, 16] {
        s.ctrl('w');
        assert_eq!(s.app.editor.width(), expected);
    }
}

/// A gzip header naming `notes.txt`, then a body, its CRC and length.
fn gzip() -> Vec<u8> {
    let mut b = vec![0x1f, 0x8b, 8, 0b1000, 0x78, 0x56, 0x34, 0x12, 0, 3];
    b.extend_from_slice(b"notes.txt\0");
    b.extend_from_slice(&[0xcb, 0x48, 0, 0, 0x20, 0x30, 0x3a, 0x36, 6, 0, 0, 0]);
    b
}

#[test]
fn the_fields_follow_the_cursor() {
    let mut s = Session::with_fields("a.gz", &gzip());
    assert!(
        s.shows("^T fields"),
        "the inspector says how to see the fields"
    );
    s.ctrl('t');
    assert!(s.shows(" Fields: gzip "));
    assert!(s.shows("magic = 1f 8b (2 bytes)"));
    // The field at the cursor is picked, and what it is is said below.
    s.app.editor.move_to(5, false);
    s.press(KeyCode::Right);
    let screen = s.screen(120, 30);
    assert!(
        screen
            .iter()
            .any(|l| l.contains("u4le  \u{00b7}  4 bytes at 0x4")),
        "{screen:#?}"
    );
    assert!(screen
        .iter()
        .any(|l| l.contains("mod_time = 305419896 (0x12345678)")));
    // Inside a struct: it opens, and a bit field says which bits.
    s.app.editor.move_to(3, false);
    s.press(KeyCode::Esc);
    assert!(s.shows("\u{25be} flags"));
    assert!(s.shows("1 bit at 0x3.7"), "the last of flags' bits");
    s.ctrl('t');
    assert!(s.shows("Inspector (LE)"));
}

#[test]
fn alt_arrows_go_field_to_field_and_ctrl_l_selects_one() {
    let mut s = Session::with_fields("a.gz", &gzip());
    s.alt_key(KeyCode::Down);
    assert_eq!(s.app.editor.cursor(), 2, "compression_method");
    s.alt_key(KeyCode::Down);
    s.alt_key(KeyCode::Down);
    assert_eq!(s.app.editor.cursor(), 4, "mod_time, past the flags' bits");
    s.alt_key(KeyCode::Up);
    assert_eq!(s.app.editor.cursor(), 3);
    s.app.editor.move_to(5, false);
    s.press(KeyCode::Esc);
    s.ctrl('l');
    assert_eq!(s.app.editor.selection(), Some(4..8));
    assert!(s.shows("mod_time: 4 bytes at 0x4"));
    // Again on a bit field: the struct around it.
    s.app.editor.move_to(3, false);
    s.press(KeyCode::Esc);
    s.ctrl('l');
    assert_eq!(s.app.editor.selection(), Some(3..4));
    s.ctrl('l');
    assert!(s.shows("flags: 1 byte at 0x3"), "{:#?}", s.screen(120, 30));
    // Pressed on, it keeps widening, never back.
    s.ctrl('l');
    assert!(s.shows("flags: 1 byte at 0x3"));
    // A copy of the selected field copies its bytes.
    s.app.editor.move_to(4, false);
    s.press(KeyCode::Esc);
    s.ctrl('l');
    s.ctrl('c');
    assert_eq!(s.app.clipboard.as_deref(), Some("78 56 34 12"));
}

#[test]
fn an_edit_reads_the_fields_again() {
    let mut s = Session::with_fields("a.gz", &gzip());
    s.ctrl('t');
    s.app.editor.move_to(9, false);
    s.press(KeyCode::Esc);
    assert!(s.shows("os = unix (3)"));
    s.type_text("0b");
    assert!(s.shows("os = ntfs (11)"), "read again after the edit");
    s.ctrl('z');
    assert!(s.shows("os = unix (3)"), "undo reads them again too");
}

#[test]
fn a_big_tree_is_read_again_once_typing_pauses() {
    use seize_core::structure::{Formats, PAUSE};
    use std::time::Instant;
    let ksy = tempfile::tempdir().unwrap();
    let path = ksy.path().join("many.ksy");
    std::fs::write(
        &path,
        "meta: {id: many}\nseq: [{id: b, type: u1, repeat: eos}]\n",
    )
    .unwrap();
    let mut formats = Formats::new();
    formats.load_file(&path).unwrap();
    let mut s = Session::with_formats(formats, "data", &[0; 6000]);
    s.ctrl('t');
    s.ctrl('d');
    s.answer("many");
    assert!(s.shows("[0] = 0"));
    assert_eq!(s.app.fields_due(Instant::now()), None);
    s.type_text("ff");
    assert!(s.shows("[0] = 0"), "6000 fields: held back while typing");
    assert!(s.app.fields_due(Instant::now()).is_some());
    s.app.tick(Instant::now() + PAUSE);
    assert!(s.shows("[0] = 255 (0xff)"), "{:#?}", s.screen(120, 30));
    assert_eq!(s.app.fields_due(Instant::now()), None);
    // Selecting a field reads them first.
    s.app.editor.move_to(0, false);
    s.type_text("01");
    s.app.editor.move_to(0, false);
    s.press(KeyCode::Esc);
    s.ctrl('l');
    assert!(s.shows("[0] = 1"));
}

#[test]
fn a_format_can_be_named() {
    let mut s = Session::with_fields("data", &[1, 2, 3, 4]);
    s.ctrl('t');
    assert!(s.shows("No format fits this file"));
    let ksy = s.path("pair.ksy");
    std::fs::write(
        &ksy,
        "meta: {id: pair, endian: be}\nseq: [{id: a, type: u2}, {id: b, type: u2}]",
    )
    .unwrap();
    s.ctrl('d');
    assert_eq!(s.app.prompt, Some(Prompt::Format));
    s.answer(&ksy.to_string_lossy());
    assert!(s.shows("Fields read as pair"));
    assert!(s.shows(" Fields: pair "));
    assert!(s.shows("b = 772 (0x304)"));
    // Empty: from the file again, which no format fits.
    s.ctrl('d');
    for _ in 0..4 {
        s.press(KeyCode::Backspace);
    }
    s.answer("");
    assert_eq!(s.app.refusal(), Some("No format fits this file"));
}
