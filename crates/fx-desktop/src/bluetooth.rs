//! Bluetooth page: pairing status, pair, sync the clock, forget (built on
//! `fx_linux::camera`, the same flows as `fxctl ble`).

use std::time::Duration;

use fx_ble_bluez::Bluez;
use fx_linux::camera::{self, Paired};
use fx_session::Served;
use fx_store::{Pairing, Store};
use iced::futures::{SinkExt, channel::mpsc::Sender};
use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Element, Length::Fill, Subscription, Task};

const PAIR_SCAN: Duration = Duration::from_secs(15);
const LOG_LINES: usize = 50;

#[derive(Default)]
pub struct BluetoothPage {
    pairings: Vec<Pairing>,
    /// The instruction step before pairing starts.
    pair_prompt: bool,
    confirm_forget: Option<String>,
    /// What is running, e.g. "Pairing…".
    busy: Option<&'static str>,
    lat: String,
    lon: String,
    log: Vec<String>,
    status: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Refresh,
    PairPrompt,
    PairCancel,
    Pair,
    Paired(Result<Box<Paired>, String>),
    LatChanged(String),
    LonChanged(String),
    Sync(String),
    Synced(Result<Served, String>, bool),
    Forget(String),
    ForgetCancel,
    ForgetConfirm,
    Log(String),
}

impl BluetoothPage {
    fn reload(&mut self) {
        match Store::load() {
            Ok(store) => self.pairings = store.pairings,
            Err(e) => {
                self.pairings.clear();
                self.status = Some(sentence(&format!("could not read the saved pairings: {e}")));
            }
        }
    }

    fn log(&mut self, line: impl Into<String>) {
        self.log.push(line.into());
        if self.log.len() > LOG_LINES {
            self.log.remove(0);
        }
    }

    fn fail(&mut self, e: String) {
        self.log(format!("Error: {e}"));
        self.status = Some(e);
    }

    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Refresh => {
                self.reload();
                Task::none()
            }
            Msg::PairPrompt => {
                self.pair_prompt = true;
                self.confirm_forget = None;
                Task::none()
            }
            Msg::PairCancel => {
                self.pair_prompt = false;
                Task::none()
            }
            Msg::Pair => {
                self.pair_prompt = false;
                self.busy = Some("Pairing…");
                self.status = None;
                self.log.clear();
                Task::stream(iced::stream::channel(32, async move |mut tx| {
                    let mut log_tx = tx.clone();
                    let mut say = move |line: &str| {
                        let _ = log_tx.try_send(Msg::Log(line.to_string()));
                    };
                    let result = async {
                        let bluez = Bluez::new(None).await?;
                        let name = camera::default_client_name("xt200");
                        camera::pair(&bluez, &name, PAIR_SCAN, &mut say).await
                    }
                    .await;
                    let result = result.map(Box::new).map_err(|e| error_text(e, &mut tx));
                    let _ = tx.send(Msg::Paired(result)).await;
                }))
            }
            Msg::Paired(result) => {
                self.busy = None;
                match result {
                    Ok(p) => {
                        self.log(format!(
                            "Paired with {} (firmware {}) at {}.",
                            p.model, p.firmware, p.address
                        ));
                        self.status = Some(format!(
                            "Paired with {} (firmware {}). The camera asks to set its date/time \
                             from this computer: press OK on the camera.",
                            p.model, p.firmware
                        ));
                    }
                    Err(e) => self.fail(e),
                }
                self.reload();
                Task::none()
            }
            Msg::LatChanged(s) => {
                self.lat = s;
                Task::none()
            }
            Msg::LonChanged(s) => {
                self.lon = s;
                Task::none()
            }
            Msg::Sync(address) => {
                let location = match parse_location(&self.lat, &self.lon) {
                    Ok(l) => l,
                    Err(e) => {
                        self.status = Some(e.into());
                        return Task::none();
                    }
                };
                self.busy = Some("Syncing the clock…");
                self.status = None;
                self.log.clear();
                Task::stream(iced::stream::channel(32, async move |mut tx| {
                    let mut log_tx = tx.clone();
                    let mut say = move |line: &str| {
                        let _ = log_tx.try_send(Msg::Log(line.to_string()));
                    };
                    let result = async {
                        let bluez = Bluez::new(None).await?;
                        camera::sync(&bluez, Some(&address), location, &mut say).await
                    }
                    .await;
                    let result = result.map_err(|e| error_text(e, &mut tx));
                    let _ = tx.send(Msg::Synced(result, location.is_some())).await;
                }))
            }
            Msg::Synced(result, have_location) => {
                self.busy = None;
                match result {
                    Ok(served) => {
                        let s = served_text(&served, have_location);
                        self.log(s.clone());
                        self.status = Some(s);
                    }
                    Err(e) => self.fail(e),
                }
                Task::none()
            }
            Msg::Forget(address) => {
                self.confirm_forget = Some(address);
                self.pair_prompt = false;
                Task::none()
            }
            Msg::ForgetCancel => {
                self.confirm_forget = None;
                Task::none()
            }
            Msg::ForgetConfirm => {
                let Some(address) = self.confirm_forget.take() else {
                    return Task::none();
                };
                let result = Store::load().and_then(|mut store| {
                    store.remove(&address);
                    store.save()
                });
                self.status = Some(match result {
                    Ok(()) => format!(
                        "Forgot {address}. The camera keeps its own registration until it is \
                         paired with another device."
                    ),
                    Err(e) => sentence(&format!("could not save the pairings: {e}")),
                });
                self.reload();
                Task::none()
            }
            Msg::Log(line) => {
                self.log(line);
                Task::none()
            }
        }
    }

    pub fn view(&self) -> Element<'_, Msg> {
        let idle = self.busy.is_none();
        let mut page = column![].spacing(12);

        if self.pairings.is_empty() {
            page = page.push(card(
                row![
                    column![
                        text("No camera paired").size(18),
                        text(
                            "Pair this computer with the X-T200 to set the camera's clock and \
                             start its Wi-Fi from here. Press Pair and follow the steps."
                        )
                        .size(13),
                    ]
                    .spacing(4)
                    .width(Fill),
                    button("Pair").on_press_maybe(idle.then_some(Msg::PairPrompt)),
                ]
                .spacing(8)
                .align_y(iced::Center),
            ));
        }
        for p in &self.pairings {
            page = page.push(card(
                row![
                    column![
                        text(format!("{}  ·  firmware {}", p.model, p.firmware)).size(18),
                        text(format!(
                            "Bluetooth {}  ·  Wi-Fi {}  ·  registered as {}",
                            p.address, p.wifi_ssid, p.client_name
                        ))
                        .size(13),
                    ]
                    .spacing(4)
                    .width(Fill),
                    button("Sync clock")
                        .style(button::success)
                        .on_press_maybe(idle.then(|| Msg::Sync(p.address.clone()))),
                    button("Forget")
                        .style(button::secondary)
                        .on_press_maybe(idle.then(|| Msg::Forget(p.address.clone()))),
                ]
                .spacing(8)
                .align_y(iced::Center),
            ));
        }

        if let Some(address) = &self.confirm_forget {
            page = page.push(card(
                row![
                    text(format!(
                        "Forget {address}? This computer will need to pair again before it can \
                         sync the clock or start the camera's Wi-Fi."
                    ))
                    .size(13)
                    .width(Fill),
                    button("Forget")
                        .style(button::danger)
                        .on_press_maybe(idle.then_some(Msg::ForgetConfirm)),
                    button("Cancel")
                        .style(button::secondary)
                        .on_press(Msg::ForgetCancel),
                ]
                .spacing(8)
                .align_y(iced::Center),
            ));
        }

        if self.pair_prompt {
            page = page.push(card(
                row![
                    column![
                        text("On the camera: MENU → SET UP → Bluetooth SETTINGS → PAIRING REGISTRATION, then press Pair.")
                            .size(14),
                        text(
                            "The camera keeps one pairing destination, so this may replace your \
                             phone; the phone app would then need to pair again."
                        )
                        .size(12),
                    ]
                    .spacing(4)
                    .width(Fill),
                    button("Pair").on_press_maybe(idle.then_some(Msg::Pair)),
                    button("Cancel")
                        .style(button::secondary)
                        .on_press(Msg::PairCancel),
                ]
                .spacing(8)
                .align_y(iced::Center),
            ));
        }

        if !self.pairings.is_empty() {
            let mut lat = text_input("latitude, e.g. 51.5074", &self.lat).width(190);
            let mut lon = text_input("longitude, e.g. -0.1278", &self.lon).width(190);
            if idle {
                lat = lat.on_input(Msg::LatChanged);
                lon = lon.on_input(Msg::LonChanged);
            }
            page = page.push(
                row![
                    button("Pair again")
                        .style(button::secondary)
                        .on_press_maybe((idle && !self.pair_prompt).then_some(Msg::PairPrompt)),
                    space().width(Fill),
                    text("Location for clock sync (optional)"),
                    lat,
                    lon,
                ]
                .spacing(8)
                .align_y(iced::Center),
            );
        }

        if let Some(what) = self.busy {
            page = page.push(text(what).size(13));
        } else if let Some(msg) = &self.status {
            page = page.push(text(msg).size(13));
        }

        if !self.log.is_empty() {
            let lines = column(self.log.iter().map(|l| text(l).size(12).into())).spacing(2);
            page = page.push(
                container(scrollable(container(lines).width(Fill)).anchor_bottom())
                    .padding(10)
                    .width(Fill)
                    .max_height(180)
                    .style(container::dark),
            );
        }
        page.into()
    }

    pub fn subscription(&self) -> Subscription<Msg> {
        Subscription::none()
    }
}

fn card<'a>(content: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    container(content)
        .padding(12)
        .width(Fill)
        .style(container::rounded_box)
        .into()
}

/// Empty fields mean no location; altitude is not asked for.
fn parse_location(lat: &str, lon: &str) -> Result<Option<(f64, f64, i32)>, &'static str> {
    let (lat, lon) = (lat.trim(), lon.trim());
    match (lat.is_empty(), lon.is_empty()) {
        (true, true) => return Ok(None),
        (false, false) => {}
        _ => return Err("Enter both latitude and longitude, or leave both empty."),
    }
    let lat: f64 = lat
        .parse()
        .map_err(|_| "Latitude must be a number in degrees, like 51.5074.")?;
    let lon: f64 = lon
        .parse()
        .map_err(|_| "Longitude must be a number in degrees, like -0.1278.")?;
    if !(-90.0..=90.0).contains(&lat) {
        return Err("Latitude must be between -90 and 90.");
    }
    if !(-180.0..=180.0).contains(&lon) {
        return Err("Longitude must be between -180 and 180.");
    }
    Ok(Some((lat, lon, 0)))
}

fn served_text(served: &Served, have_location: bool) -> String {
    let mut s = match served.time_requests {
        0 => "Clock set (the camera did not ask for the time).".to_string(),
        1 => "Clock synced: the camera asked for the time once.".to_string(),
        n => format!("Clock synced: the camera asked for the time {n} times."),
    };
    match (served.geotag_requests, served.geotags_sent) {
        (0, _) if have_location => s.push_str(" It did not ask for a location, so none was sent."),
        (0, _) => {}
        (_, 0) => s.push_str(" It asked for a location; enter latitude and longitude to send one."),
        (_, _) => s.push_str(" Location sent."),
    }
    s
}

/// The outermost message for the status line; the full cause chain goes to the log.
fn error_text(e: anyhow::Error, tx: &mut Sender<Msg>) -> String {
    if e.chain().count() > 1 {
        let _ = tx.try_send(Msg::Log(format!("Details: {e:#}")));
    }
    sentence(&e.to_string())
}

/// Capitalised, ending in a full stop.
fn sentence(s: &str) -> String {
    let s = s.trim();
    let mut out: String = s.chars().take(1).flat_map(char::to_uppercase).collect();
    out.push_str(&s[s.chars().next().map_or(0, char::len_utf8)..]);
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_fields() {
        assert_eq!(parse_location("", " "), Ok(None));
        assert_eq!(parse_location("51.5", "-0.12"), Ok(Some((51.5, -0.12, 0))));
        assert!(parse_location("51.5", "").is_err());
        assert!(parse_location("north", "0").is_err());
        assert!(parse_location("91", "0").is_err());
        assert!(parse_location("0", "-181").is_err());
    }

    #[test]
    fn errors_read_as_sentences() {
        assert_eq!(sentence("no saved pairing"), "No saved pairing.");
        assert_eq!(sentence("Bluetooth is off."), "Bluetooth is off.");
    }
}
