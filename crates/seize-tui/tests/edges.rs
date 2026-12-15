//! The terminal editor at its edges: terminals too small for it, empty and
//! large files, refusals, and keys that should do nothing.

mod common;

use common::Session;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use seize_tui::app::Prompt;
use seize_tui::ui;

#[test]
fn any_terminal_size_draws_even_one_too_small_to_use() {
    let mut s = Session::with(&[0x41; 1000]);
    s.shift(KeyCode::Right);
    for (w, h) in [
        (1, 1),
        (2, 2),
        (10, 3),
        (40, 4),
        (40, 6),
        (80, 24),
        (300, 100),
    ] {
        let screen = s.screen(w, h);
        assert_eq!(screen.len(), h as usize);
    }
    assert_eq!(ui::rows_fit(0), 1);
    assert_eq!(ui::rows_fit(5), 1);
    assert_eq!(ui::rows_fit(30), 26);
}

#[test]
fn the_inspector_shows_only_when_there_is_room() {
    let mut s = Session::with(&[0; 64]);
    let need = ui::grid_columns(16, 8) + ui::INSPECTOR + 1;
    assert!(s.screen(need, 30).iter().any(|l| l.contains("Inspector")));
    assert!(!s
        .screen(need - 1, 30)
        .iter()
        .any(|l| l.contains("Inspector")));
    // At 32 bytes a row it needs more room.
    s.ctrl('w');
    s.ctrl('w');
    assert_eq!(s.app.editor.width(), 32);
    assert!(!s.screen(need, 30).iter().any(|l| l.contains("Inspector")));
}

#[test]
fn an_empty_file_shows_one_row_to_type_on() {
    let mut s = Session::with(b"");
    let screen = s.screen(120, 10);
    assert!(screen[2].starts_with("00000000"), "{}", screen[2]);
    // No second row in the grid (the inspector runs down its right).
    let grid: String = screen[3]
        .chars()
        .take(ui::grid_columns(16, 8) as usize)
        .collect();
    assert!(grid.trim().is_empty(), "{screen:#?}");
    assert!(s.shows("0 B"));
    s.type_text("ff");
    assert_eq!(s.bytes(), [0xff]);
    // Select all on nothing, then copy: refused, not a crash.
    let mut empty = Session::with(b"");
    empty.ctrl('a');
    empty.ctrl('c');
    assert_eq!(empty.app.refusal(), Some("Nothing to copy"));
    assert!(empty.app.outbox.is_empty());
}

#[test]
fn a_large_file_draws_only_the_rows_on_screen_and_pages_to_the_end() {
    let mut s = Session::with(&vec![0x5a; 10 << 20]);
    let screen = s.screen(120, 30);
    assert_eq!(s.app.view.fits, 26);
    assert!(screen[27].starts_with("00000190"), "{}", screen[27]);
    s.app
        .handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::CONTROL));
    assert_eq!(s.app.editor.cursor(), 10 << 20);
    let screen = s.screen(120, 30);
    assert!(
        screen[27].starts_with("00a00000"),
        "the row past the end: {}",
        screen[27]
    );
    s.press(KeyCode::PageDown);
    assert_eq!(s.app.editor.cursor(), 10 << 20, "stops at the end");
    s.app
        .handle_key(KeyEvent::new(KeyCode::Home, KeyModifiers::CONTROL));
    assert_eq!((s.app.editor.cursor(), s.app.view.top), (0, 0));
    s.press(KeyCode::PageUp);
    assert_eq!(s.app.editor.cursor(), 0);
}

#[test]
fn offsets_widen_for_files_past_four_gib() {
    // Only the offset digits depend on the length; checked in the core.
    assert_eq!(seize_core::dump::offset_digits((1 << 32) + 1), 9);
    assert!(ui::grid_columns(16, 9) == ui::grid_columns(16, 8) + 1);
}

#[test]
fn prompts_refuse_what_they_cannot_use() {
    let mut s = Session::with(b"abc");
    s.ctrl('k');
    s.answer("cobol");
    assert!(s
        .app
        .refusal()
        .unwrap()
        .starts_with("'cobol' is not a way to copy"));
    s.ctrl('g');
    s.answer("end + 1");
    assert!(s.app.refusal().unwrap().contains("past the end"));
    s.ctrl('g');
    s.answer("");
    assert_eq!(s.app.refusal(), Some("nothing to go to"));
    s.ctrl('o');
    s.answer("/no/such/file");
    assert!(s.app.refusal().unwrap().starts_with("Could not open"));
    assert_eq!(s.bytes(), b"abc", "what was open stays");
    s.ctrl('o');
    s.answer("   ");
    assert_eq!(s.bytes(), b"abc", "an empty name opens nothing");
    // A bad search keeps the prompt open with what was typed.
    s.ctrl('f');
    s.answer("4d5");
    assert_eq!(s.app.prompt, Some(Prompt::Find));
    assert_eq!(s.app.input, "4d5");
    assert!(s.app.refusal().unwrap().contains("odd number"));
    s.press(KeyCode::Esc);
    assert_eq!(s.app.prompt, None);
    assert_eq!(s.app.status, None, "Escape clears the complaint too");
}

#[test]
fn shortcuts_with_nothing_to_act_on() {
    let mut s = Session::with(b"abc");
    s.ctrl('n');
    assert_eq!(s.app.refusal(), Some("Nothing to find yet: Ctrl+F"));
    s.ctrl('z');
    assert_eq!(s.app.refusal(), Some("Nothing to undo"));
    s.ctrl('y');
    assert_eq!(s.app.refusal(), Some("Nothing to redo"));
    s.ctrl('v');
    assert!(s.app.refusal().unwrap().starts_with("Nothing copied yet"));
    s.ctrl('x');
    assert!(s.app.refusal().unwrap().contains("Overwrite"));
    s.press(KeyCode::Delete);
    assert!(s.app.refusal().unwrap().contains("Overwrite"));
    s.ctrl('r');
    s.ctrl('x');
    assert_eq!(s.app.refusal(), Some("nothing is selected"));
    assert_eq!(s.bytes(), b"abc");
}

#[test]
fn keys_that_should_do_nothing_do_nothing() {
    let mut s = Session::with(b"abc");
    s.alt('a');
    s.ctrl('j');
    s.press(KeyCode::F(5));
    s.press(KeyCode::Null);
    s.type_text(" ");
    assert_eq!(s.bytes(), b"abc");
    assert_eq!(s.app.status, None, "a space is no complaint");
    s.type_text("q");
    assert!(s.app.refusal().unwrap().contains("not a hex digit"));
    assert!(!s.app.editor.doc().is_dirty());
}

#[test]
fn the_prompt_takes_text_and_ignores_the_rest() {
    let mut s = Session::with(b"abc");
    s.ctrl('g');
    s.press(KeyCode::Backspace);
    assert_eq!(s.app.input, "", "backspace on nothing is nothing");
    s.ctrl('z');
    s.press(KeyCode::Tab);
    s.press(KeyCode::Left);
    assert_eq!(s.app.input, "");
    assert_eq!(s.app.prompt, Some(Prompt::GoTo));
    // A paste lands in the prompt, without its trailing newline.
    s.app.handle_paste("0x2\n");
    assert_eq!(s.app.input, "0x2");
    s.press(KeyCode::Enter);
    assert_eq!(s.app.editor.cursor(), 2);
    assert_eq!(s.bytes(), b"abc", "nothing reached the document");
}

#[test]
fn the_unsaved_question_takes_only_its_answers() {
    let mut s = Session::with(b"x");
    s.type_text("00");
    s.ctrl('q');
    s.type_text("zx");
    s.app.handle_paste("d");
    assert!(!s.app.should_quit(), "only s, d or Escape answer");
    assert!(matches!(s.app.prompt, Some(Prompt::Unsaved(_))));
    s.press(KeyCode::Char('c'));
    assert_eq!(s.app.prompt, None);
}

#[test]
fn saving_an_untitled_document_from_the_question_asks_for_a_name_first() {
    let mut s = Session::new();
    s.type_text("00");
    s.ctrl('q');
    s.press(KeyCode::Char('s'));
    assert!(!s.app.should_quit());
    assert!(s.app.refusal().unwrap().contains("no file yet"));
    s.ctrl('s');
    s.answer("");
    assert_eq!(s.app.refusal(), Some("No file name: nothing saved"));
    assert!(s.app.editor.doc().is_dirty());
}

#[cfg(unix)]
#[test]
fn a_failed_save_does_not_quit() {
    use std::os::unix::fs::PermissionsExt;
    let mut s = Session::with(b"abc");
    s.type_text("00");
    let dir = s.dir.path().to_path_buf();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    s.ctrl('q');
    s.press(KeyCode::Char('s'));
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!s.app.should_quit(), "a save that failed must not quit");
    assert!(s.app.refusal().unwrap().starts_with("Could not save"));
    assert_eq!(std::fs::read(dir.join("a.bin")).unwrap(), b"abc");
}

#[test]
fn a_half_typed_byte_and_the_cursor_past_the_end_draw() {
    let mut s = Session::with(&[0x12; 16]);
    s.type_text("f");
    assert!(s.app.editor.half_typed());
    let screen = s.screen(120, 10);
    assert!(screen[2].starts_with("00000000  f2 12"), "{}", screen[2]);
    s.app
        .handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::CONTROL));
    let screen = s.screen(120, 10);
    assert!(
        screen[3].starts_with("00000010"),
        "the row to append on: {}",
        screen[3]
    );
    s.press(KeyCode::Tab);
    s.screen(120, 10);
}

#[test]
fn a_selection_narrower_than_a_type_is_read_from_its_start() {
    let mut s = Session::with(&[7, 0, 0, 0, 9]);
    s.shift(KeyCode::Right);
    assert!(s.shows("at 0x0, 2 selected"));
    let u32 = s
        .app
        .editor
        .inspect()
        .into_iter()
        .find(|r| r.name == "u32")
        .unwrap();
    assert_eq!((u32.value.as_deref(), u32.beyond), (Some("7"), true));
}

#[test]
fn copying_too_much_is_refused() {
    let limit = seize_core::copy::CLIPBOARD_LIMIT as usize;
    let mut s = Session::with(&vec![0; limit + 1]);
    s.ctrl('a');
    s.ctrl('c');
    assert!(s.app.refusal().unwrap().contains("too much to copy"));
    s.ctrl('k');
    s.answer("c");
    assert!(s.app.refusal().unwrap().contains("too much to copy"));
    assert!(s.app.outbox.is_empty() && s.app.clipboard.is_none());
}

#[test]
fn a_paste_that_is_not_hex_in_the_hex_column_is_refused() {
    let mut s = Session::with(b"ab");
    s.app.handle_paste("hello");
    assert!(s.app.refusal().unwrap().contains("not hex"));
    s.app.handle_paste("");
    assert!(s.app.refusal().unwrap().contains("empty"));
    assert_eq!(s.bytes(), b"ab");
}

#[test]
fn the_fields_at_any_terminal_size_and_with_no_format() {
    let mut s = Session::with_fields("a.bin", &[0x41; 1000]);
    s.ctrl('t');
    for (w, h) in [(1, 1), (10, 3), (40, 6), (120, 5), (300, 100)] {
        assert_eq!(s.screen(w, h).len(), h as usize);
    }
    assert!(s.shows("No format fits this file"));
    assert!(s.shows("^D to name a format"));
    s.alt_key(KeyCode::Down);
    assert_eq!(
        s.app.refusal(),
        Some("No format fits this file: ^D to name a format")
    );
    assert_eq!(s.app.editor.cursor(), 0);
    s.ctrl('l');
    assert_eq!(
        s.app.refusal(),
        Some("No format fits this file: ^D to name a format")
    );
    assert_eq!(s.app.editor.selection(), None);
    s.ctrl('d');
    s.answer("nope");
    assert_eq!(s.app.refusal(), Some("There is no format 'nope'"));
}

#[test]
fn stepping_past_the_first_and_last_field_is_refused() {
    let mut s = Session::with_fields("a.gz", &[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3]);
    s.alt_key(KeyCode::Up);
    assert_eq!(s.app.refusal(), Some("No field before this one"));
    s.app.editor.move_to(9, false);
    s.press(KeyCode::Esc);
    s.alt_key(KeyCode::Down);
    assert_eq!(s.app.refusal(), Some("No field after this one"));
    // An empty file: a format may be named, and says why nothing is read.
    let mut empty = Session::with_fields("empty", &[]);
    empty.ctrl('d');
    empty.answer("gzip");
    assert_eq!(empty.app.refusal(), None);
    assert!(
        empty.shows("needs 2 bytes, but only 0 left"),
        "{:#?}",
        empty.screen(120, 30)
    );
}

#[test]
fn a_broken_format_of_your_own_is_said_when_the_fields_are_first_shown() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("bad.ksy"), "meta: {id: Bad}").unwrap();
    // The formats are read from the folder the first time they are needed.
    std::env::set_var("SEIZE_FORMATS", dir.path());
    let mut s = Session::with(&[0x1f, 0x8b]);
    s.ctrl('t');
    std::env::remove_var("SEIZE_FORMATS");
    let said = s.app.refusal().unwrap_or_default().to_string();
    assert!(said.starts_with("Skipped a format: "), "{said}");
    assert!(
        said.ends_with("bad.ksy: meta.id: 'Bad' is not an id"),
        "{said}"
    );
}
