//! A simulated X-T200 over Bluetooth LE: a [`BleCentral`] that finds one camera,
//! and the GATT behaviour the official app relies on (spec/ble.md): token
//! registration, model/firmware/SSID reads, the camera asking for the time once
//! its request channel is subscribed, and Wi-Fi function requests answered with
//! "ready". Lets the pairing, sync and Wi-Fi wake flows run, and the apps' UIs be
//! built, without a camera.
//!
//! Like [`crate::sim`], it exercises the code paths; it is not a model of the
//! camera's firmware.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use fx_proto::{
    ble::{fuji_characteristics as ch, sig_characteristics as sig},
    ble_payload::{ADVERT_TYPE_PAIRING, FUNCTION_READY},
};

use crate::ble::{BleCentral, BleError, BleLink, Discovered, Notifications, WriteKind};

/// Value of a request notification (`FujiTimeRequest` / `FujiGeotagRequest`).
const REQUEST: [u8; 2] = [0x01, 0x00];

pub const SIM_ADDRESS: &str = "00:00:5E:00:53:20";
pub const SIM_SSID: &str = "FUJIFILM-X-T200-SIM0";

#[derive(Default)]
struct State {
    /// Showing PAIRING REGISTRATION: advertises the token and accepts it.
    pairing_mode: bool,
    /// The token the camera currently trusts (one pairing destination).
    paired: Option<[u8; 4]>,
    writes: Vec<(u128, Vec<u8>)>,
    wifi_requests: u32,
    /// Connections to refuse before accepting again (a busy camera; tests).
    refuse: u32,
}

/// The camera, shared by the central and every link to it.
#[derive(Clone)]
pub struct SimBle {
    token: [u8; 4],
    state: Arc<Mutex<State>>,
    /// Ask for the location as well as the time when subscribed.
    pub asks_geotag: bool,
    /// Never report Wi-Fi as ready (to test timeouts).
    pub never_ready: bool,
}

impl SimBle {
    /// A camera showing PAIRING REGISTRATION with `token`.
    pub fn in_pairing_mode(token: [u8; 4]) -> Self {
        let sim = Self::new(token);
        sim.state.lock().unwrap().pairing_mode = true;
        sim
    }

    /// A camera already paired with `token` (the saved pairing works).
    pub fn paired_with(token: [u8; 4]) -> Self {
        let sim = Self::new(token);
        sim.state.lock().unwrap().paired = Some(token);
        sim
    }

    fn new(token: [u8; 4]) -> Self {
        Self {
            token,
            state: Arc::default(),
            asks_geotag: false,
            never_ready: false,
        }
    }

    /// Every write the camera received, in order.
    pub fn writes(&self) -> Vec<(u128, Vec<u8>)> {
        self.state.lock().unwrap().writes.clone()
    }

    pub fn writes_to(&self, characteristic: u128) -> Vec<Vec<u8>> {
        self.writes()
            .into_iter()
            .filter(|(c, _)| *c == characteristic)
            .map(|(_, v)| v)
            .collect()
    }

    pub fn wifi_requests(&self) -> u32 {
        self.state.lock().unwrap().wifi_requests
    }

    /// The user opens PAIRING REGISTRATION on the camera (again).
    pub fn enter_pairing_mode(&self) {
        self.state.lock().unwrap().pairing_mode = true;
    }

    /// Refuse the next `n` connections, as a camera still busy after Wi-Fi might.
    pub fn refuse_next_connects(&self, n: u32) {
        self.state.lock().unwrap().refuse = n;
    }

    pub fn pairing_mode(&self) -> bool {
        self.state.lock().unwrap().pairing_mode
    }
}

impl BleCentral for SimBle {
    type Link = SimBleLink;

    async fn scan(&self, duration: Duration) -> Result<Vec<Discovered>, BleError> {
        tokio::time::sleep(duration.min(Duration::from_millis(200))).await;
        let fujifilm = if self.pairing_mode() {
            let mut v = vec![ADVERT_TYPE_PAIRING];
            v.extend_from_slice(&self.token);
            v
        } else {
            vec![0x00]
        };
        Ok(vec![Discovered {
            address: SIM_ADDRESS.into(),
            name: Some("X-T200".into()),
            rssi: Some(-48),
            fujifilm: Some(fujifilm),
        }])
    }

    async fn connect(&self, address: &str) -> Result<SimBleLink, BleError> {
        if !address.eq_ignore_ascii_case(SIM_ADDRESS) {
            return Err(BleError::DeviceNotFound(address.into()));
        }
        {
            let mut st = self.state.lock().unwrap();
            if st.refuse > 0 {
                st.refuse -= 1;
                return Err(BleError::Stack(
                    "simulated: the camera refused the connection".into(),
                ));
            }
        }
        Ok(SimBleLink {
            cam: self.clone(),
            registered: Mutex::new(false),
            subs: Mutex::default(),
        })
    }

    async fn disconnect(&self, _link: SimBleLink) {}
}

/// One GATT connection to a [`SimBle`].
pub struct SimBleLink {
    cam: SimBle,
    registered: Mutex<bool>,
    subs: Mutex<HashMap<u128, tokio::sync::mpsc::Sender<Vec<u8>>>>,
}

impl SimBleLink {
    fn notify(&self, c: u128, v: &[u8]) {
        if let Some(tx) = self.subs.lock().unwrap().get(&c) {
            let _ = tx.try_send(v.to_vec());
        }
    }

    fn registered(&self) -> bool {
        *self.registered.lock().unwrap()
    }
}

fn padded(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.resize(30, 0);
    v
}

impl BleLink for SimBleLink {
    async fn read(&self, c: u128) -> Result<Vec<u8>, BleError> {
        match c {
            sig::DEVICE_NAME => Ok(b"X-T200\0".to_vec()),
            sig::FIRMWARE_REVISION => Ok(padded("1.16")),
            sig::SERIAL_NUMBER => Ok(padded("SIM0")),
            ch::FUJI_WIFI_SSID if self.registered() => Ok(padded(SIM_SSID)),
            ch::FUJI_FUNCTION_STATUS => Ok(vec![0, 0]),
            _ => Err(BleError::Stack("ATT error: 0x0e".into())),
        }
    }

    async fn write(&self, c: u128, data: &[u8], _: WriteKind) -> Result<(), BleError> {
        let mut st = self.cam.state.lock().unwrap();
        st.writes.push((c, data.to_vec()));
        match c {
            ch::FUJI_PAIRING_TOKEN => {
                let token: Option<[u8; 4]> = data.try_into().ok();
                if st.pairing_mode && token == Some(self.cam.token) {
                    st.paired = token;
                } else if token.is_none() || st.paired != token {
                    return Err(BleError::Stack(
                        "ATT error: write not permitted (0x03)".into(),
                    ));
                }
                *self.registered.lock().unwrap() = true;
            }
            // The last registration write: the camera leaves PAIRING REGISTRATION.
            ch::FUJI_PAIRING_EB41 => st.pairing_mode = false,
            ch::FUJI_FUNCTION_REQUEST => {
                st.wifi_requests += 1;
                drop(st);
                if !self.cam.never_ready {
                    self.notify(ch::FUJI_FUNCTION_STATUS, &[0x00, 0x00]);
                    self.notify(ch::FUJI_FUNCTION_STATUS, &FUNCTION_READY);
                }
            }
            _ => {}
        }
        Ok(())
    }

    async fn subscribe(&self, c: u128) -> Result<Notifications, BleError> {
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        self.subs.lock().unwrap().insert(c, tx);
        // Like the camera: once the request channels are enabled it asks.
        if c == ch::FUJI_TIME_REQUEST {
            self.notify(c, &REQUEST);
        }
        if c == ch::FUJI_GEOTAG_REQUEST && self.cam.asks_geotag {
            self.notify(c, &REQUEST);
        }
        Ok(rx)
    }

    fn describe(&self) -> String {
        format!("simulated camera ({SIM_ADDRESS})")
    }
}
