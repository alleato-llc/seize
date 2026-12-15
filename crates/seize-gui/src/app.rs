//! State and behaviour. No iced runtime and no I/O except through
//! [`Effect`]s and the injected [`Dialogs`], so a test can run a whole
//! editing session synchronously.

use std::path::{Path, PathBuf};

use rime::theme::{Accent, Appearance, Palette};
use seize_core::copy::Style;
use seize_core::dump;
use seize_core::editor::WIDTHS;
use seize_core::inspect::Endian;
use seize_core::magic::{self, Kind};
use seize_core::search::{self, Direction, Needle, Query};
use seize_core::viewport::Viewport;
use seize_core::{Document, Editor, Mode, Pane, Refusal};

use crate::grid::{GridEvent, Row};

/// The ids of the fields a shortcut puts the keyboard in.
pub const FIND_FIELD: &str = "find";
pub const GOTO_FIELD: &str = "goto";

/// The answers to "Save the changes?".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsaved {
    Save,
    Discard,
    Cancel,
}

/// The dialogs the app asks a person through: native ones in the window,
/// a script in tests.
pub trait Dialogs {
    fn open(&self) -> Option<PathBuf>;
    /// Where to save, suggesting `name`.
    fn save(&self, name: &str) -> Option<PathBuf>;
    /// Whether to save the changes to `name` first.
    fn unsaved(&self, name: &str) -> Unsaved;
}

/// What the window's own title bar asks of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAction {
    Drag,
    Close,
    Minimize,
    Zoom,
}

/// A key, with only what the editor tells apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// A character key, lowercased (what shortcuts are matched on).
    Char(char),
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Tab,
    Escape,
    Insert,
    Other,
}

/// A key press the window's widgets did not take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Press {
    pub key: Key,
    pub shift: bool,
    /// Cmd on macOS, Ctrl elsewhere.
    pub command: bool,
    pub alt: bool,
    /// The text the press types, if any.
    pub text: Option<String>,
}

impl Press {
    /// A plain press of `key`.
    pub fn key(key: Key) -> Press {
        Press {
            key,
            shift: false,
            command: false,
            alt: false,
            text: None,
        }
    }

    /// Typing `c`.
    pub fn typed(c: char) -> Press {
        Press {
            text: Some(c.to_string()),
            ..Press::key(Key::Char(c.to_ascii_lowercase()))
        }
    }

    /// The shortcut Cmd (Ctrl) + `c`.
    pub fn command(c: char) -> Press {
        Press {
            command: true,
            ..Press::key(Key::Char(c))
        }
    }

    pub fn shifted(self) -> Press {
        Press {
            shift: true,
            ..self
        }
    }
}

#[derive(Clone, Debug)]
pub enum Message {
    Grid(GridEvent),
    Key(Press),
    New,
    Open,
    Save,
    SaveAs,
    Undo,
    Redo,
    Mode(Mode),
    Width(usize),
    Endian(Endian),
    GotoInput(String),
    GotoSubmit,
    FindInput(String),
    FindQuery(Query),
    IgnoreCase,
    FindNext,
    FindPrevious,
    CopyStyle(Style),
    CopyAs,
    Pasted(Option<String>),
    FileHovered,
    FileHoverEnded,
    FileDropped(PathBuf),
    SystemAppearance(bool),
    WindowOpened(iced::window::Id),
    CloseRequested(iced::window::Id),
    Window(WindowAction),
}

/// Work for the runtime.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Put text on the clipboard.
    Copy(String),
    /// Read the clipboard, and send what is on it as [`Message::Pasted`].
    ReadClipboard,
    /// Put the keyboard in the field with this id.
    Focus(&'static str),
    /// Do this to the window.
    Window(iced::window::Id, WindowAction),
    /// The window has opened: show the app's icon in the Dock (on the main
    /// thread, through the window).
    DockIcon(iced::window::Id),
    /// Quit.
    Exit,
}

/// Whether the status line is news or a refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Bad,
}

pub struct App {
    pub editor: Editor,
    dialogs: Box<dyn Dialogs>,
    /// The first row shown.
    pub top: u64,
    /// How many rows the grid has room for.
    pub fits: usize,
    pub find: String,
    pub query: Query,
    pub ignore_case: bool,
    /// What the find field stands for, when it is a search.
    pub needle: Option<Needle>,
    /// Why it is not, when it is not.
    pub find_error: Option<String>,
    pub goto: String,
    pub copy_style: Style,
    pub status: Option<(Tone, String)>,
    pub kind: Option<Kind>,
    pub drop_hover: bool,
    pub system_dark: bool,
    pub accent: Accent,
    /// Draw our own title bar (macOS, where the system's is hidden).
    pub title_bar: bool,
    pub window: Option<iced::window::Id>,
    /// [`App::title`], kept for the view to borrow.
    pub title_text: String,
}

impl App {
    pub fn new(dialogs: Box<dyn Dialogs>) -> App {
        App {
            editor: Editor::new(Document::new()),
            dialogs,
            top: 0,
            fits: 32,
            find: String::new(),
            query: Query::Hex,
            ignore_case: true,
            needle: None,
            find_error: None,
            goto: String::new(),
            copy_style: Style::C,
            status: None,
            kind: None,
            drop_hover: false,
            system_dark: false,
            accent: Accent::default(),
            title_bar: rime::native::UNIFIED_TITLE_BAR,
            window: None,
            title_text: "Untitled \u{2014} seize".into(),
        }
    }

    pub fn palette(&self) -> Palette {
        Appearance::System.palette(self.system_dark, self.accent)
    }

    /// The window's title: the file's name, marked while it has unsaved
    /// changes.
    pub fn title(&self) -> String {
        let doc = self.editor.doc();
        let dirty = if doc.is_dirty() { " \u{2022}" } else { "" };
        format!("{}{dirty} \u{2014} seize", doc.name())
    }

    /// Whether there is nothing to show: no file open and nothing typed.
    pub fn is_blank(&self) -> bool {
        let doc = self.editor.doc();
        doc.path().is_none() && doc.is_empty() && !doc.can_undo()
    }

    pub fn total_rows(&self) -> u64 {
        dump::rows(self.editor.doc().len(), self.editor.width())
    }

    /// The rows the grid shows.
    pub fn rows(&self) -> Vec<Row> {
        let width = self.editor.width() as u64;
        let buffer = self.editor.doc().buffer();
        let last = self.total_rows().min(self.top + self.fits as u64 + 1);
        (self.top..last)
            .map(|row| {
                let range = row * width..(row + 1) * width;
                Row {
                    offset: range.start,
                    bytes: buffer.slice(range.clone()),
                    edited: buffer.edited(range),
                }
            })
            .collect()
    }

    /// The matches of the search on screen.
    pub fn visible_matches(&self) -> Vec<std::ops::Range<u64>> {
        let Some(needle) = &self.needle else {
            return Vec::new();
        };
        let width = self.editor.width() as u64;
        let start = self.top * width;
        let end = start + (self.fits as u64 + 1) * width;
        search::matches_over(self.editor.doc().buffer(), needle, start..end)
    }

    fn say(&mut self, text: impl Into<String>) {
        self.status = Some((Tone::Info, text.into()));
    }

    fn refuse(&mut self, text: impl std::fmt::Display) {
        self.status = Some((Tone::Bad, text.to_string()));
    }

    /// The rows on screen, as the core keeps them.
    fn viewport(&self) -> Viewport {
        Viewport {
            top: self.top,
            fits: self.fits,
        }
    }

    fn with_viewport(&mut self, change: impl FnOnce(&mut Viewport, u64, usize)) {
        let mut v = self.viewport();
        change(&mut v, self.editor.doc().len(), self.editor.width());
        (self.top, self.fits) = (v.top, v.fits);
    }

    /// Scroll so the cursor's row is on screen.
    fn reveal(&mut self) {
        let cursor = self.editor.cursor();
        self.with_viewport(|v, len, width| v.reveal(cursor, len, width));
    }

    fn scroll(&mut self, rows: i64) {
        self.with_viewport(|v, len, width| v.scroll(rows, len, width));
    }

    /// Open `path` in place of what is open, if what is open may go.
    pub fn open(&mut self, path: &Path) {
        if self.may_discard() {
            self.load(path);
        }
    }

    /// Open `path` in place of what is open, unasked.
    fn load(&mut self, path: &Path) {
        match Document::open(path) {
            Ok(doc) => {
                self.replace(doc);
                self.say(format!("Opened {}", path.display()));
            }
            Err(e) => self.refuse(format!("Could not open {}: {e}", path.display())),
        }
    }

    fn replace(&mut self, doc: Document) {
        let (mode, width, endian) = (
            self.editor.mode(),
            self.editor.width(),
            self.editor.endian(),
        );
        self.editor = Editor::new(doc);
        self.editor.set_mode(mode);
        self.editor.set_width(width);
        self.editor.set_endian(endian);
        self.top = 0;
        let head = self.editor.doc().buffer().slice(0..magic::HEAD as u64);
        self.kind = magic::identify(&head);
    }

    /// Whether the open document may be closed: it has no unsaved changes,
    /// or the person saves or discards them.
    fn may_discard(&mut self) -> bool {
        if !self.editor.doc().is_dirty() {
            return true;
        }
        match self.dialogs.unsaved(&self.editor.doc().name()) {
            Unsaved::Save => self.save(false),
            Unsaved::Discard => true,
            Unsaved::Cancel => false,
        }
    }

    /// Save, asking where if the document has no file yet (or `as_new`).
    /// Returns whether it was saved.
    fn save(&mut self, as_new: bool) -> bool {
        let doc = self.editor.doc();
        let path = match doc.path() {
            Some(path) if !as_new => path.to_path_buf(),
            _ => match self.dialogs.save(&doc.name()) {
                Some(path) => path,
                None => return false,
            },
        };
        match self.editor.doc_mut().save_as(&path) {
            Ok(()) => {
                self.say(format!("Saved {}", path.display()));
                true
            }
            Err(e) => {
                self.refuse(format!("Could not save {}: {e}", path.display()));
                false
            }
        }
    }

    fn find_again(&mut self, direction: Direction) -> Vec<Effect> {
        let Some(needle) = self.needle.clone() else {
            let reason = self
                .find_error
                .clone()
                .unwrap_or_else(|| "Type something to find".into());
            self.refuse(reason);
            return vec![Effect::Focus(FIND_FIELD)];
        };
        match self.editor.find(&needle, direction) {
            Ok(found) => {
                let wrapped = if found.wrapped { ", wrapped round" } else { "" };
                self.say(format!("Found at {:#x}{wrapped}", found.at));
                self.reveal();
            }
            Err(refusal) => self.refuse(refusal),
        }
        Vec::new()
    }

    fn reparse_find(&mut self) {
        if self.find.trim().is_empty() {
            self.needle = None;
            self.find_error = None;
            return;
        }
        match Needle::parse(self.query, &self.find, self.ignore_case) {
            Ok(needle) => {
                self.needle = Some(needle);
                self.find_error = None;
            }
            Err(e) => {
                self.needle = None;
                self.find_error = Some(e.to_string());
            }
        }
    }

    fn copy(&mut self, style: Style) -> Vec<Effect> {
        match self.editor.copy(style) {
            Ok(text) => {
                let n = self.editor.target().map_or(0, |r| r.end - r.start);
                self.say(format!(
                    "Copied {n} bytes as {}",
                    style.name().to_lowercase()
                ));
                vec![Effect::Copy(text)]
            }
            Err(Refusal::NoSelection) => {
                self.refuse("Nothing to copy");
                Vec::new()
            }
            Err(refusal) => {
                self.refuse(refusal);
                Vec::new()
            }
        }
    }

    /// The style Cmd-C copies in: what pastes back into the same pane.
    fn pane_style(&self) -> Style {
        match self.editor.pane() {
            Pane::Hex => Style::HexSpaced,
            Pane::Text => Style::Text,
        }
    }

    fn close(&mut self) -> Vec<Effect> {
        if self.may_discard() {
            vec![Effect::Exit]
        } else {
            Vec::new()
        }
    }

    /// Apply `message`; return the work it leaves for the runtime.
    pub fn step(&mut self, message: Message) -> Vec<Effect> {
        let effects = self.apply(message);
        self.title_text = self.title();
        effects
    }

    fn apply(&mut self, message: Message) -> Vec<Effect> {
        match message {
            Message::Grid(event) => self.grid(event),
            Message::Key(press) => return self.key(press),
            Message::New => {
                if self.may_discard() {
                    self.replace(Document::new());
                    self.status = None;
                }
            }
            Message::Open => {
                // Ask about the changes first: no point choosing a file
                // only to keep this one.
                if self.may_discard() {
                    if let Some(path) = self.dialogs.open() {
                        self.load(&path);
                    }
                }
            }
            Message::Save => {
                self.save(false);
            }
            Message::SaveAs => {
                self.save(true);
            }
            Message::Undo => {
                if self.editor.undo() {
                    self.reveal();
                } else {
                    self.refuse("Nothing to undo");
                }
            }
            Message::Redo => {
                if self.editor.redo() {
                    self.reveal();
                } else {
                    self.refuse("Nothing to redo");
                }
            }
            Message::Mode(mode) => self.editor.set_mode(mode),
            Message::Width(width) => {
                self.editor.set_width(width);
                self.reveal();
            }
            Message::Endian(endian) => self.editor.set_endian(endian),
            Message::GotoInput(text) => self.goto = text,
            Message::GotoSubmit => match self.editor.go_to(&self.goto, false) {
                Ok(at) => {
                    self.say(format!("At {at:#x} ({at})"));
                    self.reveal();
                }
                Err(refusal) => self.refuse(refusal),
            },
            Message::FindInput(text) => {
                self.find = text;
                self.reparse_find();
            }
            Message::FindQuery(query) => {
                self.query = query;
                self.reparse_find();
            }
            Message::IgnoreCase => {
                self.ignore_case = !self.ignore_case;
                self.reparse_find();
            }
            Message::FindNext => return self.find_again(Direction::Forward),
            Message::FindPrevious => return self.find_again(Direction::Backward),
            Message::CopyStyle(style) => self.copy_style = style,
            Message::CopyAs => return self.copy(self.copy_style),
            Message::Pasted(text) => match text {
                Some(text) => match self.editor.paste(&text) {
                    Ok(()) => {
                        let n = self.editor.selection().map_or(0, |r| r.end - r.start);
                        self.say(format!("Pasted {n} bytes"));
                        self.reveal();
                    }
                    Err(refusal) => self.refuse(refusal),
                },
                None => self.refuse("The clipboard holds no text"),
            },
            Message::FileHovered => self.drop_hover = true,
            Message::FileHoverEnded => self.drop_hover = false,
            Message::FileDropped(path) => {
                self.drop_hover = false;
                self.open(&path);
            }
            Message::SystemAppearance(dark) => self.system_dark = dark,
            Message::WindowOpened(id) => {
                self.window = Some(id);
                return vec![Effect::DockIcon(id)];
            }
            Message::CloseRequested(_) => return self.close(),
            Message::Window(action) => {
                if action == WindowAction::Close {
                    return self.close();
                }
                if let Some(id) = self.window {
                    return vec![Effect::Window(id, action)];
                }
            }
        }
        Vec::new()
    }

    fn grid(&mut self, event: GridEvent) {
        match event {
            GridEvent::Press {
                offset,
                pane,
                extend,
            } => {
                self.status = None;
                self.editor.set_pane(pane);
                self.editor.move_to(offset, extend);
            }
            GridEvent::Drag { offset } => {
                if offset != self.editor.cursor() {
                    self.editor.move_to(offset, true);
                }
            }
            GridEvent::Scroll(rows) => self.scroll(rows),
            GridEvent::ScrollTo(top) => {
                self.with_viewport(|v, len, width| v.scroll_to(top, len, width));
            }
            GridEvent::Fits(rows) => {
                self.with_viewport(|v, len, width| v.resize(rows, len, width));
            }
        }
    }

    fn key(&mut self, press: Press) -> Vec<Effect> {
        let Press {
            key,
            shift,
            command,
            alt,
            text,
        } = press;
        let e = &mut self.editor;
        if command {
            let Key::Char(c) = key else {
                // Cmd-arrows: to the ends of the row or the file.
                match key {
                    Key::Left => e.row_start(shift),
                    Key::Right => e.row_end(shift),
                    Key::Up => e.move_to(0, shift),
                    Key::Down => e.move_to(u64::MAX, shift),
                    _ => return Vec::new(),
                }
                self.reveal();
                return Vec::new();
            };
            return match (c, shift) {
                ('n', _) => self.apply(Message::New),
                ('o', _) => self.apply(Message::Open),
                ('s', false) => self.apply(Message::Save),
                ('s', true) => self.apply(Message::SaveAs),
                ('z', false) => self.apply(Message::Undo),
                ('z', true) | ('y', _) => self.apply(Message::Redo),
                ('c', false) => self.copy(self.pane_style()),
                ('c', true) => self.copy(self.copy_style),
                ('x', _) => match self.editor.cut(self.pane_style()) {
                    Ok(text) => {
                        self.say("Cut");
                        self.reveal();
                        vec![Effect::Copy(text)]
                    }
                    Err(refusal) => {
                        self.refuse(refusal);
                        Vec::new()
                    }
                },
                ('v', _) => vec![Effect::ReadClipboard],
                ('a', _) => {
                    self.editor.select_all();
                    Vec::new()
                }
                ('f', _) => vec![Effect::Focus(FIND_FIELD)],
                ('g', false) => self.apply(Message::FindNext),
                ('g', true) => self.apply(Message::FindPrevious),
                ('l', _) | ('j', _) => vec![Effect::Focus(GOTO_FIELD)],
                ('i', _) => {
                    self.editor.toggle_mode();
                    Vec::new()
                }
                _ => Vec::new(),
            };
        }
        self.status = None;
        let page = self.fits.max(2) as i64 - 1;
        match key {
            Key::Left => e.move_by(-1, shift),
            Key::Right => e.move_by(1, shift),
            Key::Up => e.move_rows(-1, shift),
            Key::Down => e.move_rows(1, shift),
            Key::PageUp => {
                e.move_rows(-page, shift);
                self.top = self.top.saturating_sub(page as u64);
            }
            Key::PageDown => {
                e.move_rows(page, shift);
                self.top += page as u64;
            }
            Key::Home => e.row_start(shift),
            Key::End => e.row_end(shift),
            Key::Tab => e.set_pane(match e.pane() {
                Pane::Hex => Pane::Text,
                Pane::Text => Pane::Hex,
            }),
            Key::Escape => {
                let at = e.cursor();
                e.move_to(at, false);
            }
            Key::Insert => e.toggle_mode(),
            Key::Backspace => e.backspace(),
            Key::Delete => {
                if let Err(refusal) = e.delete() {
                    self.refuse(refusal);
                }
            }
            Key::Char(_) | Key::Other => {
                if alt {
                    return Vec::new();
                }
                let Some(text) = text else {
                    return Vec::new();
                };
                let mut typed = false;
                for c in text.chars() {
                    typed |= e.type_char(c);
                }
                if !typed && e.pane() == Pane::Hex && !text.trim().is_empty() {
                    self.refuse(format!(
                        "'{}' is not a hex digit: Tab to type in the text column",
                        text.trim()
                    ));
                }
            }
        }
        self.reveal();
        Vec::new()
    }

    /// What the status line says on its left: the latest news, or where the
    /// cursor is and what is selected.
    pub fn status_left(&self) -> String {
        if self.drop_hover {
            return "Drop the file to open it".into();
        }
        if let Some((_, text)) = &self.status {
            return text.clone();
        }
        let at = self.editor.cursor();
        let mut s = format!("Offset {at:#x} ({at})");
        if let Some(r) = self.editor.selection() {
            let n = r.end - r.start;
            s.push_str(&format!(
                "  \u{00b7}  Selected {n} bytes ({:#x}\u{2013}{:#x})",
                r.start,
                r.end - 1
            ));
        }
        s
    }

    /// The line under the inspector's title: where it reads, and, with a
    /// selection, that values wider than it are faded.
    pub fn inspector_caption(&self) -> String {
        let at = self.editor.inspect_at();
        match self.editor.selection() {
            Some(r) => {
                let n = r.end - r.start;
                let bytes = if n == 1 { "byte" } else { "bytes" };
                format!(
                    "At {at:#x}, the start of {n} selected {bytes}. Faded values read past them."
                )
            }
            None => format!("At {at:#x}, the cursor"),
        }
    }

    /// What it says on its right: the mode, the byte order, the size.
    pub fn status_right(&self) -> String {
        let doc = self.editor.doc();
        let kind = self
            .kind
            .map(|k| format!("{}  \u{00b7}  ", k.name))
            .unwrap_or_default();
        format!(
            "{kind}{} bytes  \u{00b7}  {}  \u{00b7}  {}",
            rime::format::grouped(doc.len()),
            self.editor.mode().name(),
            self.editor.endian().short(),
        )
    }

    pub fn status_tone(&self) -> Option<Tone> {
        self.status.as_ref().map(|(tone, _)| *tone)
    }

    /// The widths a row may be, for the picker.
    pub fn widths() -> &'static [usize] {
        &WIDTHS
    }

    /// The status line's text when it is a refusal.
    pub fn refusal(&self) -> Option<&str> {
        match &self.status {
            Some((Tone::Bad, text)) => Some(text),
            _ => None,
        }
    }
}
