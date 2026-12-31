//! An in-memory PTP responder that behaves like a camera in card-reader mode.
//!
//! It is not a model of the X-T200 (that comes from captures); it exercises the
//! same code paths so the CLI, desktop app and session tests run without hardware.

use std::collections::{BTreeMap, VecDeque};

use fx_proto::{
    Container, ContainerHeader, ContainerKind,
    codes::{
        events as ev, object_formats as fmt, operations as op, properties as prop, responses as rc,
    },
    container::{HEADER_LEN, data_header},
    dataset::{DeviceInfo, DevicePropDesc, ObjectInfo, PropForm, PropValue, StorageInfo, datatype},
};

use crate::{PtpTransport, TransportError};

pub const STORAGE_ID: u32 = 0x1000_0001;

#[derive(Clone)]
pub struct SimObject {
    pub handle: u32,
    pub info: ObjectInfo,
    pub data: Vec<u8>,
    pub thumb: Vec<u8>,
}

/// A way for the simulated camera to misbehave, to test recovery. Counted on
/// GetPartialObject reads of file chunks, which only imports and downloads use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimFault {
    /// The link drops (Wi-Fi gone, cable pulled) when the `n`-th chunk is asked for.
    DisconnectOnChunk(u32),
    /// The camera stops answering from the `n`-th chunk on (a frozen camera).
    StallOnChunk(u32),
}

/// The simulated card's movie.
const MOVIE: &[u8] = include_bytes!("sim_movie.mov");

/// Distinct photos the simulated card has; a longer list repeats them.
pub const PHOTOS: u32 = 48;

/// The photos and their thumbnails, oldest first, as the camera would store them
/// but without Exif. Drawn by `examples/sim_photos.rs`.
const PICTURES: [(&[u8], &[u8]); PHOTOS as usize] = {
    macro_rules! pictures {
        ($($n:literal)*) => {
            [$((
                include_bytes!(concat!("sim_photos/", $n, ".jpg")),
                include_bytes!(concat!("sim_photos/", $n, "t.jpg")),
            )),*]
        };
    }
    pictures!(
        "01" "02" "03" "04" "05" "06" "07" "08" "09" "10" "11" "12"
        "13" "14" "15" "16" "17" "18" "19" "20" "21" "22" "23" "24"
        "25" "26" "27" "28" "29" "30" "31" "32" "33" "34" "35" "36"
        "37" "38" "39" "40" "41" "42" "43" "44" "45" "46" "47" "48"
    )
};

/// What the live view looks at: wider than a frame, so the view can pan.
const LIVE_VIEW: &[u8] = include_bytes!("sim_photos/live.jpg");

/// Whether photo `i` (0 is the oldest) was taken with the camera held upright.
pub fn is_upright(i: u32) -> bool {
    i % PHOTOS % 5 == 2
}

/// The film simulation photo `i` (0 is the oldest) was taken with: each one once,
/// then mostly colour. The pictures are drawn to match.
pub fn film_simulation_of(i: u32) -> (u16, u16) {
    const COLOUR: [usize; 6] = [1, 0, 5, 10, 2, 6];
    FILM_SIMULATIONS[match i as usize % PHOTOS as usize {
        i @ 0..=10 => i,
        20 => 3,
        35 => 9,
        // The newest photo.
        47 => 10,
        i => COLOUR[i % COLOUR.len()],
    }]
}

/// Bytes the app reads from a JPEG's start for its EXIF orientation; reads this
/// small (orientation, a movie's header) are not file chunks.
const ORIENTATION_READ: u32 = 4 * 1024;

pub struct SimCamera {
    pub objects: Vec<SimObject>,
    /// Misbehave on purpose (tests).
    pub fault: Option<SimFault>,
    chunks: u32,
    /// Set once a fault has fired: the link is dead or the camera mute.
    broken: Option<SimFault>,
    pub battery: u8,
    session: Option<u32>,
    outbox: VecDeque<u8>,
    chunk: usize,
    /// A command waiting for its data-out phase.
    pending: Option<Container>,
    /// Every operation code received, for assertions in tests.
    pub log: Vec<u16>,
    /// (operation, transaction ID) of every command received.
    pub tids: Vec<(u16, u32)>,
    /// Fujifilm state as the `D212` event list reports it (property → value).
    pub fuji: BTreeMap<u16, u32>,
    /// The controls remote mode offers (0x902B).
    pub controls: Vec<DevicePropDesc>,
    /// Event containers for the event socket (55741), drained by [`Self::take_events`].
    events: Vec<u8>,
    /// Transaction ID of the photo in progress.
    capture: Option<u32>,
    /// 0xD226 = 1: GetObject sends a JPEG resized by the camera.
    compress_small: bool,
}

impl SimCamera {
    /// The camera as its Wi-Fi gallery shows it: `n_jpeg` JPEGs as handles 1..=N,
    /// newest first, with no folders (spec/wifi.md).
    pub fn wifi_gallery(n_jpeg: u32) -> Self {
        let mut cam = Self::new(n_jpeg);
        cam.objects
            .retain(|o| o.info.object_format == fmt::EXIF_JPEG);
        cam.objects.reverse();
        for (h, o) in (1..).zip(cam.objects.iter_mut()) {
            o.handle = h;
            o.info.parent_object = 0;
        }
        cam.reset_fuji_state();
        cam
    }

    /// A camera with a DCIM/100_FUJI folder holding `n_jpeg` JPEGs, one RAF and one MOV.
    pub fn new(n_jpeg: u32) -> Self {
        let mut objects = Vec::new();
        let folder = |handle, name: &str, parent| SimObject {
            handle,
            info: ObjectInfo {
                storage_id: STORAGE_ID,
                object_format: fmt::ASSOCIATION,
                parent_object: parent,
                association_type: 1,
                filename: name.into(),
                ..Default::default()
            },
            data: vec![],
            thumb: vec![],
        };
        objects.push(folder(1, "DCIM", 0));
        objects.push(folder(2, "100_FUJI", 1));
        // 16 photos a day from 2026-10-17, so galleries have several days.
        let date = |i: u32| format!("202610{:02}T{:02}{:02}00", 17 + i / 16, 9 + i % 12, i % 60);
        for i in 0..n_jpeg {
            // Every fifth one held upright, as the camera stores it: unturned pixels
            // and an EXIF orientation (a thumbnail without one).
            let (picture, thumb) = PICTURES[(i % PHOTOS) as usize];
            let data = with_exif(
                picture.to_vec(),
                is_upright(i).then_some(6),
                film_simulation_of(i),
            );
            let thumb = thumb.to_vec();
            objects.push(SimObject {
                handle: 100 + i,
                info: ObjectInfo {
                    storage_id: STORAGE_ID,
                    object_format: fmt::EXIF_JPEG,
                    compressed_size: data.len() as u32,
                    thumb_format: fmt::EXIF_JPEG,
                    thumb_compressed_size: thumb.len() as u32,
                    thumb_pix_width: 160,
                    thumb_pix_height: 120,
                    image_pix_width: 960,
                    image_pix_height: 640,
                    image_bit_depth: 24,
                    parent_object: 2,
                    filename: format!("DSCF{:04}.JPG", i + 1),
                    capture_date: date(i),
                    modification_date: date(i),
                    ..Default::default()
                },
                data,
                thumb,
            });
        }
        let blob = |handle, name: &str, format, len: usize| {
            let data: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
            SimObject {
                handle,
                info: ObjectInfo {
                    storage_id: STORAGE_ID,
                    object_format: format,
                    compressed_size: data.len() as u32,
                    parent_object: 2,
                    filename: name.into(),
                    capture_date: "20261017T120000".into(),
                    ..Default::default()
                },
                data,
                thumb: vec![],
            }
        };
        objects.push(blob(
            900,
            &format!("DSCF{:04}.RAF", n_jpeg + 1),
            fmt::UNDEFINED,
            3 * 1024 * 1024 + 17,
        ));
        // A real movie (3 s, 640×360, H.264; from `examples/sim_photos.rs`), so
        // its length can be read and a saved copy plays. Its header is at the end.
        let mut movie = blob(
            901,
            &format!("DSCF{:04}.MOV", n_jpeg + 2),
            fmt::QUICK_TIME,
            0,
        );
        movie.data = MOVIE.to_vec();
        movie.thumb = PICTURES[13].1.to_vec(); // the same lake
        movie.info.compressed_size = movie.data.len() as u32;
        movie.info.thumb_format = fmt::EXIF_JPEG;
        movie.info.thumb_compressed_size = movie.thumb.len() as u32;
        movie.info.thumb_pix_width = 160;
        movie.info.thumb_pix_height = 120;
        movie.info.image_pix_width = 640;
        movie.info.image_pix_height = 360;
        objects.push(movie);
        let mut cam = Self {
            objects,
            battery: 67,
            session: None,
            outbox: VecDeque::new(),
            chunk: 64 * 1024,
            pending: None,
            log: vec![],
            tids: vec![],
            fuji: BTreeMap::new(),
            controls: remote_controls(),
            events: Vec::new(),
            capture: None,
            compress_small: false,
            fault: None,
            chunks: 0,
            broken: None,
        };
        cam.reset_fuji_state();
        cam
    }

    /// A card that has seen some life, listed over USB: the camera's numbering was
    /// reset, so `101_FUJI` repeats names from `100_FUJI` (one at the very same
    /// size); a file whose date is missing, one from a clock that was never set,
    /// an empty file, a name with no extension, an odd and a very long name.
    pub fn messy_card() -> Self {
        let mut cam = Self::new(3);
        let original = cam
            .objects
            .iter()
            .find(|o| o.info.filename == "DSCF0001.JPG")
            .cloned()
            .expect("DSCF0001.JPG");
        cam.objects.push(SimObject {
            handle: 3,
            info: ObjectInfo {
                storage_id: STORAGE_ID,
                object_format: fmt::ASSOCIATION,
                parent_object: 1,
                association_type: 1,
                filename: "101_FUJI".into(),
                ..Default::default()
            },
            data: vec![],
            thumb: vec![],
        });
        let mut file = |handle: u32, name: &str, date: &str, data: Vec<u8>, thumb: Vec<u8>| {
            cam.objects.push(SimObject {
                handle,
                info: ObjectInfo {
                    storage_id: STORAGE_ID,
                    object_format: fmt::EXIF_JPEG,
                    compressed_size: data.len() as u32,
                    thumb_format: fmt::EXIF_JPEG,
                    thumb_compressed_size: thumb.len() as u32,
                    parent_object: 3,
                    filename: name.into(),
                    capture_date: date.into(),
                    modification_date: date.into(),
                    ..Default::default()
                },
                data,
                thumb,
            });
        };
        // Another photo with the same name and size, the same day.
        let mut twin = original.data.clone();
        let mid = twin.len() / 2;
        twin[mid] ^= 0x5A;
        file(
            1000,
            "DSCF0001.JPG",
            &original.info.capture_date,
            twin,
            original.thumb.clone(),
        );
        // The same name, another size.
        file(
            1001,
            "DSCF0002.JPG",
            "20261017T180000",
            jpeg(640, 480, 7),
            jpeg(160, 120, 7),
        );
        file(1002, "DSCF0003.JPG", "", jpeg(320, 240, 8), vec![]);
        file(
            1003,
            "DSCF0004.JPG",
            "00000000T000000",
            jpeg(320, 240, 9),
            vec![],
        );
        file(1004, "DSCF0005.JPG", "20261018T090000", vec![], vec![]);
        file(
            1005,
            "README",
            "20261018T090100",
            b"not a photo".to_vec(),
            vec![],
        );
        file(
            1006,
            "Ünïcødé 写真.JPG",
            "20261018T090200",
            jpeg(320, 240, 10),
            vec![],
        );
        let long = format!("{}.JPG", "L".repeat(300));
        file(1007, &long, "20261018T090300", jpeg(320, 240, 11), vec![]);
        cam.reset_fuji_state();
        cam
    }

    fn reset_fuji_state(&mut self) {
        let mut fuji = BTreeMap::from([
            (prop::FUJI_CAMERA_STATE, 0),
            (prop::FUJI_OBJECT_COUNT, self.objects.len() as u32),
            (prop::FUJI_FOCUS_STATUS, 0),
            (prop::FUJI_FOCUS_POINT_VALUE, 0x1009_0704),
            (prop::FUJI_SHOTS_REMAINING, 1376),
            (prop::EXPOSURE_PROGRAM_MODE, 2),
        ]);
        for c in &self.controls {
            if let PropValue::UInt(v) = c.current {
                fuji.insert(c.code, v as u32);
            }
        }
        self.fuji = fuji;
    }

    /// Bytes the camera sent on its event socket since the last call: whole event
    /// containers (capture started/finished, focus), as on port 55741.
    pub fn take_events(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.events)
    }

    fn event(&mut self, code: u16, params: &[u32]) {
        let c = Container {
            kind: ContainerKind::Event,
            code,
            transaction_id: params.first().copied().unwrap_or(0),
            params: params.to_vec(),
        };
        self.events.extend(c.encode());
    }

    /// Remote-mode operations (spec/wifi.md, "Remote mode state"). `None` if `code`
    /// is not one of them.
    fn handle_fuji(
        &mut self,
        code: u16,
        tid: u32,
        p: &[u32],
        data_in: Option<&[u8]>,
    ) -> Option<()> {
        let arg = |i: usize| p.get(i).copied().unwrap_or(0);
        match code {
            op::GET_DEVICE_PROP_VALUE if arg(0) as u16 == prop::FUJI_EVENTS_LIST => {
                let mut w = fx_proto::Writer::new();
                w.u16(self.fuji.len() as u16);
                for (k, v) in &self.fuji {
                    w.u16(*k).u32(*v);
                }
                self.data(code, tid, &w.finish());
                self.respond(rc::OK, tid, &[]);
            }
            op::SET_DEVICE_PROP_VALUE => {
                let property = arg(0) as u16;
                let value = match data_in.unwrap_or_default() {
                    [a, b] => u16::from_le_bytes([*a, *b]) as u32,
                    [a, b, c, d] => u32::from_le_bytes([*a, *b, *c, *d]),
                    _ => {
                        self.respond(rc::INVALID_DEVICE_PROP_VALUE, tid, &[]);
                        return Some(());
                    }
                };
                if let Some(c) = self.controls.iter_mut().find(|c| c.code == property) {
                    let allowed = match &c.form {
                        PropForm::Enum(vs) => vs.contains(&PropValue::UInt(value as u128)),
                        _ => true,
                    };
                    if !allowed {
                        self.respond(rc::INVALID_DEVICE_PROP_VALUE, tid, &[]);
                        return Some(());
                    }
                    c.current = PropValue::UInt(value as u128);
                }
                if property == prop::FUJI_COMPRESS_SMALL {
                    self.compress_small = value == 1;
                }
                if property == prop::FUJI_CAMERA_STATE || self.fuji.contains_key(&property) {
                    self.fuji.insert(property, value);
                }
                self.respond(rc::OK, tid, &[]);
            }
            op::FUJI_REMOTE_PROP_DESCS => {
                let mut w = fx_proto::Writer::new();
                w.u32(self.controls.len() as u32);
                for c in &self.controls {
                    let d = c.encode();
                    w.u32(d.len() as u32 + 4).bytes(&d);
                }
                self.data(code, tid, &w.finish());
                self.respond(rc::OK, tid, &[]);
            }
            op::INITIATE_OPEN_CAPTURE | op::TERMINATE_OPEN_CAPTURE => {
                self.respond(rc::OK, tid, &[]);
            }
            op::INITIATE_CAPTURE if self.capture.is_some() => {
                self.respond(rc::DEVICE_BUSY, tid, &[]);
            }
            op::INITIATE_CAPTURE => {
                self.capture = Some(tid);
                self.event(ev::FUJI_CAPTURE_STARTED, &[tid, tid]);
                self.event(ev::FUJI_EVENT_C001, &[tid, tid, 0]);
                self.respond(rc::OK, tid, &[]);
            }
            op::FUJI9022 => {
                if let Some(shot) = self.capture.take() {
                    self.event(ev::CAPTURE_COMPLETE, &[shot]);
                    *self.fuji.entry(prop::FUJI_OBJECT_COUNT).or_default() += 1;
                    let left = self.fuji.entry(prop::FUJI_SHOTS_REMAINING).or_default();
                    *left = left.saturating_sub(1);
                }
                self.respond(rc::OK, tid, &[]);
            }
            op::FUJI_FOCUS_POINT => {
                self.fuji.insert(prop::FUJI_FOCUS_POINT_VALUE, arg(0));
                self.fuji.insert(prop::FUJI_FOCUS_STATUS, 1);
                self.event(ev::FUJI_FOCUS_EVENT, &[]);
                self.respond(rc::OK, tid, &[]);
            }
            op::FUJI_RELEASE_FOCUS => {
                self.fuji.insert(prop::FUJI_FOCUS_STATUS, 0);
                self.respond(rc::OK, tid, &[]);
            }
            _ => return None,
        }
        Some(())
    }

    pub fn device_info() -> DeviceInfo {
        DeviceInfo {
            standard_version: 100,
            vendor_extension_id: 6,
            vendor_extension_version: 100,
            vendor_extension_desc: "microsoft.com: 1.0".into(),
            functional_mode: 0,
            operations_supported: vec![
                op::GET_DEVICE_INFO,
                op::OPEN_SESSION,
                op::CLOSE_SESSION,
                op::GET_STORAGE_I_DS,
                op::GET_STORAGE_INFO,
                op::GET_NUM_OBJECTS,
                op::GET_OBJECT_HANDLES,
                op::GET_OBJECT_INFO,
                op::GET_OBJECT,
                op::GET_THUMB,
                op::DELETE_OBJECT,
                op::GET_DEVICE_PROP_DESC,
                op::GET_DEVICE_PROP_VALUE,
                op::GET_PARTIAL_OBJECT,
            ],
            events_supported: vec![0x4002, 0x4003],
            device_properties_supported: vec![prop::BATTERY_LEVEL, prop::DATE_TIME],
            capture_formats: vec![],
            image_formats: vec![fmt::EXIF_JPEG, fmt::QUICK_TIME, fmt::UNDEFINED],
            manufacturer: "FUJIFILM".into(),
            model: "X-T200 (simulated)".into(),
            device_version: "1.16".into(),
            serial_number: "SIM0000001".into(),
        }
    }

    fn respond(&mut self, code: u16, tid: u32, params: &[u32]) {
        let c = Container {
            kind: ContainerKind::Response,
            code,
            transaction_id: tid,
            params: params.to_vec(),
        };
        self.outbox.extend(c.encode());
    }

    fn data(&mut self, code: u16, tid: u32, payload: &[u8]) {
        self.outbox.extend(data_header(code, tid, payload.len()));
        self.outbox.extend(payload);
    }

    fn object(&self, handle: u32) -> Option<&SimObject> {
        self.objects.iter().find(|o| o.handle == handle)
    }

    fn handle_command(&mut self, cmd: Container, data_in: Option<&[u8]>) {
        let (code, tid, p) = (cmd.code, cmd.transaction_id, cmd.params.clone());
        self.tids.push((code, tid));
        let arg = |i: usize| p.get(i).copied().unwrap_or(0);
        self.log.push(code);
        if code != op::GET_DEVICE_INFO && code != op::OPEN_SESSION && self.session.is_none() {
            return self.respond(rc::SESSION_NOT_OPEN, tid, &[]);
        }
        if self.handle_fuji(code, tid, &p, data_in).is_some() {
            return;
        }
        match code {
            op::GET_DEVICE_INFO => {
                self.data(code, tid, &Self::device_info().encode());
                self.respond(rc::OK, tid, &[]);
            }
            op::OPEN_SESSION => {
                if self.session.is_some() {
                    self.respond(rc::SESSION_ALREADY_OPEN, tid, &[]);
                } else {
                    self.session = Some(arg(0));
                    self.respond(rc::OK, tid, &[]);
                }
            }
            op::CLOSE_SESSION => {
                self.session = None;
                self.respond(rc::OK, tid, &[]);
            }
            op::GET_STORAGE_I_DS => {
                let mut w = fx_proto::Writer::new();
                w.u32_array(&[STORAGE_ID]);
                self.data(code, tid, &w.finish());
                self.respond(rc::OK, tid, &[]);
            }
            op::GET_STORAGE_INFO => {
                if arg(0) != STORAGE_ID {
                    return self.respond(rc::INVALID_STORAGE_ID, tid, &[]);
                }
                let used: u64 = self.objects.iter().map(|o| o.data.len() as u64).sum();
                let si = StorageInfo {
                    storage_type: 4,
                    filesystem_type: 3,
                    access_capability: 0,
                    max_capacity: 32_000_000_000,
                    free_space_bytes: 32_000_000_000 - used,
                    free_space_images: 2400,
                    description: "SD".into(),
                    volume_label: String::new(),
                };
                self.data(code, tid, &si.encode());
                self.respond(rc::OK, tid, &[]);
            }
            op::GET_NUM_OBJECTS | op::GET_OBJECT_HANDLES => {
                let (format, parent) = (arg(1), arg(2));
                let handles: Vec<u32> = self
                    .objects
                    .iter()
                    .filter(|o| format == 0 || o.info.object_format as u32 == format)
                    .filter(|o| match parent {
                        0 => true,
                        0xFFFF_FFFF => o.info.parent_object == 0,
                        h => o.info.parent_object == h,
                    })
                    .map(|o| o.handle)
                    .collect();
                if code == op::GET_NUM_OBJECTS {
                    self.respond(rc::OK, tid, &[handles.len() as u32]);
                } else {
                    let mut w = fx_proto::Writer::new();
                    w.u32_array(&handles);
                    self.data(code, tid, &w.finish());
                    self.respond(rc::OK, tid, &[]);
                }
            }
            op::GET_OBJECT_INFO | op::GET_OBJECT | op::GET_THUMB | op::GET_PARTIAL_OBJECT => {
                let Some(obj) = self.object(arg(0)).cloned() else {
                    return self.respond(rc::INVALID_OBJECT_HANDLE, tid, &[]);
                };
                match code {
                    op::GET_OBJECT_INFO => self.data(code, tid, &obj.info.encode()),
                    op::GET_OBJECT
                        if self.compress_small && obj.info.object_format == fmt::EXIF_JPEG =>
                    {
                        self.data(code, tid, &resized(&obj.data))
                    }
                    op::GET_OBJECT => self.data(code, tid, &obj.data),
                    op::GET_THUMB if obj.thumb.is_empty() => {
                        return self.respond(rc::NO_THUMBNAIL_PRESENT, tid, &[]);
                    }
                    op::GET_THUMB => self.data(code, tid, &obj.thumb),
                    _ => {
                        let start = (arg(1) as usize).min(obj.data.len());
                        let end = start.saturating_add(arg(2) as usize).min(obj.data.len());
                        self.data(code, tid, &obj.data[start..end]);
                        return self.respond(rc::OK, tid, &[(end - start) as u32]);
                    }
                }
                self.respond(rc::OK, tid, &[]);
            }
            op::DELETE_OBJECT => {
                let before = self.objects.len();
                let h = arg(0);
                self.objects.retain(|o| o.handle != h);
                let code = if self.objects.len() < before {
                    rc::OK
                } else {
                    rc::INVALID_OBJECT_HANDLE
                };
                self.respond(code, tid, &[]);
            }
            op::GET_DEVICE_PROP_DESC | op::GET_DEVICE_PROP_VALUE => {
                let desc = match arg(0) as u16 {
                    prop::BATTERY_LEVEL => DevicePropDesc {
                        code: prop::BATTERY_LEVEL,
                        datatype: datatype::UINT8,
                        writable: false,
                        default: PropValue::UInt(100),
                        current: PropValue::UInt(self.battery as u128),
                        form: PropForm::Range {
                            min: PropValue::UInt(0),
                            max: PropValue::UInt(100),
                            step: PropValue::UInt(1),
                        },
                    },
                    prop::DATE_TIME => DevicePropDesc {
                        code: prop::DATE_TIME,
                        datatype: datatype::STR,
                        writable: true,
                        default: PropValue::Str(String::new()),
                        current: PropValue::Str("20261017T154500".into()),
                        form: PropForm::None,
                    },
                    _ => return self.respond(rc::DEVICE_PROP_NOT_SUPPORTED, tid, &[]),
                };
                if code == op::GET_DEVICE_PROP_DESC {
                    self.data(code, tid, &desc.encode());
                } else {
                    let mut w = fx_proto::Writer::new();
                    desc.current.encode(&mut w, desc.datatype);
                    self.data(code, tid, &w.finish());
                }
                self.respond(rc::OK, tid, &[]);
            }
            _ => {
                let _ = data_in;
                self.respond(rc::OPERATION_NOT_SUPPORTED, tid, &[]);
            }
        }
    }
}

/// Operations whose request carries a data-out phase.
fn has_data_out(code: u16) -> bool {
    matches!(
        code,
        op::SET_DEVICE_PROP_VALUE | op::SEND_OBJECT_INFO | op::SEND_OBJECT
    )
}

impl PtpTransport for SimCamera {
    async fn send(&mut self, data: &[u8]) -> Result<(), TransportError> {
        match self.broken {
            Some(SimFault::DisconnectOnChunk(_)) => return Err(TransportError::Disconnected),
            Some(SimFault::StallOnChunk(_)) => return Ok(()), // swallowed; no answer comes
            None => {}
        }
        let header =
            ContainerHeader::decode(data).map_err(|e| TransportError::Usb(e.to_string()))?;
        match header.kind {
            ContainerKind::Command => {
                let cmd =
                    Container::decode(data).map_err(|e| TransportError::Usb(e.to_string()))?;
                // File chunks only: reads of 4 KiB or less (a JPEG's orientation, a
                // movie's length, while the gallery shows thumbnails) don't count.
                if cmd.code == op::GET_PARTIAL_OBJECT
                    && cmd.params.get(2).is_some_and(|max| *max > ORIENTATION_READ)
                {
                    self.chunks += 1;
                    if let Some(f) = self.fault {
                        let n = match f {
                            SimFault::DisconnectOnChunk(n) | SimFault::StallOnChunk(n) => n,
                        };
                        if self.chunks >= n {
                            self.broken = Some(f);
                            self.outbox.clear();
                            return match f {
                                SimFault::DisconnectOnChunk(_) => Err(TransportError::Disconnected),
                                SimFault::StallOnChunk(_) => Ok(()),
                            };
                        }
                    }
                }
                if has_data_out(cmd.code) {
                    self.pending = Some(cmd);
                } else {
                    self.handle_command(cmd, None);
                }
            }
            ContainerKind::Data => {
                if let Some(cmd) = self.pending.take() {
                    self.handle_command(cmd, Some(&data[HEADER_LEN..]));
                }
            }
            _ => {
                return Err(TransportError::Usb(
                    "host sent a response/event container".into(),
                ));
            }
        }
        Ok(())
    }

    async fn recv(&mut self) -> Result<Vec<u8>, TransportError> {
        if let Some(SimFault::DisconnectOnChunk(_)) = self.broken {
            return Err(TransportError::Disconnected);
        }
        if self.outbox.is_empty() {
            return Err(TransportError::Timeout);
        }
        let n = self.chunk.min(self.outbox.len());
        Ok(self.outbox.drain(..n).collect())
    }

    fn describe(&self) -> String {
        "simulated X-T200".into()
    }
}

/// One 640×480 live view frame for the simulated remote mode: misty hills, the
/// camera swaying slowly from side to side, with birds crossing so that the frame
/// rate is visible.
pub fn live_view_frame(n: u32) -> Vec<u8> {
    static SCENE: std::sync::OnceLock<image::RgbImage> = std::sync::OnceLock::new();
    let scene = SCENE.get_or_init(|| {
        image::load_from_memory_with_format(LIVE_VIEW, image::ImageFormat::Jpeg)
            .expect("embedded live view picture")
            .to_rgb8()
    });
    // Letterboxed like the camera's 3:2 picture in a 4:3 frame.
    const TOP: u32 = 53;
    let mut img = image::RgbImage::new(640, 480);
    let room = (scene.width() - img.width()) as f32;
    let left = room * (0.5 - 0.5 * (n as f32 * 0.012).cos());
    let part = image::imageops::crop_imm(scene, left as u32, 0, 640, scene.height());
    image::imageops::replace(&mut img, &*part, 0, TOP as i64);
    for (k, (ahead, height)) in [(0, 96.0), (34, 112.0), (58, 88.0)].into_iter().enumerate() {
        // A pair of beating wings, a few pixels thick.
        let x0 = ((n * 3 + ahead) % 720) as f32 - 40.0;
        let y0 = height + 7.0 * (n as f32 * 0.05 + k as f32).sin();
        let beat = (n as f32 * 0.55 + k as f32 * 1.7).sin();
        for dx in -11i32..=11 {
            let t = dx.abs() as f32 / 11.0;
            let y = y0 - 8.0 * beat * t * (1.6 - t) + 3.0 * t * t;
            for thick in 0..(3 - (t * 2.0) as i32) {
                let (x, y) = (x0 as i32 + dx, y as i32 + thick);
                if (0..640).contains(&x) {
                    img.put_pixel(x as u32, y as u32, image::Rgb([38, 52, 50]));
                }
            }
        }
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 70)
        .encode_image(&img)
        .expect("in-memory JPEG encode");
    out
}

/// The X-T200's film simulations as its maker notes record them: (saturation
/// `0x1003`, film mode `0x1401`), in the camera's menu order (spec/wifi.md).
pub const FILM_SIMULATIONS: [(u16, u16); 11] = [
    (0, 0x000), // PROVIA / Standard
    (0, 0x200), // Velvia / Vivid
    (0, 0x120), // ASTIA / Soft
    (0x300, 0), // Monochrome
    (0x310, 0), // Sepia
    (0, 0x501), // PRO Neg. Hi
    (0, 0x500), // PRO Neg. Std
    (0x302, 0), // Monochrome + Ye
    (0x301, 0), // Monochrome + R
    (0x303, 0), // Monochrome + G
    (0, 0x600), // Classic Chrome
];

/// `jpeg` with an APP1 Exif segment right after SOI: an orientation (if any) and
/// Fujifilm maker notes with a film simulation (`(saturation, film mode)`).
pub fn with_exif(jpeg: Vec<u8>, orientation: Option<u16>, film: (u16, u16)) -> Vec<u8> {
    fn entry(out: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32) {
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    const SHORT: u16 = 3;
    const LONG: u16 = 4;
    const UNDEFINED: u16 = 7;
    // The maker note: "FUJIFILM", the offset of its IFD, two SHORT entries.
    let mut note = b"FUJIFILM".to_vec();
    note.extend(12u32.to_le_bytes());
    note.extend(2u16.to_le_bytes());
    entry(&mut note, 0x1003, SHORT, 1, film.0 as u32);
    entry(&mut note, 0x1401, SHORT, 1, film.1 as u32);
    note.extend(0u32.to_le_bytes());

    let mut tiff = b"II*\0".to_vec();
    tiff.extend(8u32.to_le_bytes());
    let n0 = 1 + orientation.is_some() as u16;
    let exif_at = 8 + 2 + 12 * n0 as u32 + 4;
    tiff.extend(n0.to_le_bytes());
    if let Some(o) = orientation {
        entry(&mut tiff, 0x0112, SHORT, 1, o as u32);
    }
    entry(&mut tiff, 0x8769, LONG, 1, exif_at);
    tiff.extend(0u32.to_le_bytes());
    let note_at = exif_at + 2 + 12 + 4;
    tiff.extend(1u16.to_le_bytes());
    entry(&mut tiff, 0x927C, UNDEFINED, note.len() as u32, note_at);
    tiff.extend(0u32.to_le_bytes());
    tiff.extend(note);
    let mut out = jpeg[..2].to_vec();
    out.extend([0xFF, 0xE1]);
    out.extend(((2 + 6 + tiff.len()) as u16).to_be_bytes());
    out.extend(b"Exif\0\0");
    out.extend(tiff);
    out.extend(&jpeg[2..]);
    out
}

/// The camera's resized copy of a JPEG: half the size each way, with the
/// original's leading Exif segment kept. Anything that does not decode is sent as is.
fn resized(original: &[u8]) -> Vec<u8> {
    let Ok(img) = image::load_from_memory_with_format(original, image::ImageFormat::Jpeg) else {
        return original.to_vec();
    };
    let small = img
        .thumbnail((img.width() / 2).max(1), (img.height() / 2).max(1))
        .to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 70)
        .encode_image(&small)
        .expect("in-memory JPEG encode");
    match original {
        [0xFF, 0xD8, 0xFF, 0xE1, hi, lo, ..] => {
            let end = 4 + u16::from_be_bytes([*hi, *lo]) as usize;
            let mut with_exif = out[..2].to_vec();
            with_exif.extend(&original[2..end.min(original.len())]);
            with_exif.extend(&out[2..]);
            with_exif
        }
        _ => out,
    }
}

/// A plain test image for the odd files of [`SimCamera::messy_card`]: a gradient whose hue shifts with `seed`, with a frame number bar.
fn jpeg(w: u32, h: u32, seed: u32) -> Vec<u8> {
    let hue = (seed * 47 % 360) as f32;
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        let t = x as f32 / w as f32;
        let v = 0.35 + 0.65 * (1.0 - y as f32 / h as f32);
        let (r, g, b) = hsv((hue + 60.0 * t) % 360.0, 0.55, v);
        if y > h * 9 / 10 && x < w * (seed % 10 + 1) / 10 {
            image::Rgb([240, 240, 240])
        } else {
            image::Rgb([r, g, b])
        }
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
        .encode_image(&img)
        .unwrap();
    out
}

fn hsv(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((r + m) * 255.0) as u8,
        ((g + m) * 255.0) as u8,
        ((b + m) * 255.0) as u8,
    )
}

/// Controls like the X-T200 offers in P mode (0x902B, cap-wifi-20261020-app):
/// exposure compensation, ISO, white balance and film simulation.
pub fn remote_controls() -> Vec<DevicePropDesc> {
    let desc = |code, dt, current: u128, values: Vec<u128>| DevicePropDesc {
        code,
        datatype: dt,
        writable: true,
        default: PropValue::UInt(values[0]),
        current: PropValue::UInt(current),
        form: PropForm::Enum(values.into_iter().map(PropValue::UInt).collect()),
    };
    // −5 … +5 EV in thirds, as signed thousandths in a u16.
    let ev: Vec<u128> = (-15..=15)
        .map(|t: i32| ((t as f64 * 1000.0 / 3.0).round() as i16 as u16) as u128)
        .collect();
    vec![
        desc(
            prop::EXPOSURE_BIAS_COMPENSATION,
            datatype::UINT16,
            0x3E8,
            ev,
        ),
        desc(
            prop::FUJI_ISO,
            datatype::UINT32,
            0x8000_0C80,
            vec![
                0x8000_1900,
                0x8000_0C80,
                0x8000_0640,
                0x8000_0320,
                0x8000_0190,
                0x4000_C800,
                0x4000_6400,
                0x3200,
                0x2710,
                0x1F40,
                0x1900,
                0x1388,
                0xFA0,
                0xC80,
                0x9C4,
                0x7D0,
                0x640,
                0x4E2,
                0x3E8,
                0x320,
                0x280,
                0x1F4,
                0x190,
                0x140,
                0xFA,
                0xC8,
                0x4000_0064,
            ],
        ),
        desc(
            prop::WHITE_BALANCE,
            datatype::UINT16,
            2,
            vec![
                2, 4, 6, 0x8001, 0x8002, 0x8003, 0x8006, 0x800A, 0x800B, 0x800C,
            ],
        ),
        desc(
            prop::FUJI_FILM_SIMULATION,
            datatype::UINT16,
            1,
            vec![1, 2, 3, 4, 5, 11, 6, 7, 8, 9, 10],
        ),
    ]
}
