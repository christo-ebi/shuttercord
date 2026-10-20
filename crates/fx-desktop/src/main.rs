//! X-T200 Companion for Linux (plan phase 4a).
//!
//! Tabs: card import (USB or Wi-Fi), Bluetooth (pairing, clock sync) and live view
//! (USB webcam or Wi-Fi). Camera flows come from `fx-session` and `fx-linux`, the
//! same code `fxctl` uses.

mod bluetooth;
mod card;
mod listing_cache;
mod remote;
mod viewer;
mod webcam;

use iced::widget::{button, column, container, row, space, text, toggler};
use iced::{Element, Length::Fill, Subscription, Task, Theme};

fn main() -> iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();
    iced::application(App::boot, App::update, App::view)
        .title(|_: &App| "X-T200 Companion".to_string())
        .theme(|_: &App| Theme::Dark)
        .subscription(App::subscription)
        .window_size((1180.0, 780.0))
        .run()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Card,
    Bluetooth,
    /// Live view: USB webcam or Wi-Fi.
    Webcam,
}

struct App {
    tab: Tab,
    card: card::CardPage,
    bluetooth: bluetooth::BluetoothPage,
    webcam: webcam::WebcamPage,
}

#[derive(Debug, Clone)]
enum Message {
    SelectTab(Tab),
    ToggleSim(bool),
    Card(card::Msg),
    Bluetooth(bluetooth::Msg),
    Webcam(webcam::Msg),
}

impl App {
    fn boot() -> (Self, Task<Message>) {
        let args: Vec<String> = std::env::args().collect();
        let sim = args.iter().any(|a| a == "--sim");
        let remote_demo = std::env::var_os("XT200_REMOTE_DEMO").is_some();
        let tab = if remote_demo || args.iter().any(|a| a == "--webcam" || a == "--live") {
            Tab::Webcam
        } else if args.iter().any(|a| a == "--bluetooth") {
            Tab::Bluetooth
        } else {
            Tab::Card
        };
        let mut app = Self {
            tab,
            card: card::CardPage::new(sim),
            bluetooth: bluetooth::BluetoothPage::default(),
            webcam: webcam::WebcamPage::default(),
        };
        if remote_demo {
            app.webcam.remote_demo();
        }
        let mut tasks = vec![
            Task::done(Message::Card(if sim {
                card::Msg::Connect
            } else {
                card::Msg::Refresh
            })),
            Task::done(Message::Webcam(webcam::Msg::Refresh)),
            Task::done(Message::Bluetooth(bluetooth::Msg::Refresh)),
        ];
        if tab == Tab::Webcam && args.iter().any(|a| a == "--start") {
            tasks.push(
                Task::perform(
                    tokio::time::sleep(std::time::Duration::from_millis(500)),
                    |_| (),
                )
                .then(|_| Task::done(Message::Webcam(webcam::Msg::Start))),
            );
        }
        if let Ok(out) = std::env::var("XT200_SCREENSHOT") {
            tasks.push(screenshot_and_exit(out));
        }
        (app, Task::batch(tasks))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SelectTab(tab) => {
                self.tab = tab;
                match tab {
                    Tab::Webcam => self
                        .webcam
                        .update(webcam::Msg::Refresh)
                        .map(Message::Webcam),
                    Tab::Bluetooth => self
                        .bluetooth
                        .update(bluetooth::Msg::Refresh)
                        .map(Message::Bluetooth),
                    Tab::Card => Task::none(),
                }
            }
            Message::ToggleSim(on) => self.card.update(card::Msg::SetSim(on)).map(Message::Card),
            Message::Card(m) => self.card.update(m).map(Message::Card),
            Message::Bluetooth(m) => self.bluetooth.update(m).map(Message::Bluetooth),
            Message::Webcam(m) => self.webcam.update(m).map(Message::Webcam),
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let tab_button = |label, tab| {
            button(text(label))
                .padding([6, 14])
                .style(if self.tab == tab {
                    button::primary
                } else {
                    button::secondary
                })
                .on_press(Message::SelectTab(tab))
        };
        let header = row![
            text("X-T200 Companion").size(22),
            space().width(24),
            tab_button("Card import", Tab::Card),
            tab_button("Bluetooth", Tab::Bluetooth),
            tab_button("Live view", Tab::Webcam),
            space().width(Fill),
            toggler(self.card.sim)
                .label("Simulated camera")
                .on_toggle(Message::ToggleSim),
        ]
        .spacing(8)
        .align_y(iced::Center);

        let body = match self.tab {
            Tab::Card => self.card.view().map(Message::Card),
            Tab::Bluetooth => self.bluetooth.view().map(Message::Bluetooth),
            Tab::Webcam => self.webcam.view().map(Message::Webcam),
        };
        container(column![header, body].spacing(14))
            .padding(16)
            .width(Fill)
            .height(Fill)
            .into()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            self.card.subscription().map(Message::Card),
            self.bluetooth.subscription().map(Message::Bluetooth),
            self.webcam
                .subscription(self.tab == Tab::Webcam)
                .map(Message::Webcam),
        ])
    }
}

/// Dev aid for verifying the UI headlessly: `XT200_SCREENSHOT=out.png` captures the
/// window after `XT200_SCREENSHOT_DELAY` seconds (default 4) and exits.
fn screenshot_and_exit(out: String) -> Task<Message> {
    let delay = std::env::var("XT200_SCREENSHOT_DELAY")
        .ok()
        .and_then(|d| d.parse().ok())
        .unwrap_or(4.0);
    Task::perform(
        tokio::time::sleep(std::time::Duration::from_secs_f64(delay)),
        |_| (),
    )
    .then(|_| iced::window::latest())
    .then(|id| match id {
        Some(id) => iced::window::screenshot(id).map(Some),
        None => Task::done(None),
    })
    .then(move |shot| {
        if let Some(shot) = shot {
            let saved =
                image::RgbaImage::from_raw(shot.size.width, shot.size.height, shot.rgba.to_vec())
                    .map(|img| img.save(&out));
            eprintln!("screenshot {out}: {saved:?}");
        }
        iced::exit()
    })
}
