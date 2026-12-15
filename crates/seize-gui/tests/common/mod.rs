//! The scripted session the GUI tests share: dialogs answered from a
//! queue, effects run as the runtime would, and rime's `Harness`.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use iced::{Element, Size};
use rime::testing::Harness;
use seize_gui::{view, App, Dialogs, Effect, Message, Press, Unsaved};

/// What a dialog is answered with.
#[derive(Clone, Debug)]
pub enum Answer {
    Path(Option<PathBuf>),
    Unsaved(Unsaved),
}

/// Answers dialogs from a queue and records which were shown.
#[derive(Clone, Default)]
pub struct Script {
    pub answers: Rc<RefCell<VecDeque<Answer>>>,
    pub asked: Rc<RefCell<Vec<String>>>,
}

impl Script {
    pub fn path(&self, path: &Path) {
        self.answers
            .borrow_mut()
            .push_back(Answer::Path(Some(path.to_path_buf())));
    }

    /// Cancel the next file dialog.
    pub fn cancel(&self) {
        self.answers.borrow_mut().push_back(Answer::Path(None));
    }

    pub fn unsaved(&self, answer: Unsaved) {
        self.answers.borrow_mut().push_back(Answer::Unsaved(answer));
    }

    fn next(&self, what: &str) -> Answer {
        self.asked.borrow_mut().push(what.to_string());
        self.answers
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| panic!("an unexpected {what} dialog"))
    }
}

impl Dialogs for Script {
    fn open(&self) -> Option<PathBuf> {
        match self.next("Open") {
            Answer::Path(path) => path,
            other => panic!("Open answered with {other:?}"),
        }
    }

    fn save(&self, name: &str) -> Option<PathBuf> {
        match self.next(&format!("Save {name}")) {
            Answer::Path(path) => path,
            other => panic!("Save answered with {other:?}"),
        }
    }

    fn open_format(&self) -> Option<PathBuf> {
        match self.next("Open format") {
            Answer::Path(path) => path,
            other => panic!("Open format answered with {other:?}"),
        }
    }

    fn unsaved(&self, name: &str) -> Unsaved {
        match self.next(&format!("Unsaved {name}")) {
            Answer::Unsaved(answer) => answer,
            other => panic!("Unsaved answered with {other:?}"),
        }
    }
}

pub struct Session {
    pub app: App,
    pub dialogs: Script,
    pub dir: tempfile::TempDir,
    pub copied: Vec<String>,
    pub clipboard: Option<String>,
    pub focused: Vec<&'static str>,
    pub exited: bool,
}

impl Session {
    pub fn new() -> Session {
        let dialogs = Script::default();
        let app = App::new(Box::new(dialogs.clone()));
        Session {
            app,
            dialogs,
            dir: tempfile::tempdir().unwrap(),
            copied: Vec::new(),
            clipboard: None,
            focused: Vec::new(),
            exited: false,
        }
    }

    /// A session with a file holding `bytes` open.
    pub fn with(bytes: &[u8]) -> Session {
        let mut s = Session::new();
        let path = s.file("a.bin", bytes);
        s.dialogs.path(&path);
        s.send(Message::Open);
        s
    }

    /// A session with `name` holding `bytes` open, its fields read by
    /// the built-in formats only (never the user's own folder).
    pub fn with_fields(name: &str, bytes: &[u8]) -> Session {
        Session::with_formats(seize_core::structure::Formats::builtin(), name, bytes)
    }

    /// A session with `name` holding `bytes` open, its fields read by
    /// `formats`.
    pub fn with_formats(
        formats: seize_core::structure::Formats,
        name: &str,
        bytes: &[u8],
    ) -> Session {
        let mut s = Session::new();
        let blank = App::new(Box::new(s.dialogs.clone()));
        let app = std::mem::replace(&mut s.app, blank);
        s.app = app.with_formats(formats);
        let path = s.file(name, bytes);
        s.dialogs.path(&path);
        s.send(Message::Open);
        s
    }

    pub fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    pub fn bytes(&self) -> Vec<u8> {
        let doc = self.app.editor.doc();
        doc.buffer().slice(0..doc.len())
    }

    pub fn key(&mut self, press: Press) {
        self.send(Message::Key(press));
    }

    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.key(Press::typed(c));
        }
    }
}

impl Harness for Session {
    type Message = Message;

    fn view(&self) -> Element<'_, Message> {
        view::view(&self.app)
    }

    /// Apply a message and what it leads to, as the runtime would.
    fn send(&mut self, message: Message) {
        let mut queue = VecDeque::from([message]);
        while let Some(message) = queue.pop_front() {
            for effect in self.app.step(message) {
                match effect {
                    Effect::Copy(text) => {
                        self.clipboard = Some(text.clone());
                        self.copied.push(text);
                    }
                    Effect::ReadClipboard => {
                        queue.push_back(Message::Pasted(self.clipboard.clone()))
                    }
                    Effect::Focus(id) => self.focused.push(id),
                    Effect::Exit => self.exited = true,
                    Effect::Window(..) | Effect::DockIcon(_) => {}
                }
            }
        }
    }

    fn size(&self) -> Size {
        Size::new(1280.0, 800.0)
    }
}
