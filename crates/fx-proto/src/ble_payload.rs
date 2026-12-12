//! X-T200 Bluetooth LE payloads, as captured from FUJIFILM Camera Remote
//! (spec/ble.md, captures cap-ble-20261017-app / -functions / -import).
//!
//! Only layouts seen in those captures live here. Each type encodes exactly what
//! the official app sent, so the camera sees nothing new.

use crate::codec::DecodeError;

/// Manufacturer-data type byte while the camera is in PAIRING REGISTRATION.
pub const ADVERT_TYPE_PAIRING: u8 = 0x02;

/// The 4-byte pairing token. It is printed only as `TokenHex` on request, never in Debug.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PairingToken(pub [u8; 4]);

impl std::fmt::Debug for PairingToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairingToken(..)")
    }
}

impl PairingToken {
    /// Token from FUJIFILM manufacturer data *after* the company ID, as BlueZ
    /// reports it: `02 TT TT TT TT`. Returns `None` outside pairing registration.
    pub fn from_advert(payload: &[u8]) -> Option<Self> {
        match payload {
            [ADVERT_TYPE_PAIRING, a, b, c, d] => Some(Self([*a, *b, *c, *d])),
            _ => None,
        }
    }

    pub fn to_hex(self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.len() != 8 {
            return None;
        }
        let mut out = [0u8; 4];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
        }
        Some(Self(out))
    }
}

/// Longest client name seen from the app (26 characters + NUL).
pub const CLIENT_NAME_MAX: usize = 26;

/// `FujiPairingClientName`: ASCII, NUL-terminated. Non-ASCII characters become `-`,
/// and the name is cut to [`CLIENT_NAME_MAX`].
pub fn client_name(name: &str) -> Vec<u8> {
    let mut out: Vec<u8> = name
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c as u8
            } else {
                b'-'
            }
        })
        .take(CLIENT_NAME_MAX)
        .collect();
    if out.is_empty() {
        out.extend_from_slice(b"fxctl");
    }
    out.push(0);
    out
}

/// Value written to `FujiPairing_eb41` right after the client name (meaning unknown;
/// the app always sent this).
pub const PAIRING_EB41_VALUE: [u8; 2] = [0x02, 0x00];

/// 7-byte date-time used by `FujiTimeSet` (local time) and inside `FujiGeotagSet` (UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BleDateTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl BleDateTime {
    pub fn encode(&self) -> [u8; 7] {
        let y = self.year.to_le_bytes();
        [
            y[0],
            y[1],
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second,
        ]
    }

    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        let b: &[u8; 7] =
            b.get(..7)
                .and_then(|s| s.try_into().ok())
                .ok_or(DecodeError::Truncated {
                    offset: 0,
                    needed: 7,
                    have: b.len(),
                })?;
        let dt = Self {
            year: u16::from_le_bytes([b[0], b[1]]),
            month: b[2],
            day: b[3],
            hour: b[4],
            minute: b[5],
            second: b[6],
        };
        dt.validate()?;
        Ok(dt)
    }

    pub fn validate(&self) -> Result<(), DecodeError> {
        let ok = (1..=12).contains(&self.month)
            && (1..=31).contains(&self.day)
            && self.hour < 24
            && self.minute < 60
            && self.second < 61;
        if ok {
            Ok(())
        } else {
            Err(DecodeError::Invalid {
                what: "date-time",
                detail: format!("{self:?}"),
            })
        }
    }

    /// UTC calendar time for a Unix timestamp (proleptic Gregorian).
    pub fn from_unix_utc(secs: i64) -> Self {
        let days = secs.div_euclid(86_400);
        let rem = secs.rem_euclid(86_400);
        // Howard Hinnant's civil_from_days.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
        let year = (yoe + era * 400 + i64::from(month <= 2)) as u16;
        Self {
            year,
            month,
            day,
            hour: (rem / 3600) as u8,
            minute: (rem % 3600 / 60) as u8,
            second: (rem % 60) as u8,
        }
    }
}

/// `FujiGeotagSet` payload (23 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeoFix {
    /// Degrees × 10⁷.
    pub lat_e7: i32,
    /// Degrees × 10⁷.
    pub lon_e7: i32,
    pub altitude_m: i32,
    /// Unknown; the app sent 1 and 0 (spec/ble.md). We send 0.
    pub unknown: u32,
    /// When the fix was taken, UTC.
    pub time_utc: BleDateTime,
}

impl GeoFix {
    pub fn new(lat: f64, lon: f64, altitude_m: i32, time_utc: BleDateTime) -> Option<Self> {
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
            return None;
        }
        Some(Self {
            lat_e7: (lat * 1e7).round() as i32,
            lon_e7: (lon * 1e7).round() as i32,
            altitude_m,
            unknown: 0,
            time_utc,
        })
    }

    pub fn encode(&self) -> [u8; 23] {
        let mut out = [0u8; 23];
        out[0..4].copy_from_slice(&self.lat_e7.to_le_bytes());
        out[4..8].copy_from_slice(&self.lon_e7.to_le_bytes());
        out[8..12].copy_from_slice(&self.altitude_m.to_le_bytes());
        out[12..16].copy_from_slice(&self.unknown.to_le_bytes());
        out[16..23].copy_from_slice(&self.time_utc.encode());
        out
    }

    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        if b.len() != 23 {
            return Err(DecodeError::Invalid {
                what: "geotag length",
                detail: b.len().to_string(),
            });
        }
        let i32_at = |i: usize| i32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        Ok(Self {
            lat_e7: i32_at(0),
            lon_e7: i32_at(4),
            altitude_m: i32_at(8),
            unknown: u32::from_le_bytes(b[12..16].try_into().unwrap()),
            time_utc: BleDateTime::decode(&b[16..])?,
        })
    }
}

/// Codes for `FujiFunctionRequest`: which Wi-Fi function the camera should start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiFunction {
    /// "Live view shooting" (confirmed, cap-ble-20261017-functions).
    LiveView,
    /// "Import images selected on app" (confirmed, cap-ble-20261017-import).
    ImportSelectedOnApp,
}

impl WifiFunction {
    pub fn encode(self) -> [u8; 2] {
        match self {
            Self::LiveView => [0x04, 0x00],
            Self::ImportSelectedOnApp => [0x03, 0x00],
        }
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        match b {
            [0x04, 0x00] => Some(Self::LiveView),
            [0x03, 0x00] => Some(Self::ImportSelectedOnApp),
            _ => None,
        }
    }
}

/// "Remote Release" on `FujiShutter_7fcf`: every action is two writes, [`SHUTTER_CMD`]
/// then the action (cap-ble-20261017-app shows `01 00`, `00 00` for a release;
/// furble, MIT, uses the same values for press and focus on Fujifilm cameras).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShutterAction {
    /// Let go of the shutter (after a press or a half-press).
    Release,
    /// Press it fully: take a photo (held: keeps shooting in a burst mode).
    Press,
    /// Half-press: focus.
    Focus,
}

/// Written before every [`ShutterAction`].
pub const SHUTTER_CMD: [u8; 2] = [0x01, 0x00];

impl ShutterAction {
    pub fn encode(self) -> [u8; 2] {
        match self {
            Self::Release => [0x00, 0x00],
            Self::Press => [0x02, 0x00],
            Self::Focus => [0x03, 0x00],
        }
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        match b {
            [0x00, 0x00] => Some(Self::Release),
            [0x02, 0x00] => Some(Self::Press),
            [0x03, 0x00] => Some(Self::Focus),
            _ => None,
        }
    }
}

/// `FujiFunctionStatus` value meaning the requested Wi-Fi function is ready.
pub const FUNCTION_READY: [u8; 2] = [0x01, 0x00];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_from_advert_and_hex() {
        let t = PairingToken::from_advert(&[0x02, 0x11, 0x22, 0x33, 0x44]).unwrap();
        assert_eq!(t.0, [0x11, 0x22, 0x33, 0x44]);
        assert_eq!(PairingToken::from_hex(&t.to_hex()), Some(t));
        assert_eq!(
            format!("{t:?}"),
            "PairingToken(..)",
            "Debug must not leak the token"
        );
        assert!(PairingToken::from_advert(&[0x01, 1, 2, 3, 4]).is_none());
        assert!(PairingToken::from_advert(&[0x02, 1, 2, 3]).is_none());
        assert!(PairingToken::from_hex("zz112233").is_none());
    }

    #[test]
    fn client_name_is_ascii_nul_terminated_and_bounded() {
        assert_eq!(client_name("laptop"), b"laptop\0");
        assert_eq!(client_name("café"), b"caf-\0");
        assert_eq!(client_name(&"x".repeat(40)).len(), CLIENT_NAME_MAX + 1);
        assert_eq!(client_name(""), b"fxctl\0");
    }

    #[test]
    fn time_matches_capture() {
        // cap-ble-20261017-app: `ea 07 0a 11 14 28 1a` = 2026-10-17 20:40:26.
        let dt = BleDateTime {
            year: 2026,
            month: 10,
            day: 17,
            hour: 20,
            minute: 40,
            second: 26,
        };
        assert_eq!(dt.encode(), [0xea, 0x07, 0x0a, 0x11, 0x14, 0x28, 0x1a]);
        assert_eq!(BleDateTime::decode(&dt.encode()).unwrap(), dt);
        assert!(BleDateTime::decode(&[0xea, 0x07, 13, 1, 0, 0, 0]).is_err());
    }

    #[test]
    fn unix_to_utc() {
        assert_eq!(
            BleDateTime::from_unix_utc(0),
            BleDateTime {
                year: 1970,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0
            }
        );
        // 2026-10-17 15:10:23 UTC (the geotag time in the capture).
        assert_eq!(
            BleDateTime::from_unix_utc(1_792_249_823),
            BleDateTime {
                year: 2026,
                month: 10,
                day: 17,
                hour: 15,
                minute: 10,
                second: 23
            }
        );
        assert_eq!(
            BleDateTime::from_unix_utc(951_782_400).day,
            29,
            "2000-02-29"
        );
    }

    #[test]
    fn geotag_layout() {
        // Synthetic fix (not the captured location).
        let t = BleDateTime {
            year: 2026,
            month: 10,
            day: 17,
            hour: 15,
            minute: 10,
            second: 23,
        };
        let fix = GeoFix::new(35.6762, 139.6503, 40, t).unwrap();
        let b = fix.encode();
        assert_eq!(&b[0..4], &356_762_000i32.to_le_bytes());
        assert_eq!(&b[4..8], &1_396_503_000i32.to_le_bytes());
        assert_eq!(&b[8..12], &40i32.to_le_bytes());
        assert_eq!(&b[16..], &[0xea, 0x07, 0x0a, 0x11, 0x0f, 0x0a, 0x17]);
        assert_eq!(GeoFix::decode(&b).unwrap(), fix);
        assert!(GeoFix::new(91.0, 0.0, 0, t).is_none());
        let south_west = GeoFix::new(-33.8688, -151.2093, 0, t).unwrap();
        assert_eq!(GeoFix::decode(&south_west.encode()).unwrap(), south_west);
    }

    #[test]
    fn function_codes() {
        assert_eq!(WifiFunction::LiveView.encode(), [0x04, 0x00]);
        assert_eq!(WifiFunction::ImportSelectedOnApp.encode(), [0x03, 0x00]);
        assert_eq!(
            WifiFunction::decode(&[0x04, 0x00]),
            Some(WifiFunction::LiveView)
        );
        assert_eq!(WifiFunction::decode(&[0x05, 0x00]), None);
    }
}
