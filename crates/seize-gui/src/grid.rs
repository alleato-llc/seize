//! The hex grid: offsets, hex and characters, for the rows on screen only.
//!
//! It draws what it is given and turns the pointer into [`GridEvent`]s; the
//! app owns the cursor, the selection and where the view is scrolled to,
//! and hands over only the rows that fit, so a 4 GB file costs what a
//! 4 KB one does. It also says how many rows fit ([`GridEvent::Fits`]),
//! which is how the app knows what to hand over.
//!
//! Painted with `fill_quad` and `fill_text` rather than a canvas, so it
//! renders headless and follows the palette. A candidate for rime once a
//! second app wants it.

use std::ops::Range;

use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::text::{self, Paragraph as _, Text};
use iced::advanced::widget::{tree, Tree};
use iced::advanced::{renderer, Clipboard, Shell, Widget};
use iced::{
    alignment, keyboard, mouse, window, Background, Border, Color, Element, Event, Font, Length,
    Pixels, Point, Rectangle, Shadow, Size,
};
use rime::theme::Palette;
use seize_core::dump::{self, Class};
use seize_core::Pane;

/// Size of the grid's text.
pub const TEXT_SIZE: f32 = 13.0;
/// Height of a row.
pub const ROW: f32 = 20.0;
/// Height of the column header.
pub const HEADER: f32 = 24.0;
/// Room around the columns.
const PAD: f32 = 12.0;
/// Characters between the offsets, the hex and the text.
const GAP: usize = 2;
/// Width of the scroll bar.
const BAR: f32 = 10.0;
/// Shortest the scroll bar's thumb gets.
const THUMB_MIN: f32 = 24.0;
/// Rows a notch of the wheel scrolls.
const WHEEL_ROWS: f32 = 3.0;

/// One row on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub offset: u64,
    pub bytes: Vec<u8>,
    /// For each byte, whether it was changed since the file was opened.
    pub edited: Vec<bool>,
}

/// What the pointer did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GridEvent {
    /// A press on a byte (or the place past the end): put the cursor there,
    /// in that column, extending the selection if Shift was down.
    Press {
        offset: u64,
        pane: Pane,
        extend: bool,
    },
    /// The pointer dragged on from a press, to this byte.
    Drag { offset: u64 },
    /// The wheel: this many rows on (back if negative).
    Scroll(i64),
    /// The scroll bar: show from this row.
    ScrollTo(u64),
    /// This many rows fit.
    Fits(usize),
}

/// What the grid shows.
pub struct Grid<'a, M> {
    pub rows: Vec<Row>,
    /// The first row shown, counted from the start of the file.
    pub top: u64,
    /// How many rows the whole file takes.
    pub total_rows: u64,
    /// How many rows the app thinks fit.
    pub fits: usize,
    pub width: usize,
    /// Hex digits in an offset.
    pub digits: usize,
    pub len: u64,
    pub cursor: u64,
    pub half: bool,
    pub pane: Pane,
    pub selection: Option<Range<u64>>,
    pub matches: Vec<Range<u64>>,
    /// The file's fields on screen, by where they start, each with whether
    /// it takes the other shade (so neighbours tell apart).
    pub bands: Vec<(Range<u64>, bool)>,
    /// The bytes of the field picked.
    pub field: Option<Range<u64>>,
    pub palette: Palette,
    pub on_event: Box<dyn Fn(GridEvent) -> M + 'a>,
}

/// What the grid keeps between frames.
#[derive(Default)]
struct State {
    /// Width of one character of the monospace font.
    char_width: f32,
    /// A press is being dragged into a selection.
    selecting: bool,
    /// The scroll bar's thumb is being dragged, held this far below its top.
    thumb: Option<f32>,
    /// Wheel movement in pixels not yet a whole row.
    pixels: f32,
    /// The keyboard's modifiers, for Shift-click.
    modifiers: keyboard::Modifiers,
}

/// Where everything is, worked out from the bounds and the font.
#[derive(Clone, Copy, Debug)]
struct Geometry {
    bounds: Rectangle,
    cw: f32,
    width: usize,
    digits: usize,
}

impl Geometry {
    fn body(&self) -> Rectangle {
        Rectangle {
            y: self.bounds.y + HEADER,
            height: (self.bounds.height - HEADER).max(0.0),
            ..self.bounds
        }
    }

    /// The character column the hex starts at.
    fn hex_col(&self) -> usize {
        self.digits + GAP
    }

    /// The character column (from the hex's start) of byte `i`'s hex.
    fn hex_of(i: usize) -> usize {
        i * 3 + i / 8
    }

    /// How many characters the hex takes.
    fn hex_chars(&self) -> usize {
        Self::hex_of(self.width - 1) + 2
    }

    /// The character column the text starts at.
    fn text_col(&self) -> usize {
        self.hex_col() + self.hex_chars() + GAP
    }

    fn x(&self, col: usize) -> f32 {
        self.bounds.x + PAD + col as f32 * self.cw
    }

    fn row_y(&self, row: usize) -> f32 {
        self.bounds.y + HEADER + row as f32 * ROW
    }

    /// Byte `i`'s cell in `pane`, on screen row `row`.
    fn cell(&self, pane: Pane, row: usize, i: usize) -> Rectangle {
        let (col, chars) = match pane {
            Pane::Hex => (self.hex_col() + Self::hex_of(i), 2),
            Pane::Text => (self.text_col() + i, 1),
        };
        Rectangle {
            x: self.x(col) - 1.0,
            y: self.row_y(row),
            width: chars as f32 * self.cw + 2.0,
            height: ROW,
        }
    }

    /// How many rows fit.
    fn fits(&self) -> usize {
        (self.body().height / ROW).floor().max(1.0) as usize
    }

    fn bar(&self) -> Rectangle {
        let body = self.body();
        Rectangle {
            x: body.x + body.width - BAR,
            width: BAR,
            ..body
        }
    }

    /// The pane and byte within a row under `x`.
    fn column_at(&self, x: f32) -> (Pane, usize) {
        let col = ((x - self.bounds.x - PAD) / self.cw).max(0.0);
        let text = self.text_col() as f32 - GAP as f32 / 2.0;
        if col >= text {
            let i = (col - self.text_col() as f32).max(0.0) as usize;
            return (Pane::Text, i.min(self.width - 1));
        }
        let hex = (col - self.hex_col() as f32).max(0.0) as usize;
        // Each byte owns its two digits, the space after and, at the end
        // of a group of eight, the gap.
        let i = (0..self.width)
            .rev()
            .find(|&i| Self::hex_of(i) <= hex)
            .unwrap_or(0);
        (Pane::Hex, i)
    }
}

impl<M> Grid<'_, M> {
    fn geometry(&self, bounds: Rectangle, cw: f32) -> Geometry {
        Geometry {
            bounds,
            cw: if cw > 0.0 { cw } else { TEXT_SIZE * 0.6 },
            width: self.width.max(1),
            digits: self.digits,
        }
    }

    /// The offset under `point`, kept within the file and to rows that
    /// exist (above the rows is the first, below them the last).
    fn offset_at(&self, g: &Geometry, point: Point) -> (u64, Pane) {
        let row = ((point.y - g.row_y(0)) / ROW).floor();
        let row = (self.top as i64 + row as i64).max(0) as u64;
        let row = row.min(self.total_rows.saturating_sub(1));
        let (pane, i) = g.column_at(point.x);
        ((row * self.width as u64 + i as u64).min(self.len), pane)
    }

    /// The scroll bar's thumb, if the file is longer than fits.
    fn thumb(&self, g: &Geometry) -> Option<Rectangle> {
        let fits = g.fits() as u64;
        if self.total_rows <= fits {
            return None;
        }
        let bar = g.bar();
        let height = (bar.height * fits as f32 / self.total_rows as f32).max(THUMB_MIN);
        let room = bar.height - height;
        let last = (self.total_rows - fits) as f32;
        let y = bar.y + room * (self.top as f32 / last).min(1.0);
        Some(Rectangle { y, height, ..bar })
    }

    /// The top row for the thumb's top at `y`.
    fn top_at(&self, g: &Geometry, y: f32) -> u64 {
        let fits = g.fits() as u64;
        let Some(thumb) = self.thumb(g) else {
            return 0;
        };
        let bar = g.bar();
        let room = (bar.height - thumb.height).max(1.0);
        let share = ((y - bar.y) / room).clamp(0.0, 1.0);
        (share as f64 * (self.total_rows - fits) as f64).round() as u64
    }
}

fn fill(renderer: &mut impl renderer::Renderer, bounds: Rectangle, color: Color) {
    renderer.fill_quad(
        renderer::Quad {
            bounds,
            border: Border::default(),
            shadow: Shadow::default(),
            snap: true,
        },
        Background::Color(color),
    );
}

fn outline(renderer: &mut impl renderer::Renderer, bounds: Rectangle, color: Color) {
    renderer.fill_quad(
        renderer::Quad {
            bounds,
            border: Border {
                color,
                width: 1.5,
                radius: 3.0.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        },
        Background::Color(Color::TRANSPARENT),
    );
}

/// `color` at `alpha`: the light shades behind bytes and rows.
pub fn tint(color: Color, alpha: f32) -> Color {
    Color { a: alpha, ..color }
}

fn write<Renderer: text::Renderer<Font = Font>>(
    renderer: &mut Renderer,
    content: String,
    at: Point,
    color: Color,
    clip: Rectangle,
) {
    renderer.fill_text(
        Text {
            content,
            bounds: Size::new(f32::INFINITY, ROW),
            size: Pixels(TEXT_SIZE),
            line_height: text::LineHeight::default(),
            font: Font::MONOSPACE,
            align_x: text::Alignment::Left,
            align_y: alignment::Vertical::Center,
            shaping: text::Shaping::Basic,
            wrapping: text::Wrapping::None,
        },
        Point::new(at.x, at.y + ROW / 2.0),
        color,
        clip,
    );
}

/// The colour a byte is written in, by its class.
pub fn class_color(p: &Palette, class: Class) -> Color {
    match class {
        Class::Zero => p.muted,
        Class::Printable => p.accent,
        Class::Whitespace => p.success,
        Class::Control => p.danger,
        Class::High => p.warn,
    }
}

impl<M, Theme, Renderer> Widget<M, Theme, Renderer> for Grid<'_, M>
where
    Renderer: text::Renderer<Font = Font>,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &Renderer, limits: &Limits) -> Node {
        let state = tree.state.downcast_mut::<State>();
        if state.char_width == 0.0 {
            let sample = "0123456789abcdef";
            let width = Renderer::Paragraph::with_text(Text {
                content: sample,
                bounds: Size::INFINITE,
                size: Pixels(TEXT_SIZE),
                line_height: text::LineHeight::default(),
                font: Font::MONOSPACE,
                align_x: text::Alignment::Left,
                align_y: alignment::Vertical::Top,
                shaping: text::Shaping::Basic,
                wrapping: text::Wrapping::None,
            })
            .min_width();
            state.char_width = width / sample.len() as f32;
        }
        Node::new(limits.resolve(Length::Fill, Length::Fill, Size::ZERO))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let g = self.geometry(layout.bounds(), state.char_width);

        let fits = g.fits();
        if fits != self.fits {
            shell.publish((self.on_event)(GridEvent::Fits(fits)));
        }

        match event {
            Event::Window(window::Event::RedrawRequested(_)) => {}
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                state.modifiers = *modifiers;
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(at) = cursor.position_over(g.body()) else {
                    return;
                };
                if let Some(thumb) = self.thumb(&g) {
                    if g.bar().contains(at) {
                        let grab = if thumb.contains(at) {
                            at.y - thumb.y
                        } else {
                            thumb.height / 2.0
                        };
                        state.thumb = Some(grab);
                        let top = self.top_at(&g, at.y - grab);
                        shell.publish((self.on_event)(GridEvent::ScrollTo(top)));
                        shell.capture_event();
                        return;
                    }
                }
                let (offset, pane) = self.offset_at(&g, at);
                state.selecting = true;
                shell.publish((self.on_event)(GridEvent::Press {
                    offset,
                    pane,
                    extend: state.modifiers.shift(),
                }));
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(grab) = state.thumb {
                    let top = self.top_at(&g, position.y - grab);
                    if top != self.top {
                        shell.publish((self.on_event)(GridEvent::ScrollTo(top)));
                    }
                    shell.capture_event();
                } else if state.selecting {
                    let (offset, _) = self.offset_at(&g, *position);
                    // Dragging past the top or bottom edge scrolls.
                    let body = g.body();
                    if position.y < body.y && self.top > 0 {
                        shell.publish((self.on_event)(GridEvent::Scroll(-1)));
                    } else if position.y > body.y + body.height {
                        shell.publish((self.on_event)(GridEvent::Scroll(1)));
                    }
                    shell.publish((self.on_event)(GridEvent::Drag { offset }));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.selecting = false;
                state.thumb = None;
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if !cursor.is_over(layout.bounds()) {
                    return;
                }
                let rows = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => -(y * WHEEL_ROWS).round() as i64,
                    mouse::ScrollDelta::Pixels { y, .. } => {
                        state.pixels -= y;
                        let rows = (state.pixels / ROW).trunc();
                        state.pixels -= rows * ROW;
                        rows as i64
                    }
                };
                if rows != 0 {
                    shell.publish((self.on_event)(GridEvent::Scroll(rows)));
                }
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        let g = self.geometry(layout.bounds(), state.char_width);
        if state.thumb.is_some() {
            return mouse::Interaction::Grabbing;
        }
        match cursor.position_over(g.body()) {
            Some(at) if self.thumb(&g).is_some() && g.bar().contains(at) => {
                mouse::Interaction::Grab
            }
            Some(_) => mouse::Interaction::Text,
            None => mouse::Interaction::None,
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let g = self.geometry(layout.bounds(), state.char_width);
        let p = self.palette;
        let bounds = layout.bounds();
        let width = g.width;
        fill(renderer, bounds, p.surface);

        // The header: each column's offset within a row, the cursor's lit.
        let cursor_col = (self.cursor % width as u64) as usize;
        let header_y = bounds.y + (HEADER - ROW) / 2.0;
        for i in 0..width {
            let color = if i == cursor_col { p.ink } else { p.muted };
            let x = g.x(g.hex_col() + Geometry::hex_of(i));
            write(
                renderer,
                format!("{i:02x}"),
                Point::new(x, header_y),
                color,
                bounds,
            );
            let x = g.x(g.text_col() + i);
            write(
                renderer,
                format!("{:x}", i % 16),
                Point::new(x, header_y),
                color,
                bounds,
            );
        }
        fill(
            renderer,
            Rectangle {
                y: bounds.y + HEADER - 1.0,
                height: 1.0,
                ..bounds
            },
            p.hairline,
        );

        let body = g.body();
        let selected = |offset: u64| self.selection.as_ref().is_some_and(|r| r.contains(&offset));
        let matched = |offset: u64| self.matches.iter().any(|r| r.contains(&offset));
        let cursor_row = self.cursor / width as u64;

        for (n, row) in self.rows.iter().enumerate().take(g.fits() + 1) {
            let y = g.row_y(n);
            if y > body.y + body.height {
                break;
            }
            let this_row = row.offset / width as u64;
            if this_row == cursor_row {
                fill(
                    renderer,
                    Rectangle {
                        y,
                        height: ROW,
                        ..body
                    },
                    tint(p.ink, 0.04),
                );
            }
            let offset_color = if this_row == cursor_row {
                p.ink
            } else {
                p.muted
            };
            write(
                renderer,
                format!("{:0digits$x}", row.offset, digits = g.digits),
                Point::new(g.x(0), y),
                offset_color,
                body,
            );

            // Fields: a light band each, neighbours in turn, the picked one
            // in the accent; matches and the selection go over them.
            let band_of = |offset: u64| {
                let after = self.bands.partition_point(|(r, _)| r.start <= offset);
                self.bands[..after]
                    .iter()
                    .rev()
                    .find(|(r, _)| r.contains(&offset))
            };
            let picked = |offset: u64| self.field.as_ref().is_some_and(|r| r.contains(&offset));
            for (i, _) in row.bytes.iter().enumerate() {
                let at = row.offset + i as u64;
                let band = band_of(at);
                let shade = if picked(at) {
                    tint(p.accent, 0.24)
                } else if let Some((_, other)) = band {
                    tint(p.ink, if *other { 0.08 } else { 0.04 })
                } else {
                    continue;
                };
                let next = at + 1;
                let joined = i + 1 < row.bytes.len()
                    && if picked(at) {
                        picked(next)
                    } else {
                        band.map(|(r, _)| r) == band_of(next).map(|(r, _)| r) && !picked(next)
                    };
                let hex = g.x(g.hex_col() + Geometry::hex_of(i));
                let hex_width = if joined {
                    (Geometry::hex_of(i + 1) - Geometry::hex_of(i)) as f32 * g.cw
                } else {
                    2.0 * g.cw
                };
                let y = g.row_y(n);
                fill(
                    renderer,
                    Rectangle::new(Point::new(hex, y), Size::new(hex_width, ROW)),
                    shade,
                );
                fill(
                    renderer,
                    Rectangle::new(Point::new(g.x(g.text_col() + i), y), Size::new(g.cw, ROW)),
                    shade,
                );
            }

            // Backgrounds: matches, then the selection over them.
            for (i, _) in row.bytes.iter().enumerate() {
                let at = row.offset + i as u64;
                let shade = if selected(at) {
                    Some(tint(p.accent, 0.28))
                } else if matched(at) {
                    Some(tint(p.warn, 0.35))
                } else {
                    None
                };
                if let Some(shade) = shade {
                    // Exact cells, so neighbours meet without overlapping.
                    let hex = g.x(g.hex_col() + Geometry::hex_of(i));
                    let mut hex_width = 2.0 * g.cw;
                    let next = row.offset + i as u64 + 1;
                    let joined = i + 1 < row.bytes.len()
                        && (selected(at) && selected(next) || !selected(at) && matched(next));
                    if joined {
                        // On to the next byte's digits, gap and all.
                        hex_width = (Geometry::hex_of(i + 1) - Geometry::hex_of(i)) as f32 * g.cw;
                    }
                    let y = g.row_y(n);
                    fill(
                        renderer,
                        Rectangle::new(Point::new(hex, y), Size::new(hex_width, ROW)),
                        shade,
                    );
                    let text = g.x(g.text_col() + i);
                    fill(
                        renderer,
                        Rectangle::new(Point::new(text, y), Size::new(g.cw, ROW)),
                        shade,
                    );
                }
                if row.edited.get(i).copied().unwrap_or(false) {
                    for pane in [Pane::Hex, Pane::Text] {
                        let cell = g.cell(pane, n, i);
                        fill(
                            renderer,
                            Rectangle {
                                y: cell.y + ROW - 3.0,
                                height: 2.0,
                                ..cell
                            },
                            p.danger,
                        );
                    }
                }
            }

            // The cursor: a box in the pane keys go to, a shade in the other.
            if this_row == cursor_row {
                let i = cursor_col;
                for pane in [Pane::Hex, Pane::Text] {
                    let mut cell = g.cell(pane, n, i);
                    if pane == self.pane {
                        if pane == Pane::Hex && self.half {
                            cell.x += g.cw;
                            cell.width -= g.cw;
                        }
                        outline(renderer, cell, p.accent);
                    } else {
                        fill(renderer, cell, tint(p.accent, 0.15));
                    }
                }
            }

            // The bytes, in runs of one colour.
            let mut hex_run = String::new();
            let mut text_run = String::new();
            let mut run_start = 0usize;
            let mut run_color: Option<Color> = None;
            let flush = |renderer: &mut Renderer,
                         hex: &mut String,
                         text: &mut String,
                         start: usize,
                         color: Color| {
                let hex_x = g.x(g.hex_col() + Geometry::hex_of(start));
                write(
                    renderer,
                    std::mem::take(hex),
                    Point::new(hex_x, y),
                    color,
                    body,
                );
                let text_x = g.x(g.text_col() + start);
                write(
                    renderer,
                    std::mem::take(text),
                    Point::new(text_x, y),
                    color,
                    body,
                );
            };
            for (i, &b) in row.bytes.iter().enumerate() {
                let color = class_color(&p, Class::of(b));
                if run_color != Some(color) {
                    if let Some(previous) = run_color {
                        flush(renderer, &mut hex_run, &mut text_run, run_start, previous);
                    }
                    run_start = i;
                    run_color = Some(color);
                } else {
                    // The space between, and the gap after a group of eight.
                    hex_run.push(' ');
                    if i % 8 == 0 {
                        hex_run.push(' ');
                    }
                }
                hex_run.push_str(&format!("{b:02x}"));
                text_run.push(dump::glyph(b));
            }
            if let Some(color) = run_color {
                flush(renderer, &mut hex_run, &mut text_run, run_start, color);
            }
        }

        // The divider between hex and text.
        let divider_x = g.x(g.text_col()) - g.cw * GAP as f32 / 2.0;
        fill(
            renderer,
            Rectangle {
                x: divider_x,
                width: 1.0,
                ..body
            },
            p.hairline,
        );

        if let Some(thumb) = self.thumb(&g) {
            fill(renderer, g.bar(), tint(p.ink, 0.04));
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x: thumb.x + 2.0,
                        width: thumb.width - 4.0,
                        ..thumb
                    },
                    border: Border {
                        radius: 3.0.into(),
                        ..Border::default()
                    },
                    shadow: Shadow::default(),
                    snap: true,
                },
                Background::Color(tint(p.ink, 0.3)),
            );
        }
    }
}

impl<'a, M: 'a> From<Grid<'a, M>> for Element<'a, M> {
    fn from(grid: Grid<'a, M>) -> Self {
        Element::new(grid)
    }
}

/// How wide the grid needs to be to show `width` bytes a row with
/// `digits`-digit offsets, at a character width of `cw`.
pub fn natural_width(width: usize, digits: usize, cw: f32) -> f32 {
    let g = Geometry {
        bounds: Rectangle::default(),
        cw,
        width,
        digits,
    };
    PAD * 2.0 + (g.text_col() + width) as f32 * cw + BAR
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry(width: usize) -> Geometry {
        Geometry {
            bounds: Rectangle::new(Point::ORIGIN, Size::new(900.0, 400.0)),
            cw: 10.0,
            width,
            digits: 8,
        }
    }

    #[test]
    fn columns_hit_the_byte_they_show() {
        let g = geometry(16);
        // Hex starts at column 10: byte 0 is columns 10-12, byte 8 starts
        // at 10 + 24 + 1 = 35.
        let at = |col: f32| g.column_at(PAD + col * 10.0 + 1.0);
        assert_eq!(at(10.0), (Pane::Hex, 0));
        assert_eq!(at(12.0), (Pane::Hex, 0));
        assert_eq!(at(13.0), (Pane::Hex, 1));
        assert_eq!(at(34.0), (Pane::Hex, 7));
        assert_eq!(at(35.0), (Pane::Hex, 8));
        assert_eq!(at(0.0), (Pane::Hex, 0));
        // Text starts after 16 * 3 + 1 - 1 + 2 = 49 hex columns and a gap.
        let text = g.text_col() as f32;
        assert_eq!(at(text), (Pane::Text, 0));
        assert_eq!(at(text + 15.0), (Pane::Text, 15));
        assert_eq!(at(text + 40.0), (Pane::Text, 15));
    }
}
