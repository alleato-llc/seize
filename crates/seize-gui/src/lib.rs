//! The seize window: a hex grid with a data inspector beside it.
//!
//! Built on iced through rime, the house component kit. [`App::step`] is
//! the whole behaviour as a pure transition that returns the work to do
//! ([`Effect`]) rather than doing it, so tests drive a session with no
//! window; `main.rs` turns effects into iced tasks. Every rule about
//! editing is `seize_core::Editor`'s; the app maps keys and clicks to it.

#![forbid(unsafe_code)]

pub mod app;
pub mod grid;
pub mod icon;
pub mod keys;
pub mod view;

pub use app::{App, Dialogs, Effect, Key, Message, Press, Unsaved, WindowAction};
