//! [`BleLink`] for Linux, over BlueZ's D-Bus API (plan §8).
//!
//! The plan names `bluer`, but `bluer` links libdbus and needs its headers at build
//! time. This crate speaks the same BlueZ objects (`org.bluez.Adapter1`, `Device1`,
//! `GattService1`, `GattCharacteristic1`, `GattDescriptor1`) through pure-Rust
//! `zbus`, so the build needs no system packages.
//!
//! Everything here is read-only except [`BleLink::write`], which session code must
//! gate on a confirmed capture (plan §10.1).

mod values;

use std::{collections::HashMap, time::Duration};

use futures_lite::StreamExt;
use fx_proto::ble::{self, company_ids};
use fx_transport::ble::{BleCentral, BleError, BleLink, Discovered, Notifications, WriteKind};
use serde::Serialize;
use zbus::{
    Connection, OwnedObjectPath, OwnedVariant as OwnedValue, Proxy, Variant as Value,
    proxy::{Builder, CacheProperties},
};

use values::{as_bool, as_bytes, as_i16, as_path, as_str, as_strings, as_u16_bytes_map};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const SERVICE: &str = "org.bluez.GattService1";
const CHARACTERISTIC: &str = "org.bluez.GattCharacteristic1";
const DESCRIPTOR: &str = "org.bluez.GattDescriptor1";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const SERVICES_TIMEOUT: Duration = Duration::from_secs(20);
/// How long to listen for a device BlueZ doesn't know yet.
const DEVICE_WAIT: Duration = Duration::from_secs(20);

type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

/// One device as BlueZ currently sees it.
#[derive(Debug, Clone, Serialize)]
pub struct Advert {
    pub address: String,
    pub address_type: Option<String>,
    pub name: Option<String>,
    /// Present only if the device was heard during the current discovery.
    pub rssi: Option<i16>,
    /// Company ID → manufacturer-specific payload.
    pub manufacturer_data: Vec<(u16, Vec<u8>)>,
    pub service_uuids: Vec<String>,
    pub paired: bool,
    pub connected: bool,
}

impl Advert {
    /// FUJIFILM's manufacturer-specific payload, if the device sends one.
    pub fn fujifilm_payload(&self) -> Option<&[u8]> {
        self.manufacturer_data
            .iter()
            .find(|(id, _)| *id == company_ids::FUJIFILM)
            .map(|(_, d)| d.as_slice())
    }
}

impl From<&Advert> for Discovered {
    fn from(a: &Advert) -> Self {
        Self {
            address: a.address.clone(),
            name: a.name.clone(),
            rssi: a.rssi,
            fujifilm: a.fujifilm_payload().map(<[u8]>::to_vec),
        }
    }
}

impl BleCentral for Bluez {
    type Link = BluezLink;

    async fn scan(&self, duration: Duration) -> Result<Vec<Discovered>, BleError> {
        Ok(Bluez::scan(self, duration)
            .await?
            .iter()
            .map(Into::into)
            .collect())
    }

    async fn connect(&self, address: &str) -> Result<BluezLink, BleError> {
        Bluez::connect(self, address).await
    }

    async fn disconnect(&self, link: BluezLink) {
        if let Err(e) = link.disconnect().await {
            tracing::debug!("disconnect: {e}");
        }
    }
}

/// Build an [`Advert`] from a `Device1` property map.
pub fn parse_device(props: &Props) -> Option<Advert> {
    let mut manufacturer_data: Vec<(u16, Vec<u8>)> = props
        .get("ManufacturerData")
        .map(|v| as_u16_bytes_map(v))
        .unwrap_or_default();
    manufacturer_data.sort();
    Some(Advert {
        address: as_str(props.get("Address")?)?.to_string(),
        address_type: props
            .get("AddressType")
            .and_then(|v| as_str(v))
            .map(str::to_owned),
        name: props
            .get("Name")
            .or(props.get("Alias"))
            .and_then(|v| as_str(v))
            .map(str::to_owned),
        rssi: props.get("RSSI").and_then(|v| as_i16(v)),
        manufacturer_data,
        service_uuids: props
            .get("UUIDs")
            .map(|v| as_strings(v))
            .unwrap_or_default(),
        paired: props
            .get("Paired")
            .and_then(|v| as_bool(v))
            .unwrap_or(false),
        connected: props
            .get("Connected")
            .and_then(|v| as_bool(v))
            .unwrap_or(false),
    })
}

/// A handle on one BlueZ adapter.
pub struct Bluez {
    conn: Connection,
    adapter: OwnedObjectPath,
}

impl Bluez {
    /// Use `name` (e.g. `hci0`) or the first adapter BlueZ reports.
    pub async fn new(name: Option<&str>) -> Result<Self, BleError> {
        let conn = Connection::system().await.map_err(stack)?;
        let objects = managed_objects(&conn).await?;
        let mut adapters: Vec<(&OwnedObjectPath, &Props)> = objects
            .iter()
            .filter_map(|(p, ifs)| ifs.get(ADAPTER).map(|a| (p, a)))
            .collect();
        adapters.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        let (path, props) = adapters
            .into_iter()
            .find(|(p, _)| name.is_none_or(|n| p.as_str().ends_with(&format!("/{n}"))))
            .ok_or(BleError::NoAdapter)?;
        if !props
            .get("Powered")
            .and_then(|v| as_bool(v))
            .unwrap_or(false)
        {
            return Err(BleError::AdapterOff(
                path.as_str().rsplit('/').next().unwrap_or("").to_string(),
            ));
        }
        Ok(Self {
            conn,
            adapter: path.clone(),
        })
    }

    pub fn adapter_name(&self) -> &str {
        self.adapter.as_str().rsplit('/').next().unwrap_or("")
    }

    /// Run LE discovery for `duration` and return devices heard in that time.
    ///
    /// BlueZ merges discovery filters from every D-Bus client, so results are not
    /// pre-filtered; use [`Advert::fujifilm_payload`] to pick out cameras.
    pub async fn scan(&self, duration: Duration) -> Result<Vec<Advert>, BleError> {
        let adapter = self.start_discovery().await?;
        tokio::time::sleep(duration).await;
        // Snapshot before stopping: BlueZ drops RSSI once discovery ends.
        let devices = self.devices().await;
        stop_discovery(&adapter).await;
        let mut heard: Vec<Advert> = devices?.into_iter().filter(|d| d.rssi.is_some()).collect();
        heard.sort_by_key(|d| std::cmp::Reverse(d.rssi));
        Ok(heard)
    }

    async fn start_discovery(&self) -> Result<Proxy<'static>, BleError> {
        let adapter = self.proxy(self.adapter.as_str(), ADAPTER).await?;
        let filter: HashMap<&str, Value> = HashMap::from([("Transport", Value::from("le"))]);
        adapter
            .call::<_, _, ()>("SetDiscoveryFilter", &(filter,))
            .await
            .map_err(stack)?;
        adapter
            .call::<_, _, ()>("StartDiscovery", &())
            .await
            .map_err(stack)?;
        Ok(adapter)
    }

    /// Every device BlueZ knows on this adapter (heard now, cached or paired).
    pub async fn devices(&self) -> Result<Vec<Advert>, BleError> {
        let prefix = format!("{}/", self.adapter.as_str());
        Ok(managed_objects(&self.conn)
            .await?
            .iter()
            .filter(|(p, _)| p.as_str().starts_with(&prefix))
            .filter_map(|(_, ifs)| ifs.get(DEVICE).and_then(parse_device))
            .collect())
    }

    /// Connect to `address` (`AA:BB:CC:DD:EE:FF`) without pairing and wait for GATT discovery.
    pub async fn connect(&self, address: &str) -> Result<BluezLink, BleError> {
        let mut path = self.device_path(address).await?;
        if path.is_none() {
            // Not cached: listen until BlueZ creates the device object. After a Wi-Fi
            // session the camera stays silent on Bluetooth for a while.
            path = self.wait_for_device(address).await?;
        }
        let path = path.ok_or_else(|| BleError::DeviceNotFound(address.to_string()))?;
        let device = self.proxy(path.as_str(), DEVICE).await?;
        let was_connected = device
            .get_property::<bool>("Connected")
            .await
            .unwrap_or(false);
        if !was_connected {
            let started = tokio::time::Instant::now();
            if let Err(e) = connect_link(&device).await {
                cancel(&device).await;
                return Err(e);
            }
            tracing::info!(secs = started.elapsed().as_secs_f32(), "link up");
        }
        if let Err(e) = wait_services(&device, was_connected).await {
            if !was_connected {
                cancel(&device).await;
            }
            return Err(e);
        }
        let mut link = BluezLink {
            conn: self.conn.clone(),
            device: path,
            address: address.to_uppercase(),
            was_connected,
            characteristics: HashMap::new(),
        };
        link.refresh().await?;
        tracing::trace!(characteristics = link.characteristics.len(), "connected");
        Ok(link)
    }

    async fn wait_for_device(&self, address: &str) -> Result<Option<OwnedObjectPath>, BleError> {
        tracing::info!("waiting for the camera's Bluetooth");
        let started = tokio::time::Instant::now();
        let adapter = self.start_discovery().await?;
        let found = loop {
            match self.device_path(address).await {
                Ok(None) if started.elapsed() < DEVICE_WAIT => {
                    tokio::time::sleep(Duration::from_millis(500)).await
                }
                r => break r,
            }
        };
        stop_discovery(&adapter).await;
        if let Ok(Some(_)) = found {
            tracing::info!(secs = started.elapsed().as_secs_f32(), "camera heard");
        }
        found
    }

    async fn device_path(&self, address: &str) -> Result<Option<OwnedObjectPath>, BleError> {
        let prefix = format!("{}/", self.adapter.as_str());
        Ok(managed_objects(&self.conn)
            .await?
            .into_iter()
            .find_map(|(p, ifs)| {
                let dev = ifs.get(DEVICE)?;
                let matches = p.as_str().starts_with(&prefix)
                    && as_str(dev.get("Address")?).is_some_and(|a| a.eq_ignore_ascii_case(address));
                matches.then_some(p)
            }))
    }

    async fn proxy(&self, path: &str, interface: &'static str) -> Result<Proxy<'static>, BleError> {
        proxy(&self.conn, path.to_string(), interface).await
    }
}

/// One characteristic as found during GATT discovery.
#[derive(Debug, Clone, Serialize)]
pub struct GattCharacteristic {
    pub uuid: String,
    pub name: Option<&'static str>,
    pub flags: Vec<String>,
    pub descriptors: Vec<String>,
    /// Hex bytes; filled by [`BluezLink::gatt_map`] when `read_values` is set.
    pub value: Option<String>,
    /// The value as text, when it is printable ASCII (NUL padding removed).
    pub text: Option<String>,
    pub read_error: Option<String>,
    #[serde(skip)]
    path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GattService {
    pub uuid: String,
    pub name: Option<&'static str>,
    pub primary: bool,
    pub characteristics: Vec<GattCharacteristic>,
}

/// A connected camera (or any LE device).
pub struct BluezLink {
    conn: Connection,
    device: OwnedObjectPath,
    address: String,
    was_connected: bool,
    /// UUID → object path; first one wins when a UUID repeats.
    characteristics: HashMap<u128, String>,
}

impl BluezLink {
    async fn refresh(&mut self) -> Result<(), BleError> {
        self.characteristics.clear();
        let prefix = format!("{}/", self.device.as_str());
        let mut chars: Vec<(String, u128)> = managed_objects(&self.conn)
            .await?
            .into_iter()
            .filter(|(p, _)| p.as_str().starts_with(&prefix))
            .filter_map(|(p, ifs)| {
                let uuid = ble::parse_uuid(as_str(ifs.get(CHARACTERISTIC)?.get("UUID")?)?)?;
                Some((p.as_str().to_string(), uuid))
            })
            .collect();
        chars.sort();
        for (path, uuid) in chars {
            self.characteristics.entry(uuid).or_insert(path);
        }
        Ok(())
    }

    /// The device's full GATT layout, sorted by attribute path (≈ handle order).
    /// With `read_values`, every readable characteristic is read once.
    ///
    /// Reading can make BlueZ start pairing if the camera demands encryption;
    /// the camera then shows a prompt that can be declined.
    pub async fn gatt_map(&self, read_values: bool) -> Result<Vec<GattService>, BleError> {
        let prefix = format!("{}/", self.device.as_str());
        let objects = managed_objects(&self.conn).await?;
        let mut paths: Vec<&OwnedObjectPath> = objects
            .keys()
            .filter(|p| p.as_str().starts_with(&prefix))
            .collect();
        paths.sort_by(|a, b| a.as_str().cmp(b.as_str()));

        let label = |s: &str| ble::parse_uuid(s).and_then(ble::uuid_name);
        let mut services: Vec<(String, GattService)> = Vec::new();
        let mut chars: Vec<(String, GattCharacteristic)> = Vec::new();
        let mut descs: Vec<(String, String)> = Vec::new();
        for path in paths {
            let ifs = &objects[path];
            if let Some(s) = ifs.get(SERVICE) {
                let uuid = s
                    .get("UUID")
                    .and_then(|v| as_str(v))
                    .unwrap_or("")
                    .to_string();
                services.push((
                    path.as_str().to_string(),
                    GattService {
                        name: label(&uuid),
                        uuid,
                        primary: s.get("Primary").and_then(|v| as_bool(v)).unwrap_or(false),
                        characteristics: vec![],
                    },
                ));
            } else if let Some(c) = ifs.get(CHARACTERISTIC) {
                let uuid = c
                    .get("UUID")
                    .and_then(|v| as_str(v))
                    .unwrap_or("")
                    .to_string();
                let service = c
                    .get("Service")
                    .and_then(|v| as_path(v))
                    .unwrap_or_default();
                chars.push((
                    service,
                    GattCharacteristic {
                        name: label(&uuid),
                        uuid,
                        flags: c.get("Flags").map(|v| as_strings(v)).unwrap_or_default(),
                        descriptors: vec![],
                        value: None,
                        text: None,
                        read_error: None,
                        path: path.as_str().to_string(),
                    },
                ));
            } else if let Some(d) = ifs.get(DESCRIPTOR) {
                let owner = d
                    .get("Characteristic")
                    .and_then(|v| as_path(v))
                    .unwrap_or_default();
                let uuid = d
                    .get("UUID")
                    .and_then(|v| as_str(v))
                    .unwrap_or("")
                    .to_string();
                descs.push((owner, uuid));
            }
        }

        for (owner, uuid) in descs {
            if let Some((_, c)) = chars.iter_mut().find(|(_, c)| c.path == owner) {
                c.descriptors.push(uuid);
            }
        }
        if read_values {
            // Standard characteristics first: the X-T200 disconnects an unregistered
            // client after a vendor read, and the standard ones (firmware revision…)
            // are worth having before that happens.
            let mut order: Vec<usize> = (0..chars.len())
                .filter(|&i| chars[i].1.flags.iter().any(|f| f == "read"))
                .collect();
            order
                .sort_by_key(|&i| !ble::parse_uuid(&chars[i].1.uuid).is_some_and(ble::is_sig_uuid));
            let mut dropped_after: Option<String> = None;
            for i in order {
                let c = &mut chars[i].1;
                if let Some(culprit) = &dropped_after {
                    c.read_error = Some(format!(
                        "not attempted: link dropped after reading {culprit}"
                    ));
                    continue;
                }
                match self.read_path(&c.path).await {
                    Ok(v) => {
                        c.value = Some(ble::hex(&v));
                        c.text = ble::printable(&v);
                    }
                    Err(e) => {
                        c.read_error = Some(e.to_string());
                        if !self.is_connected().await {
                            dropped_after =
                                Some(c.name.map(str::to_owned).unwrap_or_else(|| c.uuid.clone()));
                        }
                    }
                }
            }
        }
        for (service, c) in chars {
            if let Some((_, s)) = services.iter_mut().find(|(p, _)| *p == service) {
                s.characteristics.push(c);
            }
        }
        Ok(services.into_iter().map(|(_, s)| s).collect())
    }

    pub async fn is_connected(&self) -> bool {
        match proxy(&self.conn, self.device.as_str().to_string(), DEVICE).await {
            Ok(d) => d.get_property::<bool>("Connected").await.unwrap_or(false),
            Err(_) => false,
        }
    }

    /// Disconnect, unless the device was already connected before we came along.
    pub async fn disconnect(self) -> Result<(), BleError> {
        if !self.was_connected {
            let device = proxy(&self.conn, self.device.as_str().to_string(), DEVICE).await?;
            device
                .call::<_, _, ()>("Disconnect", &())
                .await
                .map_err(stack)?;
        }
        Ok(())
    }

    fn path_for(&self, uuid: u128) -> Result<&str, BleError> {
        self.characteristics
            .get(&uuid)
            .map(String::as_str)
            .ok_or_else(|| BleError::NoSuchCharacteristic(ble::uuid_to_string(uuid)))
    }

    async fn read_path(&self, path: &str) -> Result<Vec<u8>, BleError> {
        let c = proxy(&self.conn, path.to_string(), CHARACTERISTIC).await?;
        let opts: HashMap<&str, Value> = HashMap::new();
        c.call("ReadValue", &(opts,)).await.map_err(stack)
    }
}

impl BleLink for BluezLink {
    async fn read(&self, characteristic: u128) -> Result<Vec<u8>, BleError> {
        self.read_path(self.path_for(characteristic)?).await
    }

    async fn write(
        &self,
        characteristic: u128,
        data: &[u8],
        kind: WriteKind,
    ) -> Result<(), BleError> {
        let c = proxy(
            &self.conn,
            self.path_for(characteristic)?.to_string(),
            CHARACTERISTIC,
        )
        .await?;
        let kind = match kind {
            WriteKind::WithResponse => "request",
            WriteKind::WithoutResponse => "command",
        };
        let opts: HashMap<&str, Value> = HashMap::from([("type", Value::from(kind))]);
        c.call::<_, _, ()>("WriteValue", &(data, opts))
            .await
            .map_err(stack)
    }

    async fn subscribe(&self, characteristic: u128) -> Result<Notifications, BleError> {
        let path = self.path_for(characteristic)?.to_string();
        let props = proxy(&self.conn, path.clone(), "org.freedesktop.DBus.Properties").await?;
        // Listen before StartNotify so the first notification can't slip past.
        tracing::trace!(%path, "subscribing to PropertiesChanged");
        let mut signals = props
            .receive_signal("PropertiesChanged")
            .await
            .map_err(stack)?;
        let c = proxy(&self.conn, path, CHARACTERISTIC).await?;
        tracing::trace!("StartNotify");
        c.call::<_, _, ()>("StartNotify", &())
            .await
            .map_err(stack)?;
        tracing::trace!("notifying");

        let (tx, rx) = tokio::sync::mpsc::channel(64);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tx.closed() => break,
                    msg = signals.next() => {
                        let Some(msg) = msg else { break };
                        let Ok((iface, changed, _)) = msg.body().deserialize::<(String, Props, Vec<String>)>() else {
                            continue;
                        };
                        if iface != CHARACTERISTIC {
                            continue;
                        }
                        if let Some(v) = changed.get("Value").and_then(|v| as_bytes(v))
                            && tx.send(v).await.is_err()
                        {
                            break;
                        }
                    }
                }
            }
            let _ = c.call::<_, _, ()>("StopNotify", &()).await;
        });
        Ok(rx)
    }

    fn describe(&self) -> String {
        format!("BLE {}", self.address)
    }
}

/// `Device1.Connect`, retried once. BlueZ's own timeout can be long or absent over
/// zbus, so each attempt is bounded.
async fn connect_link(device: &Proxy<'static>) -> Result<(), BleError> {
    let mut last = BleError::Timeout("connecting");
    for attempt in 0..2 {
        match tokio::time::timeout(CONNECT_TIMEOUT, device.call::<_, _, ()>("Connect", &())).await {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(e)) => {
                tracing::debug!(attempt, "Connect failed: {e}");
                last = stack(e);
            }
            Err(_) => {
                tracing::debug!(attempt, "Connect timed out");
                last = BleError::Timeout(
                    "connecting (is the camera advertising and not connected to a phone?)",
                );
                cancel(device).await;
            }
        }
    }
    Err(last)
}

/// Wait for `ServicesResolved`, noticing if the camera drops the link meanwhile.
async fn wait_services(device: &Proxy<'static>, was_connected: bool) -> Result<(), BleError> {
    let started = tokio::time::Instant::now();
    let mut seen_connected = was_connected;
    loop {
        if device
            .get_property::<bool>("ServicesResolved")
            .await
            .unwrap_or(false)
        {
            tracing::info!(secs = started.elapsed().as_secs_f32(), "services resolved");
            return Ok(());
        }
        let connected = device
            .get_property::<bool>("Connected")
            .await
            .unwrap_or(false);
        if connected {
            seen_connected = true;
        } else if seen_connected {
            return Err(BleError::Dropped(started.elapsed().as_secs_f32()));
        }
        if started.elapsed() > SERVICES_TIMEOUT {
            return Err(BleError::Timeout("GATT service discovery"));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Abandon a pending or half-open connection so BlueZ stops retrying it.
async fn cancel(device: &Proxy<'static>) {
    if let Err(e) = device.call::<_, _, ()>("Disconnect", &()).await {
        tracing::debug!("Disconnect: {e}");
    }
}

async fn stop_discovery(adapter: &Proxy<'static>) {
    if let Err(e) = adapter.call::<_, _, ()>("StopDiscovery", &()).await {
        tracing::debug!("StopDiscovery: {e}");
    }
}

async fn managed_objects(conn: &Connection) -> Result<Objects, BleError> {
    let om = proxy(conn, "/".to_string(), "org.freedesktop.DBus.ObjectManager").await?;
    om.call("GetManagedObjects", &())
        .await
        .map_err(|e| match e {
            zbus::Error::MethodError(name, ..)
                if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown" =>
            {
                BleError::Stack("bluetoothd is not running (systemctl start bluetooth)".into())
            }
            e => stack(e),
        })
}

async fn proxy(
    conn: &Connection,
    path: String,
    interface: &'static str,
) -> Result<Proxy<'static>, BleError> {
    Builder::new(conn)
        .destination(BLUEZ)
        .path(path)
        .interface(interface)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .map_err(stack)
}

fn stack(e: zbus::Error) -> BleError {
    BleError::Stack(ble::annotate_att_error(&e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ov(v: Value<'static>) -> OwnedValue {
        OwnedValue::try_from(v).unwrap()
    }

    #[test]
    fn parses_bluez_device_properties() {
        let mut mfr: HashMap<u16, Value<'static>> = HashMap::new();
        mfr.insert(0x04D8, Value::from(vec![0x02u8, 0xDE, 0xAD, 0xBE, 0xEF]));
        mfr.insert(0x004C, Value::from(vec![0x10u8]));
        let props: Props = HashMap::from([
            ("Address".to_string(), ov(Value::from("AA:BB:CC:DD:EE:FF"))),
            ("AddressType".to_string(), ov(Value::from("public"))),
            ("Name".to_string(), ov(Value::from("X-T200-1234"))),
            ("RSSI".to_string(), ov(Value::from(-61i16))),
            ("Paired".to_string(), ov(Value::from(false))),
            (
                "UUIDs".to_string(),
                ov(Value::from(vec!["0000180a-0000-1000-8000-00805f9b34fb"])),
            ),
            ("ManufacturerData".to_string(), ov(Value::from(mfr))),
        ]);
        let a = parse_device(&props).unwrap();
        assert_eq!(a.address, "AA:BB:CC:DD:EE:FF");
        assert_eq!(a.name.as_deref(), Some("X-T200-1234"));
        assert_eq!(a.rssi, Some(-61));
        assert_eq!(a.service_uuids.len(), 1);
        assert_eq!(
            a.manufacturer_data,
            vec![
                (0x004C, vec![0x10]),
                (0x04D8, vec![0x02, 0xDE, 0xAD, 0xBE, 0xEF])
            ]
        );
        assert_eq!(
            a.fujifilm_payload(),
            Some(&[0x02, 0xDE, 0xAD, 0xBE, 0xEF][..])
        );
    }

    #[test]
    fn device_without_address_is_skipped_and_missing_fields_default() {
        assert!(parse_device(&HashMap::new()).is_none());
        let props: Props =
            HashMap::from([("Address".to_string(), ov(Value::from("11:22:33:44:55:66")))]);
        let a = parse_device(&props).unwrap();
        assert_eq!(
            (a.rssi, a.paired, a.fujifilm_payload()),
            (None, false, None)
        );
    }
}
