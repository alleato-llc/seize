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
