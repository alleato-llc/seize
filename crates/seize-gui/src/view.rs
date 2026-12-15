//! The window, drawn from [`App`]. Layout only: what is shown and what is
//! allowed is the app's (and the core's), asked through their methods.

use iced::widget::{button as raw_button, column, container, row, scrollable, Column, Space};
use iced::{Alignment, Element, Font, Length};
use rime::icons::glyph;
use rime::theme::{self, Palette};
use rime::typography::text;
use rime::widgets::{
    button, card, empty_state, section, segmented, select, status_bar, text_field, title_bar,
    IconPlace,
};
use seize_core::copy::Style;
use seize_core::dump;
use seize_core::inspect::Endian;
use seize_core::search::Query;
use seize_core::Mode;

use crate::app::{App, Message, Side, Tone, WindowAction, FIND_FIELD, GOTO_FIELD};
use crate::grid::Grid;

/// Width of the side panel.
const SIDE: f32 = 340.0;
/// Values longer than this go on a line of their own, under their name.
const SHORT_VALUE: usize = 22;
/// A field's value is cut to this many characters in its row.
const FIELD_VALUE: usize = 26;
/// Height of a field's row, chevron or not.
const FIELD_ROW: f32 = 22.0;
/// How far each level of fields is set in.
const FIELD_INDENT: f32 = 12.0;

/// Build the whole window.
pub fn view(app: &App) -> Element<'_, Message> {
    let p = app.palette();
    let _scope = theme::enter(p);

    let mut window = column![];
    if app.title_bar {
        let mut bar = title_bar(&app.title_text).system_buttons(true);
        if let Some(icon) = crate::icon::mark() {
            bar = bar.icon(icon).icon_place(IconPlace::End);
        }
        window = window.push(
            bar.on_drag(Message::Window(WindowAction::Drag))
                .on_close(Message::Window(WindowAction::Close))
                .on_minimize(Message::Window(WindowAction::Minimize))
                .on_zoom(Message::Window(WindowAction::Zoom)),
        );
    }

    let body: Element<'_, Message> = if app.is_blank() {
        container(
            empty_state("No file open")
                .blurb("Open a file or drop one on the window. Typing starts a new one.")
                .action(button::primary("Open\u{2026}", Message::Open))
                .hint("\u{2318}O open  \u{00b7}  \u{2318}F find  \u{00b7}  \u{2318}L go to  \u{00b7}  Tab switches hex and text"),
        )
        .center(Length::Fill)
        .into()
    } else {
        row![
            container(grid(app, p))
                .width(Length::Fill)
                .height(Length::Fill),
            container(scrollable(side(app, p)).spacing(6))
                .width(SIDE)
                .height(Length::Fill),
        ]
        .spacing(14)
        .into()
    };

    let status = status_bar_with(app, p);
    window
        .push(
            container(column![toolbar(app), body].spacing(12))
                .padding([10, 14])
                .height(Length::Fill),
        )
        .push(status)
        .into()
}

fn status_bar_with<'a>(app: &App, p: Palette) -> Element<'a, Message> {
    let left = app.status_left();
    let right = app.status_right();
    match app.status_tone() {
        Some(Tone::Bad) => rime::widgets::status_bar_content(
            row![
                text(left).size(12).color(p.danger),
                Space::new().width(Length::Fill),
                text(right).size(12).color(p.muted),
            ]
            .align_y(Alignment::Center),
        ),
        _ => status_bar(&left, &right),
    }
}

fn toolbar(app: &App) -> Element<'_, Message> {
    let editor = &app.editor;
    let file = row![
        button::secondary("New", Message::New),
        button::secondary("Open\u{2026}", Message::Open),
        button::secondary("Save", Message::Save),
    ]
    .spacing(6);
    let mut history = row![].spacing(2);
    let doc = editor.doc();
    history = history
        .push(
            button::icon(glyph::UNDO, Message::Undo)
                .on_press_maybe(doc.can_undo().then_some(Message::Undo)),
        )
        .push(
            button::icon(glyph::REDO, Message::Redo)
                .on_press_maybe(doc.can_redo().then_some(Message::Redo)),
        );

    let mode = segmented(
        &[("Overwrite", Mode::Overwrite), ("Insert", Mode::Insert)],
        editor.mode(),
        Message::Mode,
    );
    let width = select(App::widths(), Some(editor.width()), Message::Width).width(64);

    let goto = text_field("Go to: 0x200, end-16, +4k", &app.goto, Message::GotoInput)
        .id(GOTO_FIELD)
        .on_submit(Message::GotoSubmit)
        .width(210);

    let find = text_field(
        match app.query {
            Query::Hex => "Find hex: 4d 5a ?? 00",
            Query::Text => "Find text",
            Query::Utf16 => "Find UTF-16 text",
        },
        &app.find,
        Message::FindInput,
    )
    .id(FIND_FIELD)
    .on_submit(Message::FindNext)
    .width(230);
    let query = select(&Query::ALL[..], Some(app.query), Message::FindQuery).width(92);
    let case = if app.query == Query::Hex {
        None
    } else {
        Some(segmented(
            &[("Aa", false), ("a=A", true)],
            app.ignore_case,
            |_| Message::IgnoreCase,
        ))
    };
    let mut search = row![query, find].spacing(6).align_y(Alignment::Center);
    if let Some(case) = case {
        search = search.push(case);
    }
    search = search
        .push(button::icon(glyph::CHEVRON_LEFT, Message::FindPrevious))
        .push(button::icon(glyph::CHEVRON_RIGHT, Message::FindNext));

    row![
        file,
        history,
        mode,
        width,
        Space::new().width(Length::Fill),
        goto,
        search,
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .into()
}

fn grid(app: &App, p: Palette) -> Element<'_, Message> {
    let editor = &app.editor;
    let doc = editor.doc();
    let (bands, field) = app.field_bands();
    container(Grid {
        rows: app.rows(),
        top: app.top,
        total_rows: app.total_rows(),
        fits: app.fits,
        width: editor.width(),
        digits: dump::offset_digits(doc.len()),
        len: doc.len(),
        cursor: editor.cursor(),
        half: editor.half_typed(),
        pane: editor.pane(),
        selection: editor.selection(),
        matches: app.visible_matches(),
        bands,
        field,
        palette: p,
        on_event: Box::new(Message::Grid),
    })
    .style(move |_| container::Style {
        border: iced::Border {
            color: p.hairline,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..container::Style::default()
    })
    .padding(1)
    .into()
}

fn side(app: &App, p: Palette) -> Column<'_, Message> {
    let editor = &app.editor;

    let mut inspector = column![row![
        section("Inspector"),
        Space::new().width(Length::Fill),
        segmented(
            &[("LE", Endian::Little), ("BE", Endian::Big)],
            editor.endian(),
            Message::Endian,
        ),
    ]
    .align_y(Alignment::Center),]
    .spacing(4);
    inspector = inspector.push(text(app.inspector_caption()).size(11).color(p.muted));
    for reading in editor.inspect() {
        let shown = reading.value.clone().unwrap_or_else(|| "\u{2014}".into());
        let name = text(reading.name).size(12).color(p.muted);
        // A value read partly from past the selection is shown, but faded.
        let ink = if reading.beyond { p.muted } else { p.ink };
        let value = text(shown).size(12).font(Font::MONOSPACE).color(ink);
        if reading
            .value
            .as_ref()
            .is_some_and(|v| v.chars().count() > SHORT_VALUE)
        {
            inspector = inspector.push(column![name, value].spacing(2));
        } else {
            inspector = inspector.push(row![name.width(112), value].spacing(8));
        }
    }

    let mut copy = column![section("Copy as")].spacing(8);
    copy = copy.push(
        row![
            select(&Style::ALL[..], Some(app.copy_style), Message::CopyStyle).width(Length::Fill),
            button::secondary("Copy", Message::CopyAs),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    );
    let what = match editor.selection() {
        Some(r) => format!(
            "{} selected bytes  \u{00b7}  \u{21e7}\u{2318}C",
            r.end - r.start
        ),
        None => "The byte at the cursor  \u{00b7}  select with Shift".to_string(),
    };
    copy = copy.push(text(what).size(11).color(p.muted));

    let mut keys = column![section("Keys")].spacing(3);
    for (k, what) in [
        ("Tab", "hex or text column"),
        ("\u{2318}I / Insert", "overwrite or insert"),
        ("\u{2318}F, \u{2318}G", "find, find next"),
        ("\u{2318}L", "go to an offset"),
        ("\u{2318}C / \u{2318}V", "copy, paste (as hex in hex)"),
        ("\u{2318}Z, \u{21e7}\u{2318}Z", "undo, redo"),
        ("\u{2318}T", "fields or inspector"),
        ("\u{2325}\u{2191}, \u{2325}\u{2193}", "previous, next field"),
        ("\u{2318}E", "select the field (again: wider)"),
    ] {
        keys = keys.push(
            row![
                text(k).size(11).color(p.ink).width(112),
                text(what).size(11).color(p.muted),
            ]
            .spacing(8),
        );
    }

    let switch = segmented(
        &[("Inspector", Side::Inspector), ("Fields", Side::Fields)],
        app.side,
        Message::Side,
    );
    let main = match app.side {
        Side::Inspector => card(inspector),
        Side::Fields => card(fields(app, p)),
    };
    let mut panel = column![switch, main, card(copy)].spacing(12);
    if let Some(error) = &app.find_error {
        panel = panel.push(card(
            column![
                section("Find"),
                text(error.clone()).size(12).color(p.danger)
            ]
            .spacing(6),
        ));
    }
    // Room on the right for the scroll bar.
    panel.push(card(keys)).padding(iced::Padding {
        right: 12.0,
        ..iced::Padding::ZERO
    })
}

/// `text` cut to `most` characters.
fn cut(text: String, most: usize) -> String {
    if text.chars().count() <= most {
        return text;
    }
    let mut short: String = text.chars().take(most.saturating_sub(1)).collect();
    short.push('\u{2026}');
    short
}

/// The file's fields: which format, the rows round the one picked, and
/// what that one is.
fn fields(app: &App, p: Palette) -> Column<'_, Message> {
    let mut panel = column![row![
        section("Fields"),
        Space::new().width(Length::Fill),
        select(
            &app.format_choices[..],
            Some(app.format_choice()),
            Message::Format
        )
        .width(150),
    ]
    .align_y(Alignment::Center)]
    .spacing(4);
    let outline = app.outline.as_ref();
    let Some(tree) = outline.and_then(|o| o.tree()) else {
        let why = outline
            .and_then(|o| o.why_none())
            .unwrap_or("Reading\u{2026}");
        return panel
            .push(text(why.to_string()).size(12).color(p.muted))
            .push(
                text("Choose a format above, or open a .ksy.")
                    .size(11)
                    .color(p.muted),
            )
            .push(button::secondary("Open .ksy\u{2026}", Message::OpenFormat));
    };
    let outline = outline.expect("there is a tree");
    panel = panel.push(
        row![
            text(format!(
                "{} fields",
                rime::format::grouped(tree.nodes.len() as u64)
            ))
            .size(11)
            .color(p.muted),
            Space::new().width(Length::Fill),
            button::ghost_compact("Open .ksy\u{2026}", Message::OpenFormat),
        ]
        .align_y(Alignment::Center),
    );
    let picked = outline.picked();
    let (rows, total) = app.field_rows();
    let mut list = column![].spacing(0);
    for r in &rows {
        let node = &tree.nodes[r.index];
        let toggle: Element<'_, Message> = if r.has_fields {
            let glyph = if r.open {
                glyph::CHEVRON_DOWN
            } else {
                glyph::CHEVRON_RIGHT
            };
            button::icon(glyph, Message::FieldToggle(r.index))
                .padding(0)
                .width(22)
                .into()
        } else {
            Space::new().width(22).into()
        };
        let name_ink = if node.problem.is_some() {
            p.danger
        } else {
            p.ink
        };
        let value = cut(tree.show(r.index), FIELD_VALUE);
        let line = row![
            Space::new().width(FIELD_INDENT * r.depth as f32),
            toggle,
            text(node.name.clone()).size(12).color(name_ink),
            Space::new().width(Length::Fill),
            text(value).size(11).font(Font::MONOSPACE).color(p.muted),
        ]
        .spacing(4)
        .height(FIELD_ROW)
        .align_y(Alignment::Center);
        let chosen = Some(r.index) == picked;
        list = list.push(
            raw_button(line)
                .on_press(Message::Field(r.index))
                .padding([0, 4])
                .width(Length::Fill)
                .style(move |_, status| raw_button::Style {
                    background: if chosen {
                        Some(iced::Background::Color(crate::grid::tint(p.accent, 0.18)))
                    } else if status == raw_button::Status::Hovered {
                        Some(iced::Background::Color(crate::grid::tint(p.ink, 0.05)))
                    } else {
                        None
                    },
                    text_color: p.ink,
                    border: iced::Border {
                        radius: 4.0.into(),
                        ..iced::Border::default()
                    },
                    ..raw_button::Style::default()
                }),
        );
    }
    panel = panel.push(list);
    if total > rows.len() {
        panel = panel.push(
            text(format!(
                "{} of {} rows, round the one picked",
                rows.len(),
                rime::format::grouped(total as u64)
            ))
            .size(11)
            .color(p.muted),
        );
    }
    if let Some(i) = picked.or_else(|| tree.problems().next()) {
        let node = &tree.nodes[i];
        let place = match &node.bits {
            Some(b) => format!(
                "{} bits at {:#x}.{}",
                b.end - b.start,
                b.start / 8,
                b.start % 8
            ),
            None if node.range.is_empty() => "worked out, not read".into(),
            None => format!(
                "{} bytes at {:#x}",
                node.range.end - node.range.start,
                node.range.start
            ),
        };
        let mut about = column![
            text(tree.path(i))
                .size(12)
                .font(Font::MONOSPACE)
                .color(p.ink),
            text(format!("{}  \u{00b7}  {place}", node.ty))
                .size(11)
                .color(p.muted),
        ]
        .spacing(2);
        if let Some(problem) = &node.problem {
            about = about.push(text(problem.clone()).size(12).color(p.danger));
        }
        if let Some(doc) = &node.doc {
            about = about.push(text(doc.trim().to_string()).size(11).color(p.muted));
        }
        panel = panel.push(Space::new().height(6)).push(about);
    }
    if let Some(why) = &tree.stopped {
        panel = panel.push(
            text(format!("{why}; the rest is not read"))
                .size(12)
                .color(p.danger),
        );
    }
    panel
}
