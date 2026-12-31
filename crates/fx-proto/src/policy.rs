//! Safety blocklist from plan §10.1, enforced in code rather than by memory.

use crate::codec::Writer;
use crate::codes::{operations as op, properties as prop};
use crate::dataset::{DevicePropDesc, PropForm, PropValue};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Policy {
    /// Allow operations that change the SD card (DeleteObject, Fuji write opcodes).
    /// Only set this with a scratch card in the camera.
    pub scratch_card: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Blocked {
    #[error("property 0x{0:04X} is never written (ResetSetting)")]
    NeverWrite(u16),
    #[error("operation 0x{0:04X} changes the SD card; needs the scratch-card policy")]
    NeedsScratchCard(u16),
    #[error("unknown vendor operation 0x{0:04X} with a data-out phase")]
    UnknownVendorWrite(u16),
    #[error("vendor operation 0x{0:04X} is not on the list of identified ones")]
    UnknownVendorOp(u16),
    #[error("0x{1:X} is not a value the camera offered for property 0x{0:04X}")]
    RemoteValue(u16, u32),
    #[error("operation 0x{0:04X} is not allowed from this tool")]
    Forbidden(u16),
    #[error("BLE write to {0} is not allowed: {1}")]
    BleWrite(String, &'static str),
    #[error(
        "writing property 0x{0:04X} with this value is not allowed (only Fuji protocol negotiation values are)"
    )]
    PropWrite(u16),
}

/// PTP property writes allowed: only Fujifilm protocol-negotiation properties, with
/// the values libfuji uses (hint; spec/wifi.md). Camera settings are never written.
pub fn check_prop_write(property: u16, data: &[u8]) -> Result<(), Blocked> {
    let u16v = |d: &[u8]| (d.len() == 2).then(|| u16::from_le_bytes([d[0], d[1]]) as u32);
    let u32v = |d: &[u8]| (d.len() == 4).then(|| u32::from_le_bytes([d[0], d[1], d[2], d[3]]));
    let ok = match property {
        prop::FUJI_CAMERA_STATE => u16v(data) == Some(6),
        prop::FUJI_CLIENT_STATE => matches!(u16v(data), Some(2 | 5 | 11)),
        prop::FUJI_REMOTE_VERSION => u32v(data) == Some(0x2000C),
        prop::FUJI_REMOTE_GET_OBJECT_VERSION => u32v(data) == Some(5),
        prop::FUJI_COMPRESS_SMALL => matches!(u16v(data), Some(1 | 2)),
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(Blocked::PropWrite(property))
    }
}

/// BLE writes allowed to the camera: only characteristic/value shapes seen from the
/// official app in captures (plan §10.1; spec/ble.md). Everything else is refused.
pub fn check_ble_write(characteristic: u128, data: &[u8]) -> Result<(), Blocked> {
    use crate::ble::fuji_characteristics as ch;
    use crate::ble_payload as p;
    let deny = |why| {
        Err(Blocked::BleWrite(
            crate::ble::uuid_name(characteristic)
                .unwrap_or("unknown")
                .to_string(),
            why,
        ))
    };
    match characteristic {
        ch::FUJI_PAIRING_TOKEN if data.len() == 4 => Ok(()),
        ch::FUJI_PAIRING_CLIENT_NAME
            if (2..=p::CLIENT_NAME_MAX + 1).contains(&data.len())
                && data.last() == Some(&0)
                && data[..data.len() - 1]
                    .iter()
                    .all(|b| (0x20..0x7F).contains(b)) =>
        {
            Ok(())
        }
        ch::FUJI_PAIRING_EB41 if data == p::PAIRING_EB41_VALUE => Ok(()),
        ch::FUJI_TIME_SET if p::BleDateTime::decode(data).is_ok() && data.len() == 7 => Ok(()),
        ch::FUJI_GEOTAG_SET if p::GeoFix::decode(data).is_ok() => Ok(()),
        ch::FUJI_FUNCTION_REQUEST if p::WifiFunction::decode(data).is_some() => Ok(()),
        // Remote Release: the command marker or one of the three actions. Taking a
        // photo changes the card only as the camera's own shutter button does.
        ch::FUJI_SHUTTER_7FCF
            if data == p::SHUTTER_CMD || p::ShutterAction::decode(data).is_some() =>
        {
            Ok(())
        }
        ch::FUJI_PAIRING_TOKEN
        | ch::FUJI_PAIRING_CLIENT_NAME
        | ch::FUJI_PAIRING_EB41
        | ch::FUJI_TIME_SET
        | ch::FUJI_GEOTAG_SET
        | ch::FUJI_FUNCTION_REQUEST
        | ch::FUJI_SHUTTER_7FCF => deny("value not seen in a capture"),
        _ => deny("characteristic has no captured write"),
    }
}

/// Vendor operations seen from the official app and understood well enough to send
/// (spec/wifi.md): remote-mode focus, capture, movie and the control list, plus
/// MTP's object-property reads. Anything else from 0x9000 up is refused, e.g.
/// 0x902E, whose parameter is not understood yet.
const KNOWN_VENDOR_OPS: &[u16] = &[
    op::FUJI_START_MOVIE,
    op::FUJI_STOP_MOVIE,
    op::FUJI9022,
    op::FUJI_FOCUS_POINT,
    op::FUJI_RELEASE_FOCUS,
    op::FUJI_REMOTE_PROP_DESCS,
    op::GET_OBJECT_PROPS_SUPPORTED,
    op::GET_OBJECT_PROP_DESC,
    op::GET_OBJECT_PROP_VALUE,
    op::GET_OBJECT_PROP_LIST,
];

/// Camera settings that may be written in remote mode (docs/history/remote-control-plan.md,
/// phase 3): ISO, white balance and film simulation. Exposure compensation is not
/// here: the camera refuses direct writes (IncompleteTransfer) and the official app
/// steps it with 0x902E instead, which is not understood yet (spec/wifi.md).
pub const REMOTE_SETTINGS: &[u16] = &[
    prop::FUJI_ISO,
    prop::WHITE_BALANCE,
    prop::FUJI_FILM_SIMULATION,
];

/// The remote-settings tier. Built from the camera's own control list (0x902B) when
/// remote mode starts and refreshed with it, it allows a write to a
/// [`REMOTE_SETTINGS`] property only if the bytes are exactly one of the values the
/// camera offered for it, encoded with the type it declared. The camera's current
/// mode therefore decides what is possible; nothing else is opened up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteSettings {
    /// (property, data type, encoded allowed values)
    allowed: Vec<(u16, u16, Vec<Vec<u8>>)>,
}

impl RemoteSettings {
    pub fn from_descs(descs: &[DevicePropDesc]) -> Self {
        let allowed = descs
            .iter()
            .filter(|d| d.writable && REMOTE_SETTINGS.contains(&d.code))
            .filter_map(|d| match &d.form {
                PropForm::Enum(values) => Some((
                    d.code,
                    d.datatype,
                    values.iter().map(|v| encode(v, d.datatype)).collect(),
                )),
                // Ranges are not offered for these properties; don't guess within one.
                _ => None,
            })
            .collect();
        Self { allowed }
    }

    pub fn allows(&self, property: u16, data: &[u8]) -> bool {
        self.allowed
            .iter()
            .any(|(code, _, values)| *code == property && values.iter().any(|v| v == data))
    }

    /// `value` encoded as the camera declared `property`, if the camera offered it.
    pub fn encode(&self, property: u16, value: u32) -> Option<Vec<u8>> {
        let (_, dtype, values) = self.allowed.iter().find(|(c, ..)| *c == property)?;
        let data = encode(&PropValue::UInt(value as u128), *dtype);
        values.contains(&data).then_some(data)
    }
}

fn encode(v: &PropValue, dtype: u16) -> Vec<u8> {
    let mut w = Writer::new();
    v.encode(&mut w, dtype);
    w.finish()
}

impl Policy {
    /// [`Policy::check`], but a write the remote-settings tier allows passes first.
    pub fn check_with(
        &self,
        code: u16,
        first_param: Option<u32>,
        data_out: Option<&[u8]>,
        remote: Option<&RemoteSettings>,
    ) -> Result<(), Blocked> {
        if code == op::SET_DEVICE_PROP_VALUE
            && let (Some(r), Some(p), Some(data)) = (remote, first_param, data_out)
            && r.allows(p as u16, data)
        {
            return Ok(());
        }
        self.check(code, first_param, data_out)
    }

    /// Check an operation before it is sent. `first_param` is the first command
    /// parameter (the property code for SetDevicePropValue); `data_out` is the
    /// outgoing data phase, if any.
    pub fn check(
        &self,
        code: u16,
        first_param: Option<u32>,
        data_out: Option<&[u8]>,
    ) -> Result<(), Blocked> {
        let has_data_out = data_out.is_some();
        match code {
            op::SET_DEVICE_PROP_VALUE | op::RESET_DEVICE_PROP_VALUE
                if first_param == Some(prop::FUJI_RESET_SETTING as u32) =>
            {
                Err(Blocked::NeverWrite(prop::FUJI_RESET_SETTING))
            }
            op::SET_DEVICE_PROP_VALUE => {
                let property = first_param.unwrap_or(0) as u16;
                check_prop_write(property, data_out.unwrap_or(&[]))
            }
            op::RESET_DEVICE_PROP_VALUE => Err(Blocked::Forbidden(code)),
            op::FORMAT_STORE | op::RESET_DEVICE => Err(Blocked::Forbidden(code)),
            op::DELETE_OBJECT
            | op::SEND_OBJECT_INFO
            | op::SEND_OBJECT
            | op::FUJI_VENDOR900_C
            | op::FUJI_VENDOR900_D
            | op::FUJI_VENDOR901_D
                if !self.scratch_card =>
            {
                Err(Blocked::NeedsScratchCard(code))
            }
            c if c >= 0x9000
                && has_data_out
                && !matches!(
                    c,
                    op::FUJI_VENDOR900_C | op::FUJI_VENDOR900_D | op::FUJI_VENDOR901_D
                ) =>
            {
                Err(Blocked::UnknownVendorWrite(c))
            }
            c if c >= 0x9000
                && !KNOWN_VENDOR_OPS.contains(&c)
                && !matches!(
                    c,
                    op::FUJI_VENDOR900_C | op::FUJI_VENDOR900_D | op::FUJI_VENDOR901_D
                ) =>
            {
                Err(Blocked::UnknownVendorOp(c))
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enum_desc(code: u16, datatype: u16, values: &[u128]) -> DevicePropDesc {
        DevicePropDesc {
            code,
            datatype,
            writable: true,
            default: PropValue::UInt(values[0]),
            current: PropValue::UInt(values[0]),
            form: PropForm::Enum(values.iter().map(|v| PropValue::UInt(*v)).collect()),
        }
    }

    #[test]
    fn remote_settings_tier() {
        use crate::dataset::datatype::{UINT16, UINT32};
        let r = RemoteSettings::from_descs(&[
            // As the X-T200 lists them (0x902B, cap-wifi-20261020-app).
            enum_desc(prop::WHITE_BALANCE, UINT16, &[2, 4, 0x8006]),
            // Offered by the camera, but direct writes are refused: not in the tier.
            enum_desc(
                prop::EXPOSURE_BIAS_COMPENSATION,
                UINT16,
                &[0xFEB3, 0, 0x14D],
            ),
            enum_desc(prop::FUJI_ISO, UINT32, &[0x8000_0C80, 0x320]),
            // Writable and listed, but not one of the settings: stays refused.
            enum_desc(prop::CAPTURE_DELAY, UINT16, &[0, 2, 4]),
        ]);
        let p = Policy::default();
        let set = |prop: u16, data: &[u8], r: Option<&RemoteSettings>| {
            p.check_with(op::SET_DEVICE_PROP_VALUE, Some(prop as u32), Some(data), r)
        };
        assert_eq!(
            r.encode(prop::WHITE_BALANCE, 0x8006),
            Some(vec![0x06, 0x80])
        );
        assert_eq!(r.encode(prop::EXPOSURE_BIAS_COMPENSATION, 0xFEB3), None);
        assert_eq!(r.encode(prop::FUJI_ISO, 0x320), Some(vec![0x20, 3, 0, 0]));
        assert_eq!(r.encode(prop::FUJI_ISO, 0x321), None); // not offered
        assert_eq!(r.encode(prop::CAPTURE_DELAY, 2), None);
        assert!(set(prop::FUJI_ISO, &[0x20, 3, 0, 0], Some(&r)).is_ok());
        // Without the tier, or with a value the camera did not offer: refused.
        assert!(set(prop::FUJI_ISO, &[0x20, 3, 0, 0], None).is_err());
        assert!(set(prop::FUJI_ISO, &[0x21, 3, 0, 0], Some(&r)).is_err());
        assert!(set(prop::FUJI_ISO, &[0x20, 3], Some(&r)).is_err());
        assert!(set(prop::CAPTURE_DELAY, &[2, 0], Some(&r)).is_err());
        // The tier never opens up anything else.
        assert!(set(prop::FUJI_RESET_SETTING, &[0, 0], Some(&r)).is_err());
        assert!(
            p.check_with(op::FORMAT_STORE, None, None, Some(&r))
                .is_err()
        );
    }

    #[test]
    fn vendor_ops_must_be_identified() {
        let p = Policy::default();
        for code in [
            op::FUJI_FOCUS_POINT,
            op::FUJI_RELEASE_FOCUS,
            op::FUJI_REMOTE_PROP_DESCS,
        ] {
            assert_eq!(p.check(code, Some(0x1009_0505), None), Ok(()));
        }
        assert_eq!(p.check(op::INITIATE_CAPTURE, Some(0), None), Ok(()));
        assert_eq!(
            p.check(op::FUJI_STEP902_E, Some(0), None),
            Err(Blocked::UnknownVendorOp(op::FUJI_STEP902_E))
        );
        assert_eq!(
            p.check(0x9040, None, None),
            Err(Blocked::UnknownVendorOp(0x9040))
        );
        // The SD-card writes keep their own, stricter rule.
        assert_eq!(
            p.check(op::FUJI_VENDOR900_C, None, None),
            Err(Blocked::NeedsScratchCard(op::FUJI_VENDOR900_C))
        );
    }

    #[test]
    fn prop_write_allowlist() {
        let p = Policy::default();
        let w =
            |prop: u16, d: &[u8]| p.check(op::SET_DEVICE_PROP_VALUE, Some(prop as u32), Some(d));
        assert!(w(prop::FUJI_CLIENT_STATE, &2u16.to_le_bytes()).is_ok());
        assert!(w(prop::FUJI_CLIENT_STATE, &11u16.to_le_bytes()).is_ok());
        assert!(
            w(prop::FUJI_CLIENT_STATE, &7u16.to_le_bytes()).is_err(),
            "7 = 'client error'"
        );
        assert!(
            w(prop::FUJI_CLIENT_STATE, &2u32.to_le_bytes()).is_err(),
            "wrong width"
        );
        assert!(w(prop::FUJI_CAMERA_STATE, &6u16.to_le_bytes()).is_ok());
        assert!(w(prop::FUJI_REMOTE_VERSION, &0x2000Cu32.to_le_bytes()).is_ok());
        assert!(w(prop::FUJI_REMOTE_VERSION, &0x20009u32.to_le_bytes()).is_err());
        assert!(w(prop::FUJI_REMOTE_GET_OBJECT_VERSION, &5u32.to_le_bytes()).is_ok());
        assert!(w(prop::FUJI_COMPRESS_SMALL, &1u16.to_le_bytes()).is_ok());
        assert!(w(prop::FUJI_COMPRESS_SMALL, &3u16.to_le_bytes()).is_err());
        // Camera settings are never written, scratch card or not.
        assert!(w(prop::EXPOSURE_BIAS_COMPENSATION, &0u16.to_le_bytes()).is_err());
        assert!(
            Policy { scratch_card: true }
                .check(op::RESET_DEVICE_PROP_VALUE, Some(0x5010), None)
                .is_err()
        );
    }

    #[test]
    fn ble_allowlist() {
        use crate::ble::fuji_characteristics as ch;
        use crate::ble_payload::*;
        assert!(check_ble_write(ch::FUJI_PAIRING_TOKEN, &[1, 2, 3, 4]).is_ok());
        assert!(check_ble_write(ch::FUJI_PAIRING_TOKEN, &[1, 2, 3]).is_err());
        assert!(check_ble_write(ch::FUJI_PAIRING_CLIENT_NAME, &client_name("laptop")).is_ok());
        assert!(check_ble_write(ch::FUJI_PAIRING_CLIENT_NAME, b"no-nul").is_err());
        assert!(check_ble_write(ch::FUJI_PAIRING_EB41, &[2, 0]).is_ok());
        assert!(check_ble_write(ch::FUJI_PAIRING_EB41, &[3, 0]).is_err());
        let t = BleDateTime {
            year: 2026,
            month: 10,
            day: 17,
            hour: 20,
            minute: 40,
            second: 26,
        };
        assert!(check_ble_write(ch::FUJI_TIME_SET, &t.encode()).is_ok());
        assert!(check_ble_write(ch::FUJI_TIME_SET, &[0xea, 0x07, 13, 1, 0, 0, 0]).is_err());
        assert!(
            check_ble_write(
                ch::FUJI_GEOTAG_SET,
                &GeoFix::new(1.0, 2.0, 3, t).unwrap().encode()
            )
            .is_ok()
        );
        assert!(check_ble_write(ch::FUJI_FUNCTION_REQUEST, &[4, 0]).is_ok());
        assert!(check_ble_write(ch::FUJI_FUNCTION_REQUEST, &[5, 0]).is_err());
        // Remote Release: the marker and the three actions only.
        for ok in [[1, 0], [0, 0], [2, 0], [3, 0]] {
            assert!(check_ble_write(ch::FUJI_SHUTTER_7FCF, &ok).is_ok());
        }
        assert!(check_ble_write(ch::FUJI_SHUTTER_7FCF, &[4, 0]).is_err());
        assert!(check_ble_write(ch::FUJI_SHUTTER_7FCF, &[2]).is_err());
        // Captured but not understood: never written.
        assert!(check_ble_write(ch::FUJI_PAIRING_A80B, &[0]).is_err());
        assert!(check_ble_write(crate::ble::sig_characteristics::DEVICE_NAME, b"x\0").is_err());
    }

    #[test]
    fn blocklist() {
        let safe = Policy::default();
        let scratch = Policy { scratch_card: true };
        assert!(safe.check(op::GET_OBJECT, Some(1), None).is_ok());
        assert_eq!(
            safe.check(op::DELETE_OBJECT, Some(1), None),
            Err(Blocked::NeedsScratchCard(op::DELETE_OBJECT))
        );
        assert!(scratch.check(op::DELETE_OBJECT, Some(1), None).is_ok());
        assert!(
            scratch
                .check(op::SET_DEVICE_PROP_VALUE, Some(0xD17F), Some(&[0, 0]))
                .is_err()
        );
        assert!(
            scratch
                .check(op::SET_DEVICE_PROP_VALUE, Some(0x5010), Some(&[0, 0]))
                .is_err()
        );
        assert!(scratch.check(op::FORMAT_STORE, None, None).is_err());
        assert!(scratch.check(0x9123, None, Some(&[0])).is_err());
        // Unidentified vendor operations are refused even without a data phase.
        assert!(safe.check(0x9123, None, None).is_err());
        assert!(safe.check(op::FUJI_VENDOR900_C, None, Some(&[0])).is_err());
        assert!(
            scratch
                .check(op::FUJI_VENDOR900_C, None, Some(&[0]))
                .is_ok()
        );
    }
}
