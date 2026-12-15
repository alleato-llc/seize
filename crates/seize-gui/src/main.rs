//! `seize-gui [FILE]`: the adapter between [`seize_gui::App`] and iced.
//! Native dialogs, the keyboard, and an executor for [`Effect`]s.

use std::path::PathBuf;

use iced::keyboard;
use iced::{Subscription, Task, Theme};
use seize_gui::app::Unsaved;
use seize_gui::{keys, view, App, Dialogs, Effect, Message, WindowAction};

struct NativeDialogs;

impl Dialogs for NativeDialogs {
    fn open(&self) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title("Open").pick_file()
    }

    fn save(&self, name: &str) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title("Save as")
            .set_file_name(name)
            .save_file()
    }

    fn open_format(&self) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title("Open a Kaitai Struct format")
            .add_filter("Kaitai Struct format", &["ksy"])
            .pick_file()
    }

    fn unsaved(&self, name: &str) -> Unsaved {
        let answer = rfd::MessageDialog::new()
            .set_title("Unsaved changes")
            .set_description(format!("Save the changes to {name}?"))
            .set_buttons(rfd::MessageButtons::YesNoCancelCustom(
                "Save".into(),
                "Don't Save".into(),
                "Cancel".into(),
            ))
            .show();
        match answer {
            rfd::MessageDialogResult::Custom(label) if label == "Save" => Unsaved::Save,
            rfd::MessageDialogResult::Custom(label) if label == "Don't Save" => Unsaved::Discard,
            rfd::MessageDialogResult::Yes => Unsaved::Save,
            rfd::MessageDialogResult::No => Unsaved::Discard,
            _ => Unsaved::Cancel,
        }
    }
}

fn boot() -> (App, Task<Message>) {
    let mut app = App::new(Box::new(NativeDialogs));
    if let Some(path) = std::env::args_os().nth(1) {
        app.open(&PathBuf::from(path));
    }
    (app, iced::system::theme().map(appearance))
}

fn appearance(mode: iced::theme::Mode) -> Message {
    Message::SystemAppearance(mode == iced::theme::Mode::Dark)
}

fn update(app: &mut App, message: Message) -> Task<Message> {
    let effects = app.step(message);
    Task::batch(effects.into_iter().map(|effect| {
        match effect {
            Effect::Copy(text) => iced::clipboard::write(text),
            Effect::ReadClipboard => iced::clipboard::read().map(Message::Pasted),
            Effect::Focus(id) => {
                iced::widget::operation::focus(iced::advanced::widget::Id::new(id))
            }
            Effect::DockIcon(id) => iced::window::run(id, |_window| {
                if let Some(png) = seize_gui::icon::png(512) {
                    rime::native::set_dock_icon(&png);
                }
            })
            .discard(),
            Effect::Window(id, action) => match action {
                WindowAction::Drag => iced::window::drag(id),
                WindowAction::Close => iced::window::close(id),
                WindowAction::Minimize => iced::window::minimize(id, true),
                WindowAction::Zoom => iced::window::toggle_maximize(id),
            },
            Effect::Exit => iced::exit(),
        }
    }))
}

fn subscription(app: &App) -> Subscription<Message> {
    // Only while fields are held back for typing to pause: a frame's tick
    // to read them once it has.
    let ticks = match app.fields_due(std::time::Instant::now()) {
        Some(_) => iced::window::frames().map(Message::Tick),
        None => Subscription::none(),
    };
    Subscription::batch([
        ticks,
        iced::system::theme_changes().map(appearance),
        iced::window::open_events().map(Message::WindowOpened),
        iced::window::close_requests().map(Message::CloseRequested),
        iced::event::listen_with(|event, status, _window| match event {
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                text,
                ..
            }) if status == iced::event::Status::Ignored => {
                Some(Message::Key(keys::press(&key, modifiers, text.as_deref())))
            }
            iced::Event::Window(iced::window::Event::FileHovered(_)) => Some(Message::FileHovered),
            iced::Event::Window(iced::window::Event::FilesHoveredLeft) => {
                Some(Message::FileHoverEnded)
            }
            iced::Event::Window(iced::window::Event::FileDropped(path)) => {
                Some(Message::FileDropped(path))
            }
            _ => None,
        }),
    ])
}

fn theme(app: &App) -> Theme {
    app.palette().surface_theme("seize")
}

fn style(app: &App, _theme: &Theme) -> iced::theme::Style {
    let palette = app.palette();
    iced::theme::Style {
        background_color: palette.bg,
        text_color: palette.ink,
    }
}

fn main() -> iced::Result {
    let mut window = rime::native::window_settings(
        iced::Size::new(1240.0, 780.0),
        seize_gui::icon::window_icon(),
        true,
    );
    // Closing asks about unsaved changes first.
    window.exit_on_close_request = false;
    window.min_size = Some(iced::Size::new(900.0, 420.0));
    iced::application(boot, update, view::view)
        .title(|app: &App| app.title())
        .theme(theme)
        .style(style)
        .subscription(subscription)
        .font(rime::icons::FONT_BYTES)
        .window(window)
        .run()
}
