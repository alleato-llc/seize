//! The terminal editor as plain state: keys and pastes in, nothing out but
//! what [`crate::ui`] draws from it and the copies the loop hands to the
//! terminal. Every editing rule is `seize_core::Editor`'s.
//!
//! Terminals have no Cmd key and pass few Shift and Ctrl combinations
//! reliably, so shortcuts are Ctrl and a letter (or a function key), and
//! anything that needs words (find, go to, a file name) is a prompt on the
//! bottom line.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use seize_core::copy::Style;
use seize_core::editor::WIDTHS;
use seize_core::inspect::Endian;
use seize_core::magic::{self, Kind};
use seize_core::search::{self, Direction, Needle, Query};
use seize_core::structure::{Formats, Outline};
use seize_core::viewport::Viewport;
use seize_core::{Document, Editor, Pane, Refusal};

/// What the bottom line is asking for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prompt {
    Find,
    GoTo,
    Open,
    SaveAs,
    /// Which style to copy in, by its key (`c`, `rust`, `base64`...).
    CopyAs,
    /// Which format to read the fields by: an id or a `.ksy` file.
    Format,
    /// Save, discard or keep the changes, before `then`.
    Unsaved(Then),
}

/// What waits on the answer to "unsaved changes?".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    Quit,
    Open,
}

/// What the column beside the grid shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Inspector,
    /// The file's fields, by a Kaitai format.
    Fields,
}

/// Whether the status line is news or a refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Bad,
}

pub struct App {
    pub editor: Editor,
    pub view: Viewport,
    pub prompt: Option<Prompt>,
    /// What has been typed at the prompt.
    pub input: String,
    pub query: Query,
    pub ignore_case: bool,
    /// The last search, for find next.
    pub needle: Option<Needle>,
    /// What the find prompt last held.
    pub find: String,
    /// What Ctrl+V pastes: the last copy.
    pub clipboard: Option<String>,
    /// Copies for the loop to send to the terminal's clipboard (OSC 52).
    pub outbox: Vec<String>,
    pub status: Option<(Tone, String)>,
    pub kind: Option<Kind>,
    pub side: Side,
    /// The file's fields; made the first time they are shown.
    pub outline: Option<Outline>,
    /// Where the cursor was when the fields last followed it: they follow
    /// it only when it moves, so a field picked otherwise stays picked.
    followed: Option<u64>,
    quit: bool,
}

impl App {
    /// An empty, untitled document.
    pub fn new() -> App {
        App {
            editor: Editor::new(Document::new()),
            view: Viewport::default(),
            prompt: None,
            input: String::new(),
            query: Query::Hex,
            ignore_case: true,
            needle: None,
            find: String::new(),
            clipboard: None,
            outbox: Vec::new(),
            status: None,
            kind: None,
            side: Side::Inspector,
            outline: None,
            followed: None,
            quit: false,
        }
    }

    /// Use `formats` for the fields rather than the built-in ones and the
    /// user's own (for tests).
    pub fn with_formats(mut self, formats: Formats) -> App {
        self.outline = Some(Outline::new(formats));
        self
    }

    /// The file at `path`, or an empty document saying why it is not.
    pub fn open(path: &Path) -> App {
        let mut app = App::new();
        app.load(path);
        app
    }

    pub fn should_quit(&self) -> bool {
        self.quit
    }

    fn say(&mut self, text: impl Into<String>) {
        self.status = Some((Tone::Info, text.into()));
    }

    fn refuse(&mut self, text: impl std::fmt::Display) {
        self.status = Some((Tone::Bad, text.to_string()));
    }

    /// The status line's text when it is a refusal.
    pub fn refusal(&self) -> Option<&str> {
        match &self.status {
            Some((Tone::Bad, text)) => Some(text),
            _ => None,
        }
    }

    fn load(&mut self, path: &Path) {
        match Document::open(path) {
            Ok(doc) => {
                let (mode, width, endian) = (
                    self.editor.mode(),
                    self.editor.width(),
                    self.editor.endian(),
                );
                self.editor = Editor::new(doc);
                self.editor.set_mode(mode);
                self.editor.set_width(width);
                self.editor.set_endian(endian);
                self.view.top = 0;
                let head = self.editor.doc().buffer().slice(0..magic::HEAD as u64);
                self.kind = magic::identify(&head);
                if let Some(outline) = &mut self.outline {
                    outline.reset();
                }
                self.followed = None;
                self.fields();
                self.say(format!("Opened {}", path.display()));
            }
            Err(e) => self.refuse(format!("Could not open {}: {e}", path.display())),
        }
    }

    /// How many rows the screen has for bytes.
    pub fn resize(&mut self, rows: usize) {
        let (len, width) = (self.editor.doc().len(), self.editor.width());
        self.view.resize(rows, len, width);
    }

    fn reveal(&mut self) {
        let (len, width) = (self.editor.doc().len(), self.editor.width());
        self.view.reveal(self.editor.cursor(), len, width);
    }

    /// The matches of the last search on screen.
    pub fn visible_matches(&self) -> Vec<std::ops::Range<u64>> {
        match &self.needle {
            Some(needle) => search::matches_over(
                self.editor.doc().buffer(),
                needle,
                self.view.range(self.editor.width()),
            ),
            None => Vec::new(),
        }
    }

    /// Text pasted into the terminal (bracketed paste): into the prompt if
    /// one is open, else into the document as the column reads it.
    pub fn handle_paste(&mut self, text: &str) {
        if let Some(prompt) = self.prompt {
            if !matches!(prompt, Prompt::Unsaved(_)) {
                self.input.push_str(text.trim_end_matches(['\r', '\n']));
            }
            return;
        }
        self.paste(text);
        self.fields_when_idle(Instant::now());
    }

    fn paste(&mut self, text: &str) {
        match self.editor.paste(text) {
            Ok(()) => {
                let n = self.editor.selection().map_or(0, |r| r.end - r.start);
                self.say(format!("Pasted {n} bytes"));
                self.reveal();
            }
            Err(refusal) => self.refuse(refusal),
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        self.key(key);
        self.fields_when_idle(Instant::now());
    }

    /// How long from `now` until fields held back while typing goes on
    /// are read again; none when nothing is held back.
    pub fn fields_due(&self, now: Instant) -> Option<Duration> {
        self.outline.as_ref()?.due(now)
    }

    /// Time has passed with no key: read the fields if they are due.
    pub fn tick(&mut self, now: Instant) {
        self.fields_when_idle(now);
    }

    /// Read the fields again if the bytes changed, and pick the one at the
    /// cursor; only while they are shown.
    fn fields(&mut self) {
        self.fields_at(None);
    }

    /// As after an edit: a big tree waits for typing to pause.
    fn fields_when_idle(&mut self, now: Instant) {
        self.fields_at(Some(now));
    }

    fn fields_at(&mut self, idle: Option<Instant>) {
        if self.side != Side::Fields {
            return;
        }
        self.make_outline();
        let cursor = self.editor.cursor();
        if let Some(outline) = &mut self.outline {
            match idle {
                Some(now) => outline.refresh_when_idle(self.editor.doc(), now),
                None => outline.refresh(self.editor.doc()),
            };
            if self.followed != Some(cursor) {
                outline.follow(cursor);
                self.followed = Some(cursor);
            }
        }
    }

    /// The fields, made with the built-in formats and the user's own the
    /// first time; one of theirs that is refused is said on the status line.
    fn make_outline(&mut self) {
        if self.outline.is_none() {
            let (formats, problems) = Formats::standard();
            if let Some(first) = problems.first() {
                let more = match problems.len() {
                    1 => String::new(),
                    n => format!(" (and {} more)", n - 1),
                };
                self.refuse(format!("Skipped a format: {first}{more}"));
            }
            self.outline = Some(Outline::new(formats));
        }
    }

    fn key(&mut self, key: KeyEvent) {
        if let Some(prompt) = self.prompt {
            self.prompt_key(prompt, key);
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if ctrl {
            self.shortcut(key.code, shift);
            return;
        }
        self.status = None;
        let page = self.view.fits.max(2) as i64 - 1;
        if alt && matches!(key.code, KeyCode::Up | KeyCode::Down) {
            self.next_field(key.code == KeyCode::Down, shift);
            return;
        }
        let e = &mut self.editor;
        match key.code {
            KeyCode::Left => e.move_by(-1, shift),
            KeyCode::Right => e.move_by(1, shift),
            KeyCode::Up => e.move_rows(-1, shift),
            KeyCode::Down => e.move_rows(1, shift),
            KeyCode::PageUp => e.move_rows(-page, shift),
            KeyCode::PageDown => e.move_rows(page, shift),
            KeyCode::Home => e.row_start(shift),
            KeyCode::End => e.row_end(shift),
            KeyCode::Tab | KeyCode::BackTab => e.set_pane(match e.pane() {
                Pane::Hex => Pane::Text,
                Pane::Text => Pane::Hex,
            }),
            KeyCode::Esc => {
                let at = e.cursor();
                e.move_to(at, false);
            }
            KeyCode::Insert => e.toggle_mode(),
            KeyCode::Backspace => e.backspace(),
            KeyCode::Delete => {
                if let Err(refusal) = e.delete() {
                    self.refuse(refusal);
                }
            }
            KeyCode::F(3) => {
                let direction = if shift {
                    Direction::Backward
                } else {
                    Direction::Forward
                };
                self.find_again(direction);
                return;
            }
            KeyCode::Char(c) if !alt => {
                if !e.type_char(c) && e.pane() == Pane::Hex && !c.is_whitespace() {
                    self.refuse(format!(
                        "'{c}' is not a hex digit: Tab to type in the text column"
                    ));
                }
            }
            _ => return,
        }
        self.reveal();
    }

    fn shortcut(&mut self, code: KeyCode, shift: bool) {
        let e = &mut self.editor;
        match code {
            KeyCode::Char('q') => self.ask_unsaved(Then::Quit),
            KeyCode::Char('s') => {
                self.save();
            }
            KeyCode::Char('o') => self.ask_unsaved(Then::Open),
            KeyCode::Char('z') => {
                if e.undo() {
                    self.reveal();
                } else {
                    self.refuse("Nothing to undo");
                }
            }
            KeyCode::Char('y') => {
                if e.redo() {
                    self.reveal();
                } else {
                    self.refuse("Nothing to redo");
                }
            }
            KeyCode::Char('a') => e.select_all(),
            KeyCode::Char('c') => {
                let style = match e.pane() {
                    Pane::Hex => Style::HexSpaced,
                    Pane::Text => Style::Text,
                };
                self.copy(style);
            }
            KeyCode::Char('k') => self.open_prompt(Prompt::CopyAs, ""),
            KeyCode::Char('x') => {
                let style = match e.pane() {
                    Pane::Hex => Style::HexSpaced,
                    Pane::Text => Style::Text,
                };
                match e.cut(style) {
                    Ok(text) => {
                        self.say("Cut");
                        self.keep(text);
                        self.reveal();
                    }
                    Err(refusal) => self.refuse(refusal),
                }
            }
            KeyCode::Char('v') => match self.clipboard.clone() {
                Some(text) => self.paste(&text),
                None => self.refuse("Nothing copied yet: paste from the terminal pastes too"),
            },
            KeyCode::Char('f') => {
                let find = self.find.clone();
                self.open_prompt(Prompt::Find, &find);
            }
            KeyCode::Char('n') => self.find_again(Direction::Forward),
            KeyCode::Char('p') => self.find_again(Direction::Backward),
            KeyCode::Char('g') => self.open_prompt(Prompt::GoTo, ""),
            KeyCode::Char('r') => e.toggle_mode(),
            KeyCode::Char('e') => e.set_endian(match e.endian() {
                Endian::Little => Endian::Big,
                Endian::Big => Endian::Little,
            }),
            KeyCode::Char('t') => {
                self.side = match self.side {
                    Side::Inspector => Side::Fields,
                    Side::Fields => Side::Inspector,
                };
            }
            KeyCode::Char('l') => self.select_field(),
            KeyCode::Char('d') => {
                self.side = Side::Fields;
                let now = self
                    .outline
                    .as_ref()
                    .and_then(|o| o.tree())
                    .map(|t| t.format.clone())
                    .unwrap_or_default();
                self.open_prompt(Prompt::Format, &now);
            }
            KeyCode::Char('w') => {
                let i = WIDTHS.iter().position(|&w| w == e.width()).unwrap_or(0);
                e.set_width(WIDTHS[(i + 1) % WIDTHS.len()]);
                self.reveal();
            }
            KeyCode::Home => {
                e.move_to(0, shift);
                self.reveal();
            }
            KeyCode::End => {
                e.move_to(u64::MAX, shift);
                self.reveal();
            }
            _ => {}
        }
    }

    /// Move to where the next field starts (or the previous one).
    fn next_field(&mut self, forward: bool, extend: bool) {
        self.side = Side::Fields;
        self.fields();
        let at = self.editor.cursor();
        let Some(outline) = &self.outline else { return };
        match outline.next_field(at, forward) {
            Some(to) => {
                self.editor.move_to(to, extend);
                self.reveal();
            }
            None if outline.tree().is_none() => {
                let why = outline.why_none().unwrap_or("No fields").to_owned();
                self.refuse(format!("{why}: ^D to name a format"));
            }
            None => self.refuse(if forward {
                "No field after this one"
            } else {
                "No field before this one"
            }),
        }
    }

    /// Select the bytes of the field at the cursor; again, of the field
    /// around it.
    fn select_field(&mut self) {
        self.side = Side::Fields;
        self.fields();
        let selection = self.editor.selection();
        let Some(outline) = &mut self.outline else {
            return;
        };
        if outline.tree().is_none() {
            let why = outline.why_none().unwrap_or("No fields").to_owned();
            self.refuse(format!("{why}: ^D to name a format"));
            return;
        }
        let Some(index) = outline.to_select(selection.as_ref()) else {
            self.refuse("No field here");
            return;
        };
        let Some(tree) = outline.tree() else { return };
        let (range, path) = (tree.place(index), tree.path(index));
        let place = tree.place_text(index);
        self.editor.select(range);
        self.followed = Some(self.editor.cursor());
        self.say(format!("{path}: {place}"));
        self.reveal();
    }

    fn open_prompt(&mut self, prompt: Prompt, input: &str) {
        self.prompt = Some(prompt);
        self.input = input.to_string();
    }

    fn copy(&mut self, style: Style) {
        match self.editor.copy(style) {
            Ok(text) => {
                let n = self.editor.target().map_or(0, |r| r.end - r.start);
                self.say(format!(
                    "Copied {n} bytes as {}",
                    style.name().to_lowercase()
                ));
                self.keep(text);
            }
            Err(Refusal::NoSelection) => self.refuse("Nothing to copy"),
            Err(refusal) => self.refuse(refusal),
        }
    }

    /// Keep a copy for Ctrl+V and send it to the terminal's clipboard.
    fn keep(&mut self, text: String) {
        self.outbox.push(text.clone());
        self.clipboard = Some(text);
    }

    /// Quit or open, asking first if there are changes to lose.
    fn ask_unsaved(&mut self, then: Then) {
        if self.editor.doc().is_dirty() {
            self.open_prompt(Prompt::Unsaved(then), "");
        } else {
            self.carry_on(then);
        }
    }

    fn carry_on(&mut self, then: Then) {
        match then {
            Then::Quit => self.quit = true,
            Then::Open => self.open_prompt(Prompt::Open, ""),
        }
    }

    /// Save to the document's file, or ask for one. Returns whether saved.
    fn save(&mut self) -> bool {
        match self.editor.doc().path().map(Path::to_path_buf) {
            Some(path) => self.save_to(&path),
            None => {
                self.open_prompt(Prompt::SaveAs, "");
                false
            }
        }
    }

    fn save_to(&mut self, path: &Path) -> bool {
        match self.editor.doc_mut().save_as(path) {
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

    fn find_again(&mut self, direction: Direction) {
        let Some(needle) = self.needle.clone() else {
            self.refuse("Nothing to find yet: Ctrl+F");
            return;
        };
        match self.editor.find(&needle, direction) {
            Ok(found) => {
                let wrapped = if found.wrapped { ", wrapped round" } else { "" };
                self.say(format!("Found at {:#x}{wrapped}", found.at));
                self.reveal();
            }
            Err(refusal) => self.refuse(refusal),
        }
    }

    fn prompt_key(&mut self, prompt: Prompt, key: KeyEvent) {
        if let Prompt::Unsaved(then) = prompt {
            match key.code {
                KeyCode::Char('s') => {
                    self.prompt = None;
                    if self.editor.doc().path().is_none() {
                        self.refuse("It has no file yet: Ctrl+S to save it as one first");
                    } else if self.save() {
                        self.carry_on(then);
                    }
                }
                KeyCode::Char('d') => {
                    self.prompt = None;
                    self.carry_on(then);
                }
                KeyCode::Esc | KeyCode::Char('c') => self.prompt = None,
                _ => {}
            }
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => {
                self.prompt = None;
                self.status = None;
            }
            KeyCode::Enter => self.submit(prompt),
            KeyCode::Backspace => {
                self.input.pop();
            }
            KeyCode::Tab if prompt == Prompt::Find => {
                let i = Query::ALL
                    .iter()
                    .position(|&q| q == self.query)
                    .unwrap_or(0);
                self.query = Query::ALL[(i + 1) % Query::ALL.len()];
            }
            KeyCode::Char('t') if ctrl && prompt == Prompt::Find => {
                self.ignore_case = !self.ignore_case;
            }
            KeyCode::Char(c) if !ctrl => self.input.push(c),
            _ => {}
        }
    }

    fn submit(&mut self, prompt: Prompt) {
        let input = std::mem::take(&mut self.input);
        self.prompt = None;
        match prompt {
            Prompt::Find => {
                self.find = input.clone();
                match Needle::parse(self.query, &input, self.ignore_case) {
                    Ok(needle) => {
                        self.needle = Some(needle);
                        self.find_again(Direction::Forward);
                    }
                    Err(e) => {
                        self.refuse(e);
                        // Keep what was typed, to fix it.
                        self.open_prompt(Prompt::Find, &input);
                    }
                }
            }
            Prompt::GoTo => match self.editor.go_to(&input, false) {
                Ok(at) => {
                    self.say(format!("At {at:#x} ({at})"));
                    self.reveal();
                }
                Err(refusal) => self.refuse(refusal),
            },
            Prompt::Open => {
                if input.trim().is_empty() {
                    return;
                }
                self.load(Path::new(input.trim()));
            }
            Prompt::SaveAs => {
                if input.trim().is_empty() {
                    self.refuse("No file name: nothing saved");
                    return;
                }
                self.save_to(&PathBuf::from(input.trim()));
            }
            Prompt::CopyAs => match Style::from_key(input.trim()) {
                Some(style) => self.copy(style),
                None => {
                    let keys: Vec<_> = Style::ALL.iter().map(|s| s.key()).collect();
                    self.refuse(format!(
                        "'{}' is not a way to copy: {}",
                        input.trim(),
                        keys.join(", ")
                    ));
                }
            },
            Prompt::Format => {
                self.make_outline();
                let Some(outline) = &mut self.outline else {
                    return;
                };
                match outline.use_format(&input, self.editor.doc()) {
                    Ok(id) => self.say(format!("Fields read as {id}")),
                    Err(why) => self.refuse(why),
                }
                self.followed = None;
            }
            Prompt::Unsaved(_) => {}
        }
    }

    /// What the prompt line says before what is typed.
    pub fn prompt_label(&self) -> Option<String> {
        let prompt = self.prompt?;
        Some(match prompt {
            Prompt::Find => {
                let case = match (self.query, self.ignore_case) {
                    (Query::Hex, _) => "",
                    (_, true) => ", either case (^T)",
                    (_, false) => ", exact case (^T)",
                };
                format!("Find {} (Tab: kind{case}) \u{203a} ", self.query)
            }
            Prompt::GoTo => "Go to (0x200, end-16, +4k) \u{203a} ".into(),
            Prompt::Open => "Open file \u{203a} ".into(),
            Prompt::SaveAs => "Save as \u{203a} ".into(),
            Prompt::Format => "Format (an id or a .ksy; empty: from the file) \u{203a} ".into(),
            Prompt::CopyAs => {
                let keys: Vec<_> = Style::ALL.iter().map(|s| s.key()).collect();
                format!("Copy as ({}) \u{203a} ", keys.join(", "))
            }
            Prompt::Unsaved(then) => format!(
                "{} has unsaved changes. s: save and {}, d: discard, Esc: cancel",
                self.editor.doc().name(),
                match then {
                    Then::Quit => "quit",
                    Then::Open => "open",
                }
            ),
        })
    }

    /// The bytes of the field picked, while the fields are shown.
    pub fn field_span(&self) -> Option<std::ops::Range<u64>> {
        if self.side != Side::Fields {
            return None;
        }
        let outline = self.outline.as_ref()?;
        outline.span(outline.picked()?)
    }

    /// The status line's left side: news, or where the cursor is.
    pub fn status_left(&self) -> String {
        if let Some((_, text)) = &self.status {
            return text.clone();
        }
        let at = self.editor.cursor();
        let mut s = format!("{at:#x} ({at})");
        if let Some(r) = self.editor.selection() {
            s.push_str(&format!(
                "  \u{00b7}  {} selected ({:#x}\u{2013}{:#x})",
                r.end - r.start,
                r.start,
                r.end - 1
            ));
        }
        s
    }

    /// The status line's right side.
    pub fn status_right(&self) -> String {
        let e = &self.editor;
        format!(
            "{} B  \u{00b7}  {}  \u{00b7}  {}  \u{00b7}  {}/row",
            e.doc().len(),
            e.mode().name(),
            e.endian().short(),
            e.width()
        )
    }

    /// The title line.
    pub fn title(&self) -> String {
        let doc = self.editor.doc();
        let dirty = if doc.is_dirty() { " \u{2022}" } else { "" };
        let kind = self
            .kind
            .map(|k| format!("  \u{00b7}  {}", k.name))
            .unwrap_or_default();
        format!(" seize \u{2014} {}{dirty}{kind}", doc.name())
    }
}

impl Default for App {
    fn default() -> App {
        App::new()
    }
}
