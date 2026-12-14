//! PTP datasets (ISO 15740 §5.5): DeviceInfo, StorageInfo, ObjectInfo, DevicePropDesc.
//! Each type decodes and encodes, so fixtures round-trip byte for byte.

use crate::codec::{DecodeError, Reader, Writer};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceInfo {
    pub standard_version: u16,
    pub vendor_extension_id: u32,
    pub vendor_extension_version: u16,
    pub vendor_extension_desc: String,
    pub functional_mode: u16,
    pub operations_supported: Vec<u16>,
    pub events_supported: Vec<u16>,
    pub device_properties_supported: Vec<u16>,
    pub capture_formats: Vec<u16>,
    pub image_formats: Vec<u16>,
    pub manufacturer: String,
    pub model: String,
    pub device_version: String,
    pub serial_number: String,
}

impl DeviceInfo {
    pub fn decode(buf: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(buf);
        Ok(Self {
            standard_version: r.u16()?,
            vendor_extension_id: r.u32()?,
            vendor_extension_version: r.u16()?,
            vendor_extension_desc: r.string()?,
            functional_mode: r.u16()?,
            operations_supported: r.u16_array()?,
            events_supported: r.u16_array()?,
            device_properties_supported: r.u16_array()?,
            capture_formats: r.u16_array()?,
            image_formats: r.u16_array()?,
            manufacturer: r.string()?,
            model: r.string()?,
            device_version: r.string()?,
            serial_number: r.string()?,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u16(self.standard_version)
            .u32(self.vendor_extension_id)
            .u16(self.vendor_extension_version)
            .string(&self.vendor_extension_desc)
            .u16(self.functional_mode)
            .u16_array(&self.operations_supported)
            .u16_array(&self.events_supported)
            .u16_array(&self.device_properties_supported)
            .u16_array(&self.capture_formats)
            .u16_array(&self.image_formats)
            .string(&self.manufacturer)
            .string(&self.model)
            .string(&self.device_version)
            .string(&self.serial_number);
        w.finish()
    }

    pub fn supports_operation(&self, code: u16) -> bool {
        self.operations_supported.contains(&code)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StorageInfo {
    pub storage_type: u16,
    pub filesystem_type: u16,
    pub access_capability: u16,
    pub max_capacity: u64,
    pub free_space_bytes: u64,
    pub free_space_images: u32,
    pub description: String,
    pub volume_label: String,
}

impl StorageInfo {
    pub fn decode(buf: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(buf);
        Ok(Self {
            storage_type: r.u16()?,
            filesystem_type: r.u16()?,
            access_capability: r.u16()?,
            max_capacity: r.u64()?,
            free_space_bytes: r.u64()?,
            free_space_images: r.u32()?,
            description: r.string()?,
            volume_label: r.string()?,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u16(self.storage_type)
            .u16(self.filesystem_type)
            .u16(self.access_capability)
            .u64(self.max_capacity)
            .u64(self.free_space_bytes)
            .u32(self.free_space_images)
            .string(&self.description)
            .string(&self.volume_label);
        w.finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ObjectInfo {
    pub storage_id: u32,
    pub object_format: u16,
    pub protection_status: u16,
    pub compressed_size: u32,
    pub thumb_format: u16,
    pub thumb_compressed_size: u32,
    pub thumb_pix_width: u32,
    pub thumb_pix_height: u32,
    pub image_pix_width: u32,
    pub image_pix_height: u32,
    pub image_bit_depth: u32,
    pub parent_object: u32,
    pub association_type: u16,
    pub association_desc: u32,
    pub sequence_number: u32,
    pub filename: String,
    /// ISO 8601 basic form, e.g. `20261017T154500`.
    pub capture_date: String,
    pub modification_date: String,
    pub keywords: String,
}

impl ObjectInfo {
    pub fn decode(buf: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(buf);
        Ok(Self {
            storage_id: r.u32()?,
            object_format: r.u16()?,
            protection_status: r.u16()?,
            compressed_size: r.u32()?,
            thumb_format: r.u16()?,
            thumb_compressed_size: r.u32()?,
            thumb_pix_width: r.u32()?,
            thumb_pix_height: r.u32()?,
            image_pix_width: r.u32()?,
            image_pix_height: r.u32()?,
            image_bit_depth: r.u32()?,
            parent_object: r.u32()?,
            association_type: r.u16()?,
            association_desc: r.u32()?,
            sequence_number: r.u32()?,
            filename: r.string()?,
            capture_date: r.string()?,
            modification_date: r.string()?,
            keywords: r.string()?,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u32(self.storage_id)
            .u16(self.object_format)
            .u16(self.protection_status)
            .u32(self.compressed_size)
            .u16(self.thumb_format)
            .u32(self.thumb_compressed_size)
            .u32(self.thumb_pix_width)
            .u32(self.thumb_pix_height)
            .u32(self.image_pix_width)
            .u32(self.image_pix_height)
            .u32(self.image_bit_depth)
            .u32(self.parent_object)
            .u16(self.association_type)
            .u32(self.association_desc)
            .u32(self.sequence_number)
            .string(&self.filename)
            .string(&self.capture_date)
            .string(&self.modification_date)
            .string(&self.keywords);
        w.finish()
    }

    pub fn is_folder(&self) -> bool {
        self.object_format == crate::codes::object_formats::ASSOCIATION
    }
}

/// PTP data type codes (ISO 15740 §5.3, table 3).
pub mod datatype {
    pub const INT8: u16 = 0x0001;
    pub const UINT8: u16 = 0x0002;
    pub const INT16: u16 = 0x0003;
    pub const UINT16: u16 = 0x0004;
    pub const INT32: u16 = 0x0005;
    pub const UINT32: u16 = 0x0006;
    pub const INT64: u16 = 0x0007;
    pub const UINT64: u16 = 0x0008;
    pub const INT128: u16 = 0x0009;
    pub const UINT128: u16 = 0x000A;
    pub const ARRAY_FLAG: u16 = 0x4000;
    pub const STR: u16 = 0xFFFF;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropValue {
    Int(i128),
    UInt(u128),
    Array(Vec<PropValue>),
    Str(String),
}

impl std::fmt::Display for PropValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Int(v) => write!(f, "{v}"),
            Self::UInt(v) => write!(f, "{v} (0x{v:X})"),
            Self::Str(s) => write!(f, "{s:?}"),
            Self::Array(items) => {
                write!(f, "[")?;
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{v}")?;
                }
                write!(f, "]")
            }
        }
    }
}

impl PropValue {
    pub fn decode(r: &mut Reader<'_>, dtype: u16) -> Result<Self, DecodeError> {
        use datatype::*;
        Ok(match dtype {
            INT8 => Self::Int(r.u8()? as i8 as i128),
            UINT8 => Self::UInt(r.u8()? as u128),
            INT16 => Self::Int(r.u16()? as i16 as i128),
            UINT16 => Self::UInt(r.u16()? as u128),
            INT32 => Self::Int(r.u32()? as i32 as i128),
            UINT32 => Self::UInt(r.u32()? as u128),
            INT64 => Self::Int(r.u64()? as i64 as i128),
            UINT64 => Self::UInt(r.u64()? as u128),
            INT128 => Self::Int(r.u128()? as i128),
            UINT128 => Self::UInt(r.u128()?),
            STR => Self::Str(r.string()?),
            t if t & ARRAY_FLAG != 0 && (t & !ARRAY_FLAG) <= UINT128 => {
                let n = r.u32()? as usize;
                if n > r.remaining().len() {
                    return Err(DecodeError::Truncated {
                        offset: r.position(),
                        needed: n,
                        have: r.remaining().len(),
                    });
                }
                Self::Array(
                    (0..n)
                        .map(|_| Self::decode(r, t & !ARRAY_FLAG))
                        .collect::<Result<_, _>>()?,
                )
            }
            other => {
                return Err(DecodeError::Invalid {
                    what: "data type",
                    detail: format!("0x{other:04X}"),
                });
            }
        })
    }

    pub fn encode(&self, w: &mut Writer, dtype: u16) {
        use datatype::*;
        let int = |v: &Self| match v {
            Self::Int(i) => *i as u128,
            Self::UInt(u) => *u,
            _ => 0,
        };
        match dtype {
            INT8 | UINT8 => {
                w.u8(int(self) as u8);
            }
            INT16 | UINT16 => {
                w.u16(int(self) as u16);
            }
            INT32 | UINT32 => {
                w.u32(int(self) as u32);
            }
            INT64 | UINT64 => {
                w.u64(int(self) as u64);
            }
            INT128 | UINT128 => {
                w.bytes(&int(self).to_le_bytes());
            }
            STR => {
                if let Self::Str(s) = self {
                    w.string(s);
                } else {
                    w.u8(0);
                }
            }
            t => {
                let items = match self {
                    Self::Array(items) => items.as_slice(),
                    _ => &[],
                };
                w.u32(items.len() as u32);
                for item in items {
                    item.encode(w, t & !ARRAY_FLAG);
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropForm {
    None,
    Range {
        min: PropValue,
        max: PropValue,
        step: PropValue,
    },
    Enum(Vec<PropValue>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevicePropDesc {
    pub code: u16,
    pub datatype: u16,
    pub writable: bool,
    pub default: PropValue,
    pub current: PropValue,
    pub form: PropForm,
}

impl DevicePropDesc {
    pub fn decode(buf: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(buf);
        let code = r.u16()?;
        let datatype = r.u16()?;
        let writable = r.u8()? == 1;
        let default = PropValue::decode(&mut r, datatype)?;
        let current = PropValue::decode(&mut r, datatype)?;
        // Some devices omit the form flag entirely; treat that as "no form".
        let form = match r.remaining().first().copied() {
            None | Some(0) => PropForm::None,
            Some(1) => {
                r.u8()?;
                PropForm::Range {
                    min: PropValue::decode(&mut r, datatype)?,
                    max: PropValue::decode(&mut r, datatype)?,
                    step: PropValue::decode(&mut r, datatype)?,
                }
            }
            Some(2) => {
                r.u8()?;
                let n = r.u16()?;
                PropForm::Enum(
                    (0..n)
                        .map(|_| PropValue::decode(&mut r, datatype))
                        .collect::<Result<_, _>>()?,
                )
            }
            Some(other) => {
                return Err(DecodeError::Invalid {
                    what: "form flag",
                    detail: format!("{other}"),
                });
            }
        };
        Ok(Self {
            code,
            datatype,
            writable,
            default,
            current,
            form,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u16(self.code).u16(self.datatype).u8(self.writable as u8);
        self.default.encode(&mut w, self.datatype);
        self.current.encode(&mut w, self.datatype);
        match &self.form {
            PropForm::None => {
                w.u8(0);
            }
            PropForm::Range { min, max, step } => {
                w.u8(1);
                for v in [min, max, step] {
                    v.encode(&mut w, self.datatype);
                }
            }
            PropForm::Enum(values) => {
                w.u8(2).u16(values.len() as u16);
                for v in values {
                    v.encode(&mut w, self.datatype);
                }
            }
        }
        w.finish()
    }
}

/// Fujifilm event list (property 0xD212): u16 count, then (u16 property, u32 value)
/// pairs. Over Wi-Fi the camera reports its state and object count this way
/// (libfuji hint; read on an X-T200, spec/wifi.md).
pub fn decode_fuji_events(b: &[u8]) -> Vec<(u16, u32)> {
    let Some(n) = b
        .get(..2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]) as usize)
    else {
        return vec![];
    };
    b[2..]
        .as_chunks::<6>()
        .0
        .iter()
        .take(n)
        .map(|c| {
            (
                u16::from_le_bytes([c[0], c[1]]),
                u32::from_le_bytes([c[2], c[3], c[4], c[5]]),
            )
        })
        .collect()
}

/// Fujifilm's list of remote controls (operation 0x902B): u32 count, then for each
/// entry a u32 byte length (including itself) and a standard DevicePropDesc.
/// Observed from the official app (spec/wifi.md, cap-wifi-20261020-app).
pub fn decode_fuji_prop_desc_list(b: &[u8]) -> Result<Vec<DevicePropDesc>, DecodeError> {
    let mut r = Reader::new(b);
    let n = r.u32()? as usize;
    let mut out = Vec::with_capacity(n.min(64));
    for _ in 0..n {
        let at = r.position();
        let len = r.u32()? as usize;
        if len < 4 + 8 {
            return Err(DecodeError::Invalid {
                what: "0x902B entry length",
                detail: format!("{len} at offset {at}"),
            });
        }
        out.push(DevicePropDesc::decode(r.bytes(len - 4)?)?);
    }
    Ok(out)
}

/// MTP ObjectPropList (GetObjectPropList, 0x9805): u32 count, then (u32 handle,
/// u16 property, u16 data type, value) elements. One request can describe every
/// object on the card, where GetObjectInfo needs one request per object.
pub fn decode_object_prop_list(b: &[u8]) -> Result<Vec<(u32, u16, PropValue)>, DecodeError> {
    let mut r = Reader::new(b);
    let n = r.u32()? as usize;
    // Each element takes at least 9 bytes; reject counts the data cannot hold.
    if n > r.remaining().len() / 9 {
        return Err(DecodeError::Invalid {
            what: "ObjectPropList count",
            detail: format!("{n} elements in {} bytes", b.len()),
        });
    }
    (0..n)
        .map(|_| {
            let handle = r.u32()?;
            let property = r.u16()?;
            let dtype = r.u16()?;
            Ok((handle, property, PropValue::decode(&mut r, dtype)?))
        })
        .collect()
}

/// Parse a PTP DateTime string (`YYYYMMDDThhmmss[.s][Z|±hhmm]`) into its fields.
pub fn parse_ptp_datetime(s: &str) -> Option<(u16, u8, u8, u8, u8, u8)> {
    let b = s.as_bytes();
    if b.len() < 15 || b[8] != b'T' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| {
        let part = s.get(r)?;
        // Digits only: `parse` would also take a sign.
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse::<u16>().ok())?
    };
    let t = (
        num(0..4)?,
        num(4..6)? as u8,
        num(6..8)? as u8,
        num(9..11)? as u8,
        num(11..13)? as u8,
        num(13..15)? as u8,
    );
    // A camera whose clock was never set can send zeros; such a date is no date.
    let valid =
        (1..=12).contains(&t.1) && (1..=31).contains(&t.2) && t.3 < 24 && t.4 < 60 && t.5 < 61;
    valid.then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::{object_formats, operations, properties};

    #[test]
    fn fuji_prop_desc_list() {
        let descs = [
            DevicePropDesc {
                code: properties::EXPOSURE_BIAS_COMPENSATION,
                datatype: datatype::UINT16,
                writable: true,
                default: PropValue::UInt(0),
                current: PropValue::UInt(1000),
                form: PropForm::Enum(vec![PropValue::UInt(0), PropValue::UInt(1000)]),
            },
            DevicePropDesc {
                code: properties::FUJI_MOVIE_MODE,
                datatype: datatype::UINT8,
                writable: true,
                default: PropValue::UInt(0),
                current: PropValue::UInt(0),
                form: PropForm::Range {
                    min: PropValue::UInt(0),
                    max: PropValue::UInt(1),
                    step: PropValue::UInt(1),
                },
            },
        ];
        let mut w = Writer::new();
        w.u32(descs.len() as u32);
        for d in &descs {
            let b = d.encode();
            w.u32(4 + b.len() as u32).bytes(&b);
        }
        assert_eq!(decode_fuji_prop_desc_list(&w.finish()).unwrap(), descs);
        assert!(decode_fuji_prop_desc_list(&[1, 0, 0, 0, 2, 0, 0, 0]).is_err());
    }

    #[test]
    fn object_prop_list() {
        let mut w = Writer::new();
        w.u32(2);
        w.u32(1)
            .u16(0xDC07)
            .u16(datatype::STR)
            .string("DSCF0001.JPG");
        w.u32(1).u16(0xDC04).u16(datatype::UINT64).u64(5_000_000);
        let items = decode_object_prop_list(&w.finish()).unwrap();
        assert_eq!(
            items,
            vec![
                (1, 0xDC07, PropValue::Str("DSCF0001.JPG".into())),
                (1, 0xDC04, PropValue::UInt(5_000_000)),
            ]
        );
        assert!(decode_object_prop_list(&[0xFF, 0xFF, 0, 0]).is_err());
    }

    #[test]
    fn device_info_round_trip() {
        let info = DeviceInfo {
            standard_version: 100,
            vendor_extension_id: 0x0000_000E,
            vendor_extension_version: 100,
            vendor_extension_desc: "fujifilm.co.jp: 1.0;".into(),
            functional_mode: 0,
            operations_supported: vec![operations::GET_DEVICE_INFO, operations::GET_OBJECT],
            events_supported: vec![0x4002],
            device_properties_supported: vec![properties::BATTERY_LEVEL],
            capture_formats: vec![],
            image_formats: vec![object_formats::EXIF_JPEG],
            manufacturer: "FUJIFILM".into(),
            model: "X-T200".into(),
            device_version: "1.16".into(),
            serial_number: "0123456789".into(),
        };
        let bytes = info.encode();
        assert_eq!(DeviceInfo::decode(&bytes).unwrap(), info);
        assert!(info.supports_operation(operations::GET_OBJECT));
    }

    #[test]
    fn object_info_round_trip() {
        let info = ObjectInfo {
            storage_id: 0x1000_0001,
            object_format: object_formats::EXIF_JPEG,
            compressed_size: 12_345_678,
            thumb_format: object_formats::EXIF_JPEG,
            thumb_compressed_size: 9000,
            thumb_pix_width: 160,
            thumb_pix_height: 120,
            image_pix_width: 6000,
            image_pix_height: 4000,
            image_bit_depth: 24,
            filename: "DSCF0001.JPG".into(),
            capture_date: "20261017T154500".into(),
            ..Default::default()
        };
        assert_eq!(ObjectInfo::decode(&info.encode()).unwrap(), info);
    }

    #[test]
    fn prop_desc_forms_round_trip() {
        let descs = [
            DevicePropDesc {
                code: properties::BATTERY_LEVEL,
                datatype: datatype::UINT8,
                writable: false,
                default: PropValue::UInt(0),
                current: PropValue::UInt(67),
                form: PropForm::Range {
                    min: PropValue::UInt(0),
                    max: PropValue::UInt(100),
                    step: PropValue::UInt(1),
                },
            },
            DevicePropDesc {
                code: properties::EXPOSURE_BIAS_COMPENSATION,
                datatype: datatype::INT16,
                writable: true,
                default: PropValue::Int(0),
                current: PropValue::Int(-333),
                form: PropForm::Enum(vec![
                    PropValue::Int(-333),
                    PropValue::Int(0),
                    PropValue::Int(333),
                ]),
            },
            DevicePropDesc {
                code: properties::ARTIST,
                datatype: datatype::STR,
                writable: true,
                default: PropValue::Str(String::new()),
                current: PropValue::Str("Chris".into()),
                form: PropForm::None,
            },
            DevicePropDesc {
                code: 0xD001,
                datatype: datatype::ARRAY_FLAG | datatype::UINT16,
                writable: false,
                default: PropValue::Array(vec![]),
                current: PropValue::Array(vec![PropValue::UInt(1), PropValue::UInt(2)]),
                form: PropForm::None,
            },
        ];
        for d in descs {
            assert_eq!(DevicePropDesc::decode(&d.encode()).unwrap(), d);
        }
    }

    #[test]
    fn fuji_event_list() {
        // Shape of the X-T200's reply (cap-wifi-20261017-init).
        let raw = [
            0x06, 0x00, 0x00, 0xdf, 0x06, 0, 0, 0, 0x20, 0xd2, 0x23, 0x01, 0, 0, 0x22, 0xd2, 0x23,
            0x01, 0, 0, 0x2f, 0xd5, 0x01, 0, 0, 0, 0x00, 0xd4, 0x01, 0, 0, 0, 0x01, 0xd4, 0x23,
            0x01, 0, 0,
        ];
        let ev = decode_fuji_events(&raw);
        assert_eq!(ev.len(), 6);
        assert_eq!(ev[0], (0xDF00, 6));
        assert_eq!(ev[2], (0xD222, 291));
        assert!(decode_fuji_events(&[]).is_empty());
    }

    #[test]
    fn datetime() {
        assert_eq!(
            parse_ptp_datetime("20261017T154512.0"),
            Some((2026, 10, 17, 15, 45, 12))
        );
        assert_eq!(parse_ptp_datetime("bogus"), None);
        assert_eq!(parse_ptp_datetime("00000000T000000"), None);
        assert_eq!(parse_ptp_datetime("20261399T999999"), None);
        assert_eq!(parse_ptp_datetime("2026+017T154512"), None);
        assert_eq!(parse_ptp_datetime("2026101éT154512"), None);
    }
}
