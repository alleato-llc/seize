//! The window at its edges: refusals, empty and exactly-full files, keys
//! that should do nothing, and the grid's scroll bar and wheel driven with
//! real pointer events.

mod common;

use common::Session;
use iced::mouse::{self, Button, ScrollDelta};
use iced::{keyboard, Event, Point};
use rime::testing::Harness;
use seize_core::Pane;
use seize_gui::app::FIND_FIELD;
use seize_gui::grid::GridEvent;
use seize_gui::{keys, Key, Message, Press, Unsaved, WindowAction};

fn cmd(key: Key) -> Press {
    Press {
        command: true,
        ..Press::key(key)
    }
}

// Keys.

#[test]
fn iced_keys_become_the_apps() {
    use keyboard::key::Named;
    let cmd = keyboard::Modifiers::COMMAND;
    let p = keys::press(&keyboard::Key::Character("S".into()), cmd, Some("S"));
    assert_eq!(p.key, Key::Char('s'), "shortcuts match lowercased");
    assert!(p.command && !p.shift);
    assert_eq!(p.text.as_deref(), Some("S"), "typing keeps the case");
    let shifted = keyboard::Modifiers::SHIFT | keyboard::Modifiers::ALT;
    let p = keys::press(&keyboard::Key::Named(Named::ArrowLeft), shifted, None);
    assert_eq!(
        (p.key, p.shift, p.alt, p.command),
        (Key::Left, true, true, false)
    );
    for (named, key) in [
        (Named::ArrowRight, Key::Right),
        (Named::ArrowUp, Key::Up),
        (Named::ArrowDown, Key::Down),
        (Named::Home, Key::Home),
        (Named::End, Key::End),
        (Named::PageUp, Key::PageUp),
        (Named::PageDown, Key::PageDown),
        (Named::Backspace, Key::Backspace),
        (Named::Delete, Key::Delete),
        (Named::Tab, Key::Tab),
        (Named::Escape, Key::Escape),
        (Named::Insert, Key::Insert),
        (Named::F1, Key::Other),
    ] {
        let p = keys::press(&keyboard::Key::Named(named), Default::default(), None);
        assert_eq!(p.key, key, "{named:?}");
    }
    let none = keys::press(&keyboard::Key::Unidentified, Default::default(), None);
    assert_eq!(none.key, Key::Other);
    let empty = keys::press(
        &keyboard::Key::Character("".into()),
        Default::default(),
        None,
    );
    assert_eq!(empty.key, Key::Other);
}

#[test]
fn keys_that_should_do_nothing_do_nothing() {
    let mut s = Session::with(b"abcd");
    // Alt-typing, an unknown shortcut, a key with no text.
    s.key(Press {
        alt: true,
        ..Press::typed('a')
    });
    s.key(Press::command('k'));
    s.key(Press::command('k').shifted());
    s.key(cmd(Key::Tab));
    s.key(Press::key(Key::Other));
    s.key(Press::key(Key::Char('a')));
    s.type_text(" ");
    assert_eq!(s.bytes(), b"abcd");
    assert!(!s.app.editor.doc().is_dirty());
    assert!(s.app.refusal().is_none(), "a space says nothing");
}

#[test]
fn moving_by_page_row_and_file() {
    let mut s = Session::with(&[0; 1000]);
    s.send(Message::Grid(GridEvent::Fits(10)));
    s.key(Press::key(Key::PageDown));
    assert_eq!(s.app.editor.cursor(), 9 * 16);
    assert_eq!(s.app.top, 9);
    s.key(Press::key(Key::PageUp));
    assert_eq!((s.app.editor.cursor(), s.app.top), (0, 0));
    s.key(Press::key(Key::PageUp));
    assert_eq!(
        (s.app.editor.cursor(), s.app.top),
        (0, 0),
        "stops at the top"
    );
    s.key(Press::key(Key::End));
    assert_eq!(s.app.editor.cursor(), 15);
    s.key(Press::key(Key::Home).shifted());
    assert_eq!(s.app.editor.selection(), Some(0..16));
    s.key(Press::key(Key::Escape));
    assert_eq!(s.app.editor.selection(), None);
    s.key(cmd(Key::Down));
    assert_eq!(s.app.editor.cursor(), 1000);
    for _ in 0..3 {
        s.key(Press::key(Key::PageDown));
    }
    assert_eq!(s.app.editor.cursor(), 1000, "stops at the end");
    assert_eq!(s.app.top, s.app.total_rows() - 10);
    s.key(cmd(Key::Left));
    assert_eq!(s.app.editor.cursor(), 992);
    s.key(cmd(Key::Right));
    assert_eq!(s.app.editor.cursor(), 1000, "the row past the end is short");
    s.key(cmd(Key::Up).shifted());
    assert_eq!(s.app.editor.selection(), Some(0..1000));
}

// Files at their edges.

#[test]
fn an_empty_file_opens_and_takes_typing() {
    let mut s = Session::with(b"");
    assert!(!s.app.is_blank(), "a file is open, even if empty");
    let rows = s.app.rows();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].bytes.is_empty());
    assert!(s.app.status_right().contains("0 bytes"));
    assert!(s.shows("Inspector"));
    s.type_text("ff");
    assert_eq!(s.bytes(), [0xff]);
    // Select all on an empty file selects nothing, and copy says so.
    let mut empty = Session::with(b"");
    empty.key(Press::command('a'));
    empty.key(Press::command('c'));
    assert!(empty.copied.is_empty());
    assert_eq!(empty.app.refusal(), Some("Nothing to copy"));
}

#[test]
fn a_file_of_whole_rows_has_a_row_to_append_on() {
    let mut s = Session::with(&[1; 32]);
    assert_eq!(s.app.total_rows(), 3);
    s.key(cmd(Key::Down));
    assert_eq!(s.app.editor.cursor(), 32);
    let last = s.app.rows().pop().unwrap();
    assert_eq!((last.offset, last.bytes.len()), (32, 0));
    s.type_text("2");
    s.type_text("2");
    assert_eq!(s.bytes().len(), 33);
}

#[test]
fn changing_the_width_near_the_end_keeps_the_cursor_on_screen() {
    let mut s = Session::with(&[0; 1000]);
    s.send(Message::Grid(GridEvent::Fits(10)));
    s.key(cmd(Key::Down));
    for width in [8, 32, 24, 16] {
        s.send(Message::Width(width));
        let row = s.app.editor.cursor() / width as u64;
        assert!(s.app.top <= row && row < s.app.top + 10, "width {width}");
        assert!(
            s.app.top + 10 <= s.app.total_rows(),
            "no blank rows, width {width}"
        );
    }
    // A width that is not offered changes nothing.
    s.send(Message::Width(7));
    assert_eq!(s.app.editor.width(), 16);
}

#[test]
fn deleting_while_scrolled_to_the_end_pulls_the_view_back() {
    let mut s = Session::with(&[0; 1000]);
    s.send(Message::Grid(GridEvent::Fits(10)));
    s.key(cmd(Key::Down));
    s.send(Message::Mode(seize_core::Mode::Insert));
    s.key(Press::command('a'));
    s.key(Press::key(Key::Delete));
    assert_eq!(s.bytes(), b"");
    assert_eq!(s.app.top, 0);
    assert_eq!(s.app.rows().len(), 1);
}

#[test]
fn the_grid_never_fits_less_than_a_row() {
    let mut s = Session::with(&[0; 100]);
    s.send(Message::Grid(GridEvent::Fits(0)));
    assert_eq!(s.app.fits, 1);
    s.send(Message::Grid(GridEvent::ScrollTo(u64::MAX)));
    assert_eq!(s.app.top, s.app.total_rows() - 1);
}

// Refusals.

#[test]
fn opening_a_file_that_is_not_there_keeps_what_is_open() {
    let mut s = Session::with(b"keep");
    let missing = s.dir.path().join("missing");
    s.dialogs.path(&missing);
    s.send(Message::Open);
    assert!(s.app.refusal().unwrap().starts_with("Could not open"));
    assert_eq!(s.bytes(), b"keep");
    // Cancelling the dialog does nothing at all.
    s.dialogs.cancel();
    s.send(Message::Open);
    assert_eq!(s.app.editor.doc().name(), "a.bin");
    // Nor does dropping a folder.
    let dir = s.dir.path().to_path_buf();
    s.send(Message::FileDropped(dir));
    assert!(s.app.refusal().unwrap().contains("folder"));
    assert!(!s.app.drop_hover);
}

#[cfg(unix)]
#[test]
fn a_failed_save_says_why_and_stays_unsaved() {
    use std::os::unix::fs::PermissionsExt;
    let mut s = Session::with(b"abc");
    s.type_text("00");
    let dir = s.dir.path().to_path_buf();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    s.key(Press::command('s'));
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(s.app.refusal().unwrap().starts_with("Could not save"));
    assert!(s.app.editor.doc().is_dirty());
    assert!(s.app.title().contains('\u{2022}'));
    assert_eq!(std::fs::read(dir.join("a.bin")).unwrap(), b"abc");

    // Saving on close fails too: the window stays open.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    s.dialogs.unsaved(Unsaved::Save);
    s.send(Message::Window(WindowAction::Close));
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!s.exited, "a save that failed must not quit");
}

#[test]
fn cancelling_save_as_saves_nothing() {
    let mut s = Session::new();
    s.type_text("ab");
    s.dialogs.cancel();
    s.key(Press::command('s'));
    assert!(s.app.editor.doc().is_dirty());
    assert_eq!(s.app.editor.doc().path(), None);
    // Choosing Save on closing, then cancelling where: stays open.
    s.dialogs.unsaved(Unsaved::Save);
    s.dialogs.cancel();
    s.send(Message::CloseRequested(iced::window::Id::unique()));
    assert!(!s.exited);
}

#[test]
fn closing_asks_only_when_there_is_something_to_lose() {
    let mut s = Session::with(b"x");
    s.send(Message::CloseRequested(iced::window::Id::unique()));
    assert!(s.exited);
    assert_eq!(
        *s.dialogs.asked.borrow(),
        ["Open"],
        "no question for a clean file"
    );

    let mut s = Session::with(b"x");
    s.type_text("00");
    s.dialogs.unsaved(Unsaved::Cancel);
    s.send(Message::Window(WindowAction::Close));
    assert!(!s.exited);
    s.dialogs.unsaved(Unsaved::Discard);
    s.send(Message::Window(WindowAction::Close));
    assert!(s.exited);
}

#[test]
fn new_asks_about_changes_first() {
    let mut s = Session::with(b"x");
    s.type_text("00");
    s.dialogs.unsaved(Unsaved::Cancel);
    s.key(Press::command('n'));
    assert_eq!(s.app.editor.doc().name(), "a.bin");
    s.dialogs.unsaved(Unsaved::Discard);
    s.key(Press::command('n'));
    assert!(s.app.is_blank());
    assert!(s.shows("No file open"));
}

#[test]
fn undo_redo_and_paste_with_nothing_to_give() {
    let mut s = Session::with(b"ab");
    s.key(Press::command('z'));
    assert_eq!(s.app.refusal(), Some("Nothing to undo"));
    s.key(Press::command('y'));
    assert_eq!(s.app.refusal(), Some("Nothing to redo"));
    s.send(Message::Pasted(None));
    assert_eq!(s.app.refusal(), Some("The clipboard holds no text"));
    s.clipboard = Some("hello".into());
    s.key(Press::command('v'));
    assert!(s.app.refusal().unwrap().contains("not hex"));
    s.clipboard = Some("".into());
    s.key(Press::command('v'));
    assert!(s.app.refusal().unwrap().contains("empty"));
    assert_eq!(s.bytes(), b"ab");
    // In the text column the same text pastes as itself.
    s.key(Press::key(Key::Tab));
    s.clipboard = Some("hi".into());
    s.key(Press::command('v'));
    assert_eq!(s.bytes(), b"hi");
}

#[test]
fn cut_is_refused_in_overwrite_and_without_a_selection() {
    let mut s = Session::with(b"abcd");
    s.key(Press::key(Key::Right).shifted());
    s.key(Press::command('x'));
    assert!(s.app.refusal().unwrap().contains("Overwrite"));
    s.key(Press::command('i'));
    s.key(Press::command('x'));
    assert_eq!(s.copied, ["61 62"]);
    assert_eq!(s.bytes(), b"cd");
    s.key(Press::command('x'));
    assert_eq!(s.app.refusal(), Some("nothing is selected"));
}

#[test]
fn find_with_nothing_or_nonsense_in_the_field() {
    let mut s = Session::with(b"abc");
    s.key(Press::command('g'));
    assert_eq!(s.app.refusal(), Some("Type something to find"));
    assert_eq!(s.focused, [FIND_FIELD]);
    s.send(Message::FindInput("zz".into()));
    s.send(Message::FindNext);
    assert_eq!(s.app.refusal(), Some("'z' is not a hex digit"));
    s.send(Message::FindInput("ff".into()));
    s.key(Press::command('g').shifted());
    assert_eq!(s.app.refusal(), Some("not found"));
    s.send(Message::FindInput("   ".into()));
    assert!(s.app.needle.is_none() && s.app.find_error.is_none());
    // Case: toggling it re-reads the search.
    s.send(Message::FindQuery(seize_core::search::Query::Text));
    s.send(Message::FindInput("ABC".into()));
    s.send(Message::IgnoreCase);
    s.send(Message::FindNext);
    assert_eq!(s.app.refusal(), Some("not found"), "exact case now");
    s.send(Message::IgnoreCase);
    s.send(Message::FindNext);
    assert_eq!(s.app.editor.selection(), Some(0..3));
}

#[test]
fn go_to_refuses_what_is_not_an_offset() {
    let mut s = Session::with(&[0; 16]);
    for (input, says) in [
        ("", "nothing to go to"),
        ("0x", "not a number"),
        ("1 +", "ends too soon"),
        ("-1", "before the start"),
        ("end + 1", "past the end"),
        ("1/0", "division by zero"),
    ] {
        s.send(Message::GotoInput(input.into()));
        s.send(Message::GotoSubmit);
        assert!(
            s.app.refusal().unwrap().contains(says),
            "{input:?}: {:?}",
            s.app.refusal()
        );
    }
    s.send(Message::GotoInput("end".into()));
    s.send(Message::GotoSubmit);
    assert_eq!(s.app.editor.cursor(), 16);
}

#[test]
fn the_title_bar_buttons_reach_the_window() {
    let mut s = Session::with(b"x");
    // Before the window has opened there is no window to act on.
    s.send(Message::Window(WindowAction::Zoom));
    let id = iced::window::Id::unique();
    s.send(Message::WindowOpened(id));
    let mut app = s.app;
    assert_eq!(
        app.step(Message::Window(WindowAction::Minimize)),
        [seize_gui::Effect::Window(id, WindowAction::Minimize)]
    );
    assert_eq!(
        app.step(Message::Window(WindowAction::Drag)),
        [seize_gui::Effect::Window(id, WindowAction::Drag)]
    );
}

// The grid, with real pointer events. The window is 1280 wide: the grid
// runs from x 15 to about 911 (the side panel takes 340 on the right), and
// its scroll bar is its last 10 points.

const BAR_X: f32 = 905.0;

fn grid_session() -> Session {
    let mut s = Session::with(&[0x41; 64 * 1024]);
    // Let the grid say how many rows it fits.
    s.act(|ui| {
        ui.point_at(Point::new(400.0, 400.0));
        let _ = ui.simulate([Event::Mouse(mouse::Event::CursorMoved {
            position: Point::new(400.0, 400.0),
        })]);
    });
    assert!(s.app.fits > 10, "the grid reported {} rows", s.app.fits);
    s
}

/// Move the pointer to (x, y) and press there.
fn press_at<M>(ui: &mut rime::testing::iced_test::Simulator<'_, M>, x: f32, y: f32) {
    ui.point_at(Point::new(x, y));
    let _ = ui.simulate([
        at(x, y),
        Event::Mouse(mouse::Event::ButtonPressed(Button::Left)),
    ]);
}

fn at(x: f32, y: f32) -> Event {
    Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(x, y),
    })
}

#[test]
fn the_wheel_scrolls_by_lines_and_by_pixels() {
    let mut s = grid_session();
    s.act(|ui| {
        ui.point_at(Point::new(400.0, 400.0));
        let _ = ui.simulate([Event::Mouse(mouse::Event::WheelScrolled {
            delta: ScrollDelta::Lines { x: 0.0, y: -1.0 },
        })]);
    });
    assert_eq!(s.app.top, 3, "a notch is three rows");
    // Trackpad pixels add up to rows (within one widget tree, as the
    // window keeps it from frame to frame).
    s.act(|ui| {
        ui.point_at(Point::new(400.0, 400.0));
        let pixels = Event::Mouse(mouse::Event::WheelScrolled {
            delta: ScrollDelta::Pixels { x: 0.0, y: -15.0 },
        });
        let _ = ui.simulate([pixels.clone(), pixels.clone(), pixels]);
    });
    assert_eq!(s.app.top, 5, "45 pixels is two rows of 20");
    // The wheel outside the grid does nothing to it.
    s.act(|ui| {
        ui.point_at(Point::new(1100.0, 400.0));
        let _ = ui.simulate([Event::Mouse(mouse::Event::WheelScrolled {
            delta: ScrollDelta::Lines { x: 0.0, y: -5.0 },
        })]);
    });
    assert_eq!(s.app.top, 5);
}

#[test]
fn the_scroll_bar_jumps_and_drags_to_the_ends() {
    let mut s = grid_session();
    let last = s.app.total_rows() - s.app.fits as u64;
    // Press low on the bar: the view jumps there.
    s.act(|ui| {
        ui.point_at(Point::new(BAR_X, 600.0));
        let _ = ui.simulate([
            at(BAR_X, 600.0),
            Event::Mouse(mouse::Event::ButtonPressed(Button::Left)),
        ]);
    });
    assert!(s.app.top > 0 && s.app.top < last, "jumped to {}", s.app.top);
    // Drag far below the window: the end, never past it.
    s.act(|ui| {
        press_at(ui, BAR_X, 600.0);
        let _ = ui.simulate([at(BAR_X, 5000.0)]);
    });
    assert_eq!(s.app.top, last);
    s.act(|ui| {
        press_at(ui, BAR_X, 600.0);
        let _ = ui.simulate([at(BAR_X, -5000.0)]);
    });
    assert_eq!(s.app.top, 0);
    // The cursor did not move.
    assert_eq!(s.app.editor.cursor(), 0);
}

#[test]
fn dragging_below_the_grid_selects_and_scrolls() {
    let mut s = grid_session();
    s.act(|ui| {
        press_at(ui, 300.0, 250.0);
        let _ = ui.simulate([at(300.0, 795.0)]);
        let _ = ui.simulate([at(300.0, 796.0)]);
        let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonReleased(Button::Left))]);
    });
    assert_eq!(s.app.top, 2, "two moves past the edge, two rows");
    let selection = s.app.editor.selection().expect("a selection");
    assert!(selection.end > selection.start + 16 * 10, "{selection:?}");
    // After the release, moving does not select any more.
    let before = s.app.editor.selection();
    s.act(|ui| {
        let _ = ui.simulate([at(300.0, 300.0)]);
    });
    assert_eq!(s.app.editor.selection(), before);
}

#[test]
fn shift_click_extends_and_a_click_in_the_text_column_moves_there() {
    let mut s = grid_session();
    s.act(|ui| rime::testing::click_at(ui, Point::new(300.0, 250.0)));
    let first = s.app.editor.cursor();
    s.act(|ui| {
        let _ = ui.simulate([Event::Keyboard(keyboard::Event::ModifiersChanged(
            keyboard::Modifiers::SHIFT,
        ))]);
        rime::testing::click_at(ui, Point::new(300.0, 400.0));
    });
    let selection = s.app.editor.selection().expect("shift-click selects");
    assert_eq!(selection.start, first);
    // The text column is to the right of the hex.
    let mut s = grid_session();
    s.act(|ui| rime::testing::click_at(ui, Point::new(720.0, 250.0)));
    assert_eq!(s.app.editor.pane(), Pane::Text);
}

// Drawing.

#[test]
fn every_state_of_the_grid_draws() {
    // Drawing runs only in a render: do one in each state the grid paints
    // differently, light and dark, so a panic in the painter shows here.
    let mut s = Session::with(b"\0\x01 \t\n\x7fAZaz\x80\xff..hello..hello..");
    s.send(Message::FindQuery(seize_core::search::Query::Text));
    s.send(Message::FindInput("hello".into()));
    s.type_text("f");
    let mut states = vec!["half-typed byte"];
    let draw = |s: &Session, what: &str| {
        for dark in [false, true] {
            let mut app_theme = s.app.palette().surface_theme("seize");
            if dark {
                app_theme = s.app.palette().surface_theme("seize-dark");
            }
            let image = rime::testing::render(s.view(), &app_theme, s.size());
            assert!(image.width > 0 && image.height > 0, "{what}");
        }
    };
    draw(&s, states[0]);
    s.type_text("f");
    s.key(Press::key(Key::Right).shifted());
    s.key(Press::key(Key::Tab));
    states.push("selection in the text column");
    draw(&s, states[1]);
    s.send(Message::SystemAppearance(true));
    draw(&s, "dark");
    // A file longer than the window, scrolled to the middle.
    let mut long = Session::with(&[7; 100_000]);
    long.send(Message::Grid(GridEvent::Fits(30)));
    long.send(Message::Grid(GridEvent::ScrollTo(3000)));
    draw(&long, "scrolled");
    // The fields: bands, the picked field, a problem; and no format at all.
    let mut fields = Session::with_fields("a.gz", &[0x1f, 0x8b, 8, 0, 1]);
    fields.send(Message::Side(seize_gui::app::Side::Fields));
    draw(&fields, "fields, one cut short");
    let mut none = Session::with_fields("a.bin", b"no format fits this");
    none.send(Message::Side(seize_gui::app::Side::Fields));
    draw(&none, "no format");
    // The empty state, and a status line that is a refusal.
    let mut blank = Session::new();
    blank.key(Press::command('z'));
    draw(&blank, "blank with a refusal");
}

#[test]
fn the_icon_draws_at_every_size_it_is_used() {
    assert!(seize_gui::icon::window_icon().is_some());
    assert!(seize_gui::icon::png(512).is_some_and(|png| png.starts_with(b"\x89PNG")));
    assert!(seize_gui::icon::mark().is_some());
}

// Selections against types and the clipboard.

#[test]
fn the_inspector_follows_the_start_of_a_selection_and_says_so() {
    let mut s = Session::with(&[7, 0, 0, 0, 9, 0, 0, 0]);
    assert!(s.shows("At 0x0, the cursor"));
    s.key(Press::key(Key::Right).shifted());
    s.key(Press::key(Key::Right).shifted());
    s.key(Press::key(Key::Right).shifted());
    assert_eq!(s.app.editor.cursor(), 3);
    assert!(s.shows("At 0x0, the start of 4 selected bytes. Faded values read past them."));
    let u32 = s
        .app
        .editor
        .inspect()
        .into_iter()
        .find(|r| r.name == "u32")
        .unwrap();
    assert_eq!((u32.value.as_deref(), u32.beyond), (Some("7"), false));
    s.key(Press::key(Key::Escape));
    s.key(Press::key(Key::Right));
    s.key(Press::key(Key::Left).shifted());
    assert!(s.shows("At 0x3, the start of 2 selected bytes. Faded values read past them."));
    s.key(Press::key(Key::Right).shifted());
    assert!(s.shows("At 0x4, the start of 1 selected byte. Faded values read past them."));
}

#[test]
fn copying_a_whole_large_file_is_refused_with_a_reason() {
    let limit = seize_core::copy::CLIPBOARD_LIMIT as usize;
    let mut s = Session::with(&vec![0u8; limit + 1]);
    s.key(Press::command('a'));
    s.key(Press::command('c'));
    assert!(s.copied.is_empty());
    let refusal = s.app.refusal().unwrap();
    assert!(refusal.contains("too much to copy"), "{refusal}");
    s.click("Copy");
    assert!(s.copied.is_empty());
    s.key(Press::command('i'));
    s.key(Press::command('x'));
    assert!(s.copied.is_empty());
    assert_eq!(
        s.app.editor.doc().len(),
        limit as u64 + 1,
        "nothing was cut"
    );
}

// Fields.

fn alt(key: Key) -> Press {
    Press {
        alt: true,
        ..Press::key(key)
    }
}

#[test]
fn fields_with_no_format_say_so_and_refuse_with_why() {
    let mut s = Session::with_fields("a.bin", b"plain text");
    s.key(cmd(Key::Char('t')));
    let why = s.app.outline.as_ref().unwrap().why_none();
    assert_eq!(why, Some("No format fits this file"));
    s.key(alt(Key::Down));
    assert_eq!(
        s.app.refusal(),
        Some("No format fits this file: choose a format in Fields")
    );
    assert_eq!(s.app.editor.cursor(), 0);
    s.key(cmd(Key::Char('e')));
    assert_eq!(
        s.app.refusal(),
        Some("No format fits this file: choose a format in Fields")
    );
    assert_eq!(s.app.editor.selection(), None);
    // Choosing a .ksy and cancelling changes nothing.
    s.dialogs.cancel();
    s.send(Message::OpenFormat);
    assert!(s.app.outline.as_ref().unwrap().tree().is_none());
    // A .ksy that is not one says why.
    let bad = s.file("bad.ksy", b"meta: {id: x}\nseq: [{id: a, type: u3}]");
    s.dialogs.path(&bad);
    s.send(Message::OpenFormat);
    let said = s.app.refusal().unwrap_or_default().to_string();
    assert!(
        said.ends_with("seq[0].type: 'u3' is not a size Kaitai has"),
        "{said}"
    );
}

#[test]
fn fields_at_the_ends_of_the_file() {
    let mut s = Session::with_fields("a.gz", &[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3]);
    s.key(alt(Key::Up));
    assert_eq!(s.app.refusal(), Some("No field before this one"));
    s.send(Message::GotoInput("9".into()));
    s.send(Message::GotoSubmit);
    s.key(alt(Key::Down));
    assert_eq!(s.app.refusal(), Some("No field after this one"));
    // An empty file, its format named: why nothing could be read.
    let mut empty = Session::with_fields("empty", &[]);
    empty.send(Message::Format(seize_gui::app::FormatChoice(Some(
        "gzip".into(),
    ))));
    let tree = empty.app.outline.as_ref().unwrap().tree().unwrap();
    let problem = tree
        .problems()
        .next()
        .map(|i| tree.nodes[i].problem.clone());
    assert_eq!(problem, Some(Some("needs 2 bytes, but only 0 left".into())));
    empty.view();
}
