//! The window without a window: sessions through [`App::step`] with the
//! dialogs answered by a script, and the real widget tree driven through
//! rime's headless [`Harness`].

mod common;

use std::path::PathBuf;

use common::Session;
use rime::testing::Harness;
use seize_core::search::Query;
use seize_core::{Mode, Pane};
use seize_gui::app::{FIND_FIELD, GOTO_FIELD};
use seize_gui::grid::GridEvent;
use seize_gui::{Key, Message, Press, Unsaved};

#[test]
fn it_opens_blank_and_says_how_to_start() {
    let s = Session::new();
    assert!(s.app.is_blank());
    assert!(s.shows("No file open"));
    assert_eq!(s.app.title(), "Untitled \u{2014} seize");
}

#[test]
fn typing_hex_overwrites_and_saving_writes_the_file() {
    let mut s = Session::with(b"hello world");
    assert!(s.shows("u8"), "the inspector shows");
    assert_eq!(s.app.title(), "a.bin \u{2014} seize");
    s.type_text("4a");
    assert_eq!(s.bytes(), b"Jello world");
    assert_eq!(s.app.title(), "a.bin \u{2022} \u{2014} seize");
    // A letter that is no hex digit says so and changes nothing.
    s.type_text("q");
    assert!(s.app.refusal().unwrap().contains("not a hex digit"));
    s.key(Press::command('s'));
    assert_eq!(
        std::fs::read(s.dir.path().join("a.bin")).unwrap(),
        b"Jello world"
    );
    assert_eq!(s.app.title(), "a.bin \u{2014} seize");
}

#[test]
fn insert_mode_and_the_text_column() {
    let mut s = Session::with(b"ac");
    s.click("Insert");
    assert_eq!(s.app.editor.mode(), Mode::Insert);
    s.key(Press::key(Key::Tab));
    assert_eq!(s.app.editor.pane(), Pane::Text);
    s.key(Press::key(Key::Right));
    s.type_text("b");
    assert_eq!(s.bytes(), b"abc");
    s.key(Press::key(Key::Backspace));
    assert_eq!(s.bytes(), b"ac");
    s.key(Press::command('z'));
    assert_eq!(s.bytes(), b"abc");
    s.key(Press::command('z').shifted());
    assert_eq!(s.bytes(), b"ac");
    // Cmd-I flips back to Overwrite, where Delete is refused.
    s.key(Press::command('i'));
    s.key(Press::key(Key::Delete));
    assert!(s.app.refusal().unwrap().contains("Overwrite"));
}

#[test]
fn copy_and_paste_go_as_hex_in_the_hex_column() {
    let mut s = Session::with(b"ABCD");
    s.key(Press::key(Key::Right).shifted());
    s.key(Press::command('c'));
    assert_eq!(s.copied, ["41 42"]);
    s.key(Press::key(Key::Right));
    s.key(Press::command('v'));
    assert_eq!(s.bytes(), b"ABAB");
    // Copy as: the side panel's style.
    s.send(Message::CopyStyle(seize_core::copy::Style::Rust));
    s.key(Press::command('a'));
    s.click("Copy");
    assert_eq!(s.copied.last().unwrap(), "[0x41, 0x42, 0x41, 0x42]");
}

#[test]
fn find_and_go_to_through_their_fields() {
    let mut s = Session::with(b"..MZ....MZ..");
    s.key(Press::command('f'));
    assert_eq!(s.focused, [FIND_FIELD]);
    s.type_in(FIND_FIELD, "4d 5a");
    s.send(Message::FindNext);
    assert_eq!(s.app.editor.selection(), Some(2..4));
    s.key(Press::command('g'));
    assert_eq!(s.app.editor.selection(), Some(8..10));
    s.key(Press::command('g'));
    assert!(s.app.status_left().contains("wrapped"));

    s.send(Message::FindQuery(Query::Text));
    s.send(Message::FindInput("mz".into()));
    s.send(Message::FindNext);
    assert_eq!(s.app.editor.selection(), Some(8..10), "either case");

    s.send(Message::FindQuery(Query::Hex));
    s.send(Message::FindInput("4d5".into()));
    assert!(s.shows("an odd number of hex digits: each byte is two"));

    s.type_in(GOTO_FIELD, "end - 4");
    s.send(Message::GotoSubmit);
    assert_eq!(s.app.editor.cursor(), 8);
    s.send(Message::GotoInput("0x100".into()));
    s.send(Message::GotoSubmit);
    assert!(s.app.refusal().unwrap().contains("past the end"));
}

#[test]
fn unsaved_changes_are_asked_about() {
    let mut s = Session::with(b"one");
    let other = s.file("b.bin", b"two");
    s.type_text("00");

    // Cancel: nothing changes, and no file is asked for.
    s.dialogs.unsaved(Unsaved::Cancel);
    s.send(Message::Open);
    assert_eq!(s.app.editor.doc().name(), "a.bin");

    // Discard: the other file opens, the first is as it was.
    s.dialogs.unsaved(Unsaved::Discard);
    s.dialogs.path(&other);
    s.send(Message::Open);
    assert_eq!(s.bytes(), b"two");
    assert_eq!(std::fs::read(s.dir.path().join("a.bin")).unwrap(), b"one");

    // Save on closing: written, then the app quits.
    s.type_text("00");
    s.dialogs.unsaved(Unsaved::Save);
    s.send(Message::Window(seize_gui::WindowAction::Close));
    assert!(s.exited);
    assert_eq!(std::fs::read(&other).unwrap(), b"\0wo");
    assert_eq!(
        *s.dialogs.asked.borrow(),
        [
            "Open",
            "Unsaved a.bin",
            "Unsaved a.bin",
            "Open",
            "Unsaved b.bin"
        ]
    );
}

#[test]
fn a_new_document_is_saved_as() {
    let mut s = Session::new();
    s.type_text("cafe");
    assert!(!s.app.is_blank());
    let path = s.dir.path().join("new.bin");
    s.dialogs.path(&path);
    s.key(Press::command('s'));
    assert_eq!(std::fs::read(&path).unwrap(), [0xca, 0xfe]);
    assert_eq!(s.app.title(), "new.bin \u{2014} seize");
}

#[test]
fn only_the_rows_on_screen_are_read() {
    let big = vec![0x5au8; 10 << 20];
    let mut s = Session::with(&big);
    s.send(Message::Grid(GridEvent::Fits(40)));
    assert_eq!(s.app.rows().len(), 41);
    // To the end: the view follows the cursor.
    s.key(Press {
        command: true,
        ..Press::key(Key::Down)
    });
    assert_eq!(s.app.editor.cursor(), 10 << 20);
    let rows = s.app.total_rows();
    assert_eq!(s.app.top, rows - 40);
    // The wheel stops at either end.
    s.send(Message::Grid(GridEvent::Scroll(100)));
    assert_eq!(s.app.top, rows - 40);
    s.send(Message::Grid(GridEvent::ScrollTo(0)));
    assert_eq!(s.app.top, 0);
    s.send(Message::Grid(GridEvent::Scroll(-5)));
    assert_eq!(s.app.top, 0);
}

#[test]
fn clicking_and_dragging_select() {
    let mut s = Session::with(&[0u8; 64]);
    s.send(Message::Grid(GridEvent::Press {
        offset: 3,
        pane: Pane::Text,
        extend: false,
    }));
    assert_eq!(s.app.editor.pane(), Pane::Text);
    s.send(Message::Grid(GridEvent::Drag { offset: 20 }));
    assert_eq!(s.app.editor.selection(), Some(3..21));
    s.send(Message::Grid(GridEvent::Press {
        offset: 30,
        pane: Pane::Text,
        extend: true,
    }));
    assert_eq!(s.app.editor.selection(), Some(3..31));
    assert!(s.app.status_left().contains("Selected 28 bytes"));
}

#[test]
fn a_real_click_on_the_grid_moves_the_cursor() {
    let mut s = Session::with(&[0u8; 256]);
    // Somewhere well inside the grid, below its header.
    s.act(|ui| rime::testing::click_at(ui, iced::Point::new(300.0, 250.0)));
    assert_ne!(s.app.editor.cursor(), 0);
    assert!(s.app.editor.cursor() < 256);
}

#[test]
fn dropping_a_file_opens_it() {
    let mut s = Session::new();
    let path = s.file("dropped.png", b"\x89PNG\r\n\x1a\n");
    s.send(Message::FileHovered);
    assert!(s.app.status_left().starts_with("Drop"));
    s.send(Message::FileDropped(path));
    assert_eq!(s.app.editor.doc().name(), "dropped.png");
    assert!(s.app.status_right().starts_with("PNG image"));
}

#[test]
fn the_icon_draws() {
    let pixels = seize_gui::icon::rgba(64).expect("the SVG draws");
    assert_eq!(pixels.len(), 64 * 64 * 4);
    // A rounded corner is clear; the middle is not.
    assert_eq!(pixels[3], 0);
    assert_eq!(pixels[(32 * 64 + 20) * 4 + 3], 0xff);
}

/// `SEIZE_SHOTS=<dir>` renders the window over a made-up file, for review.
#[test]
fn shots() {
    let Some(dir) = std::env::var_os("SEIZE_SHOTS") else {
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut bytes = b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x02\0\x3e\0\x01\0\0\0".to_vec();
    bytes.extend_from_slice(b"Hello, seize!\n\tA hex editor.\0\0\0\0");
    bytes.extend((0..=255u8).cycle().take(1500));
    let mut s = Session::with(&bytes);
    s.send(Message::Grid(GridEvent::Fits(30)));
    s.send(Message::FindQuery(Query::Text));
    s.send(Message::FindInput("seize".into()));
    s.send(Message::Mode(Mode::Insert));
    s.send(Message::GotoInput("0x40".into()));
    s.send(Message::GotoSubmit);
    s.type_text("ff");
    s.key(Press::key(Key::Right).shifted());
    s.key(Press::key(Key::Right).shifted());
    for dark in [false, true] {
        s.send(Message::SystemAppearance(dark));
        let theme = s.app.palette().surface_theme("seize");
        let image = rime::testing::render(s.view(), &theme, s.size());
        let name = if dark { "dark.png" } else { "light.png" };
        rime::testing::write_png(&dir.join(name), &image);
    }
}
