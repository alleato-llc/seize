//! The app's icon: `assets/icon.svg`, embedded, drawn by rime's `app-icon`
//! feature for the window, the Dock and the title bar.

use std::sync::LazyLock;

use iced::widget::image;
use iced::window;

/// The icon's source.
pub const SVG: &[u8] = include_bytes!("../../../assets/icon.svg");

/// The icon as straight RGBA pixels, `size` on a side.
pub fn rgba(size: u32) -> Option<Vec<u8>> {
    rime::app_icon::rgba(SVG, size)
}

/// The window icon, or none if it could not be drawn.
pub fn window_icon() -> Option<window::Icon> {
    rime::app_icon::window_icon(SVG)
}

/// The icon as a PNG, `size` on a side: what AppKit takes for the Dock.
pub fn png(size: u32) -> Option<Vec<u8>> {
    rime::app_icon::png(SVG, size)
}

/// The title bar's icon, drawn once and kept.
pub fn mark() -> Option<image::Handle> {
    static MARK: LazyLock<Option<image::Handle>> =
        LazyLock::new(|| rime::app_icon::handle(SVG, rime::widgets::title_bar::ICON));
    MARK.clone()
}
