//! A frame drawn from [`App`]: the title, the grid, the inspector or the
//! file's fields beside it when the terminal is wide enough, the status line (or the prompt) and a
//! line of keys. Drawing only; nothing here decides anything.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::Frame;
use seize_core::dump::{self, Class};
use seize_core::Pane;

use crate::app::{App, Side, Tone};

/// Columns the inspector takes, when there is room for it.
pub const INSPECTOR: u16 = 38;

/// The keys line.
const KEYS: &str = " ^S save ^Q quit ^F find ^N/^P next ^G go to Tab hex/text ^R insert ^C/^K copy ^V paste ^Z/^Y undo ^W width ^E endian";

/// The keys line while the fields are shown.
const FIELD_KEYS: &str = " ^T inspector  Alt+\u{2191}/\u{2193} previous/next field  ^L select field (again: the one around it)  ^D format";

/// The background of the bytes of the field picked.
const FIELD_BG: Color = Color::Indexed(238);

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
        match app.side {
            Side::Inspector => render_inspector(app, frame, side),
            Side::Fields => render_fields(app, frame, side),
        }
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
    let keys_text = match app.side {
        Side::Inspector => KEYS,
        Side::Fields => FIELD_KEYS,
    };
    frame.render_widget(
        Paragraph::new(keys_text).style(Style::new().fg(Color::DarkGray)),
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
    let field = app.field_span();
    let in_field = |at: u64| field.as_ref().is_some_and(|r| r.contains(&at));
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
            } else if in_field(at) {
                style = style.bg(FIELD_BG);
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
    let title = format!(" Inspector ({})  ^T fields ", e.endian().short());
    frame.render_widget(
        Paragraph::new(lines).block(Block::new().borders(Borders::LEFT).title(title)),
        area,
    );
}

/// The file's fields, as rows round the one picked, and below them what
/// the picked one is.
fn render_fields(app: &App, frame: &mut Frame, area: Rect) {
    let dim = Style::new().fg(Color::DarkGray);
    let room = area.width.saturating_sub(1) as usize;
    let fit = |text: String| -> String {
        if text.chars().count() > room {
            let mut cut: String = text.chars().take(room.saturating_sub(1)).collect();
            cut.push('\u{2026}');
            cut
        } else {
            text
        }
    };
    let outline = app.outline.as_ref();
    let tree = outline.and_then(|o| o.tree());
    let title = match tree {
        Some(t) => format!(" Fields: {} ", t.format),
        None => " Fields ".to_string(),
    };
    let block = Block::new().borders(Borders::LEFT).title(title);
    let Some(tree) = tree else {
        let why = outline
            .and_then(|o| o.why_none())
            .unwrap_or("Reading\u{2026}");
        let lines = vec![
            Line::raw(fit(why.to_string())),
            Line::styled(fit("^D to name a format".into()), dim),
        ];
        frame.render_widget(Paragraph::new(lines).block(block), area);
        return;
    };
    let outline = outline.expect("there is a tree");
    let rows = outline.rows();
    let picked = outline.picked();
    // Room for the rows, and four lines about the field picked.
    let height = area.height as usize;
    let about = 4.min(height.saturating_sub(1));
    let fits = height.saturating_sub(about).max(1);
    let at = picked
        .and_then(|p| rows.iter().position(|r| r.index == p))
        .unwrap_or(0);
    let top = at
        .saturating_sub(fits / 2)
        .min(rows.len().saturating_sub(fits));
    let mut lines = Vec::with_capacity(height);
    for row in rows.iter().skip(top).take(fits) {
        let node = &tree.nodes[row.index];
        let mark = match (row.has_fields, row.open) {
            (true, true) => "\u{25be} ",
            (true, false) => "\u{25b8} ",
            _ => "  ",
        };
        let value = tree.show(row.index);
        let mut text = format!("{}{mark}{}", " ".repeat(row.depth), node.name);
        if !value.is_empty() {
            text.push_str(" = ");
            text.push_str(&value);
        }
        let mut style = Style::new();
        if node.problem.is_some() {
            style = style.fg(Color::Red);
        }
        if Some(row.index) == picked {
            style = style.add_modifier(Modifier::REVERSED);
        }
        lines.push(Line::styled(fit(text), style));
    }
    while lines.len() < fits {
        lines.push(Line::raw(""));
    }
    if let Some(p) = picked {
        let node = &tree.nodes[p];
        let size = node.range.end - node.range.start;
        let place = match &node.bits {
            Some(b) => format!(
                "{} bits at {:#x}.{}",
                b.end - b.start,
                b.start / 8,
                b.start % 8
            ),
            None => format!("{size} bytes at {:#x}", node.range.start),
        };
        lines.push(Line::raw(fit(tree.path(p))));
        lines.push(Line::styled(
            fit(format!("{}  \u{00b7}  {place}", node.ty)),
            dim,
        ));
        match (&node.problem, &node.doc) {
            (Some(problem), _) => lines.push(Line::styled(
                fit(format!("! {problem}")),
                Style::new().fg(Color::Red),
            )),
            (None, Some(doc)) => {
                let first = doc.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
                lines.push(Line::styled(fit(first.trim().to_string()), dim));
            }
            _ => {}
        }
    }
    if picked.is_none() {
        // Nothing at the cursor: say the first thing that went wrong.
        if let Some(i) = tree.problems().next() {
            let problem = tree.nodes[i].problem.as_deref().unwrap_or("");
            lines.push(Line::raw(fit(tree.path(i))));
            lines.push(Line::styled(
                fit(format!("! {problem}")),
                Style::new().fg(Color::Red),
            ));
        }
    }
    if let Some(why) = &tree.stopped {
        lines.push(Line::styled(
            fit(format!("! {why}")),
            Style::new().fg(Color::Red),
        ));
    }
    frame.render_widget(Paragraph::new(lines).block(block), area);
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
