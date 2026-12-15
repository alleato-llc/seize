//! iced's key presses as the app's [`Press`]es: the one piece of input
//! translation, kept here rather than in `main.rs` so it is tested.

use iced::keyboard::{self, key::Named};

use crate::app::{Key, Press};

/// A key press as the app reads it.
pub fn press(key: &keyboard::Key, modifiers: keyboard::Modifiers, text: Option<&str>) -> Press {
    let key = match key.as_ref() {
        keyboard::Key::Character(c) => c
            .chars()
            .next()
            .map(|c| Key::Char(c.to_ascii_lowercase()))
            .unwrap_or(Key::Other),
        keyboard::Key::Named(named) => match named {
            Named::ArrowLeft => Key::Left,
            Named::ArrowRight => Key::Right,
            Named::ArrowUp => Key::Up,
            Named::ArrowDown => Key::Down,
            Named::Home => Key::Home,
            Named::End => Key::End,
            Named::PageUp => Key::PageUp,
            Named::PageDown => Key::PageDown,
            Named::Backspace => Key::Backspace,
            Named::Delete => Key::Delete,
            Named::Tab => Key::Tab,
            Named::Escape => Key::Escape,
            Named::Insert => Key::Insert,
            _ => Key::Other,
        },
        keyboard::Key::Unidentified => Key::Other,
    };
    Press {
        key,
        shift: modifiers.shift(),
        command: modifiers.command(),
        alt: modifiers.alt(),
        text: text.map(str::to_string),
    }
}
