//! The seize terminal editor: the window's grid, inspector, find and go to,
//! in a terminal, for when there is no window (over SSH, say).
//!
//! [`App`] is the whole interface as plain state: keys and pastes go in
//! through [`App::handle_key`] and [`App::handle_paste`], a frame comes out
//! through [`ui::render`]. Nothing in it touches the terminal, so the tests
//! drive it end to end against ratatui's in-memory backend. [`run`] is the
//! thin loop that connects it to a real terminal.

#![forbid(unsafe_code)]

pub mod app;
pub mod ui;

use std::io::{self, Write};
use std::path::Path;
use std::time::Instant;

use ratatui::crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind,
};
use ratatui::crossterm::execute;

pub use app::App;

/// `text` as the escape that puts it on the terminal's clipboard (OSC 52),
/// which works over SSH in most terminals.
pub fn osc52(text: &str) -> String {
    let encoded = seize_core::copy::render(text.as_bytes(), seize_core::copy::Style::Base64);
    format!("\x1b]52;c;{encoded}\x07")
}

/// Take over the terminal and edit `path` (or a new document) until the
/// user quits.
pub fn run(path: Option<&Path>) -> io::Result<()> {
    let mut app = match path {
        Some(path) => App::open(path),
        None => App::new(),
    };
    let mut terminal = ratatui::init();
    execute!(io::stdout(), EnableBracketedPaste)?;
    let result = (|| loop {
        let size = terminal.size()?;
        app.resize(ui::rows_fit(size.height));
        terminal.draw(|frame| ui::render(&app, frame))?;
        for text in app.outbox.drain(..) {
            let mut out = io::stdout();
            out.write_all(osc52(&text).as_bytes())?;
            out.flush()?;
        }
        if app.should_quit() {
            return Ok(());
        }
        // Fields held back while typing goes on are read once it pauses.
        if let Some(wait) = app.fields_due(Instant::now()) {
            if !event::poll(wait)? {
                app.tick(Instant::now());
                continue;
            }
        }
        match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => app.handle_key(key),
            Event::Paste(text) => app.handle_paste(&text),
            _ => {}
        }
    })();
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    result
}
