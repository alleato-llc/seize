//! A frame drawn from [`App`]: the title, the grid, the inspector beside it
//! when the terminal is wide enough, the status line (or the prompt) and a
//! line of keys. Drawing only; nothing here decides anything.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::Frame;
use seize_core::dump::{self, Class};
use seize_core::Pane;

use crate::app::{App, Tone};

/// Columns the inspector takes, when there is room for it.
pub const INSPECTOR: u16 = 38;

/// The keys line.
const KEYS: &str = " ^S save ^Q quit ^F find ^N/^P next ^G go to Tab hex/text ^R insert ^C/^K copy ^V paste ^Z/^Y undo ^W width ^E endian";

/// How many rows of bytes fit in a terminal `height` lines tall: all but
/// the title, the column header, the status line and the keys.
pub fn rows_fit(height: u16) -> usize {
    height.saturating_sub(4).max(1) as usize
}

fn class_color(class: Class) -> Color {
    match class {
        Class::Zero => Color::DarkGray,
        Class::Printable => Color::Cyan,
        Class::Whitespace => Color::Green,
        Class::Control => Color::Magenta,
        Class::High => Color::Yellow,
    }
}

/// How many columns the grid takes for `width` bytes a row.
pub fn grid_columns(width: usize, digits: usize) -> u16 {
    // Offset, two spaces, three a byte and one a group of eight, a space,
    // the text between bars.
    (digits + 2 + width * 3 + (width - 1) / 8 + 1 + width + 2) as u16
}

pub fn render(app: &App, frame: &mut Frame) {
    let area = frame.area();
    let [title, body, status, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);

    frame.render_widget(
        Paragraph::new(app.title()).style(Style::new().add_modifier(Modifier::REVERSED)),
        title,
    );

    let e = &app.editor;
    let digits = dump::offset_digits(e.doc().len());
    let needed = grid_columns(e.width(), digits);
    let (grid, side) = if body.width > needed + INSPECTOR {
        let [grid, _, side] = Layout::horizontal([
            Constraint::Length(needed),
            Constraint::Length(1),
            Constraint::Length(INSPECTOR),
        ])
        .areas(body);
        (grid, Some(side))
    } else {
        (body, None)
    };
    render_grid(app, frame, grid, digits);
    if let Some(side) = side {
        render_inspector(app, frame, side);
    }

    let line = match app.prompt_label() {
        Some(label) => Line::from(vec![
            Span::styled(label, Style::new().fg(Color::Yellow)),
            Span::raw(app.input.clone()),
            Span::styled(" ", Style::new().add_modifier(Modifier::REVERSED)),
        ]),
        None => {
            let left = app.status_left();
            let right = app.status_right();
            let color = match app.status.as_ref().map(|(tone, _)| *tone) {
                Some(Tone::Bad) => Color::Red,
                _ => Color::Reset,
            };
            let room = status.width as usize;
            let gap = room.saturating_sub(left.chars().count() + right.chars().count() + 1);
            Line::from(vec![
                Span::styled(left, Style::new().fg(color)),
                Span::raw(" ".repeat(gap.max(1))),
                Span::styled(right, Style::new().fg(Color::DarkGray)),
            ])
        }
    };
    frame.render_widget(Paragraph::new(line), status);
    frame.render_widget(
        Paragraph::new(KEYS).style(Style::new().fg(Color::DarkGray)),
        keys,
    );
}

fn render_grid(app: &App, frame: &mut Frame, area: Rect, digits: usize) {
    let e = &app.editor;
    let width = e.width();
    let w = width as u64;
    let buffer = e.doc().buffer();
    let cursor = e.cursor();
    let cursor_row = cursor / w;
    let selection = e.selection();
    let matches = app.visible_matches();
    let selected = |at: u64| selection.as_ref().is_some_and(|r| r.contains(&at));
    let matched = |at: u64| matches.iter().any(|r| r.contains(&at));

    let mut lines = Vec::with_capacity(area.height as usize);
    // The header: each column's offset within a row.
    let mut header = vec![Span::raw(" ".repeat(digits + 2))];
    for i in 0..width {
        if i > 0 && i % 8 == 0 {
            header.push(Span::raw(" "));
        }
        let style = if i as u64 == cursor % w {
            Style::new().add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(Color::DarkGray)
        };
        header.push(Span::styled(format!("{i:02x}"), style));
        header.push(Span::raw(" "));
    }
    lines.push(Line::from(header));

    let rows = dump::rows(e.doc().len(), width);
    let last = rows.min(app.view.top + app.view.fits as u64);
    for row in app.view.top..last {
        let start = row * w;
        let bytes = buffer.slice(start..start + w);
        let edited = buffer.edited(start..start + w);
        let mine = row == cursor_row;
        let offset_style = if mine {
            Style::new().add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(Color::DarkGray)
        };
        let mut hex = vec![Span::styled(format!("{start:0digits$x}  "), offset_style)];
        let mut text = vec![Span::styled("|", Style::new().fg(Color::DarkGray))];
        for i in 0..width {
            if i > 0 && i % 8 == 0 {
                hex.push(Span::raw(" "));
            }
            let at = start + i as u64;
            let Some(&b) = bytes.get(i) else {
                // Past the end: only the cursor shows, where typing appends.
                let here = at == cursor;
                let blank = if here {
                    Style::new().add_modifier(Modifier::REVERSED)
                } else {
                    Style::new()
                };
                hex.push(Span::styled(
                    "  ",
                    if e.pane() == Pane::Hex {
                        blank
                    } else {
                        Style::new()
                    },
                ));
                hex.push(Span::raw(" "));
                if here && e.pane() == Pane::Text {
                    text.push(Span::styled(" ", blank));
                }
                continue;
            };
            let mut style = Style::new().fg(class_color(Class::of(b)));
            if edited.get(i).copied().unwrap_or(false) {
                style = style.add_modifier(Modifier::UNDERLINED | Modifier::BOLD);
            }
            if selected(at) {
                style = style.bg(Color::Blue).fg(Color::White);
            } else if matched(at) {
                style = style.bg(Color::Yellow).fg(Color::Black);
            }
            let (hex_style, text_style) = if at == cursor {
                let lit = style.add_modifier(Modifier::REVERSED);
                let other = style.add_modifier(Modifier::UNDERLINED);
                match e.pane() {
                    Pane::Hex => (lit, other),
                    Pane::Text => (other, lit),
                }
            } else {
                (style, style)
            };
            if at == cursor && e.half_typed() && e.pane() == Pane::Hex {
                // The high digit is typed; the low one is next.
                let s = format!("{b:02x}");
                hex.push(Span::styled(s[..1].to_string(), style));
                hex.push(Span::styled(s[1..].to_string(), hex_style));
            } else {
                hex.push(Span::styled(format!("{b:02x}"), hex_style));
            }
            hex.push(Span::raw(" "));
            text.push(Span::styled(dump::glyph(b).to_string(), text_style));
        }
        text.push(Span::styled("|", Style::new().fg(Color::DarkGray)));
        hex.push(Span::raw(" "));
        hex.extend(text);
        lines.push(Line::from(hex));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn render_inspector(app: &App, frame: &mut Frame, area: Rect) {
    let e = &app.editor;
    let at = e.inspect_at();
    let mut lines = vec![Line::styled(
        match e.selection() {
            Some(r) => format!("at {at:#x}, {} selected", r.end - r.start),
            None => format!("at {at:#x}"),
        },
        Style::new().fg(Color::DarkGray),
    )];
    for reading in e.inspect() {
        let value = reading.value.clone().unwrap_or_else(|| "-".into());
        let style = if reading.beyond || reading.value.is_none() {
            Style::new().fg(Color::DarkGray)
        } else {
            Style::new()
        };
        lines.push(Line::from(vec![
            Span::styled(
                format!("{:<9}", short(reading.name)),
                Style::new().fg(Color::DarkGray),
            ),
            Span::styled(value, style),
        ]));
    }
    let title = format!(" Inspector ({}) ", e.endian().short());
    frame.render_widget(
        Paragraph::new(lines).block(Block::new().borders(Borders::LEFT).title(title)),
        area,
    );
}

/// The inspector's names, short enough for a terminal column.
fn short(name: &str) -> &str {
    match name {
        "Unix time (u32)" => "time u32",
        "Unix time (i64)" => "time i64",
        "ULEB128" => "uleb128",
        "SLEB128" => "sleb128",
        other => other,
    }
}
