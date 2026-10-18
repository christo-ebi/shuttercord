//! Bluetooth page: pairing status, pair, sync the clock, forget (built on
//! `fx_linux::camera`). Stub until implemented.

use iced::widget::{column, text};
use iced::{Element, Subscription, Task};

#[derive(Default)]
pub struct BluetoothPage {}

#[derive(Debug, Clone)]
pub enum Msg {
    Refresh,
}

impl BluetoothPage {
    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Refresh => Task::none(),
        }
    }

    pub fn view(&self) -> Element<'_, Msg> {
        column![text("Bluetooth: coming soon").size(18)].into()
    }

    pub fn subscription(&self) -> Subscription<Msg> {
        Subscription::none()
    }
}
