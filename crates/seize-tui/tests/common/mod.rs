//! Driving the terminal editor without a terminal: keys in, a frame out on
//! ratatui's in-memory backend.

#![allow(dead_code)]

use std::path::PathBuf;

use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use seize_tui::{ui, App};

pub struct Session {
    pub app: App,
    pub dir: tempfile::TempDir,
}

impl Session {
    pub fn new() -> Session {
        Session {
            app: App::new(),
            dir: tempfile::tempdir().unwrap(),
        }
    }

    /// A session with a file `a.bin` holding `bytes` open.
    pub fn with(bytes: &[u8]) -> Session {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, bytes).unwrap();
        Session {
            app: App::open(&path),
            dir,
        }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub fn bytes(&self) -> Vec<u8> {
        let doc = self.app.editor.doc();
        doc.buffer().slice(0..doc.len())
    }

    pub fn press(&mut self, code: KeyCode) {
        self.app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    pub fn shift(&mut self, code: KeyCode) {
        self.app
            .handle_key(KeyEvent::new(code, KeyModifiers::SHIFT));
    }

    pub fn ctrl(&mut self, c: char) {
        self.app
            .handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
    }

    pub fn alt(&mut self, c: char) {
        self.app
            .handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT));
    }

    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.press(KeyCode::Char(c));
        }
    }

    /// Type `text` at the open prompt and press Enter.
    pub fn answer(&mut self, text: &str) {
        self.type_text(text);
        self.press(KeyCode::Enter);
    }

    /// The screen, `width` by `height`, as lines of text: sized as the
    /// loop sizes it, then drawn.
    pub fn screen(&mut self, width: u16, height: u16) -> Vec<String> {
        self.app.resize(ui::rows_fit(height));
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| ui::render(&self.app, frame)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect()
    }

    /// The screen at a usual size, joined.
    pub fn shows(&mut self, text: &str) -> bool {
        self.screen(120, 30).iter().any(|line| line.contains(text))
    }
}
