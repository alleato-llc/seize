//! The landing page's picture of the terminal editor, as HTML text in its
//! real colours. `SEIZE_SITE=<web dir>` writes it (`scripts/site-shots.sh`
//! does, after the window's pictures, whose icon it opens); without it
//! nothing runs.

mod common;

use std::path::PathBuf;

use common::Session;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;
use ratatui::style::{Color, Modifier};
use ratatui::Terminal;
use seize_tui::ui;

/// The classes `web/src/styles/global.css` gives a cell.
fn classes(cell: &Cell) -> String {
    let mut out = Vec::new();
    for (prefix, color) in [("f", cell.fg), ("b", cell.bg)] {
        let name = match color {
            Color::Reset => continue,
            Color::Indexed(n) => n.to_string(),
            named => named.to_string().to_lowercase(),
        };
        out.push(format!("{prefix}-{name}"));
    }
    for (name, modifier) in [
        ("bold", Modifier::BOLD),
        ("rev", Modifier::REVERSED),
        ("und", Modifier::UNDERLINED),
    ] {
        if cell.modifier.contains(modifier) {
            out.push(name.to_string());
        }
    }
    out.join(" ")
}

#[test]
fn site_terminal() {
    let Some(web) = std::env::var_os("SEIZE_SITE").map(PathBuf::from) else {
        return;
    };
    let png = std::fs::read(web.join("public/apple-touch-icon.png")).unwrap();
    let mut s = Session::with_fields("seize.png", &png);
    s.ctrl('t');
    s.ctrl('g');
    s.answer("0x10");

    let (width, height) = (120, 24);
    s.app.resize(ui::rows_fit(height));
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| ui::render(&s.app, frame)).unwrap();
    let buffer = terminal.backend().buffer();

    let mut html = String::new();
    for y in 0..height {
        let mut open = String::new();
        for x in 0..width {
            let cell = &buffer[(x, y)];
            let class = classes(cell);
            if class != open {
                if !open.is_empty() {
                    html.push_str("</span>");
                }
                if !class.is_empty() {
                    html.push_str(&format!("<span class=\"{class}\">"));
                }
                open = class;
            }
            match cell.symbol() {
                "&" => html.push_str("&amp;"),
                "<" => html.push_str("&lt;"),
                ">" => html.push_str("&gt;"),
                symbol => html.push_str(symbol),
            }
        }
        if !open.is_empty() {
            html.push_str("</span>");
        }
        html.push('\n');
    }
    std::fs::write(web.join("src/generated/tui.html"), html).unwrap();
}
