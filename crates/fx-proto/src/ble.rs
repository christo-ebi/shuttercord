//! Bluetooth LE identifiers and helpers. UUIDs are plain `u128`s so this crate
//! needs no UUID dependency; tables come from `spec/gatt.yaml`.
//!
//! Captured payload layouts live in [`crate::ble_payload`].

pub use crate::gatt::*;

/// Bluetooth base UUID; a 16-bit SIG number `n` is `(n << 96) | BASE`.
pub const BASE_UUID: u128 = 0x0000_0000_0000_1000_8000_0080_5F9B_34FB;

pub const fn sig_uuid(short: u16) -> u128 {
    ((short as u128) << 96) | BASE_UUID
}

/// Canonical lower-case `8-4-4-4-12` form, as BlueZ reports UUIDs.
pub fn uuid_to_string(u: u128) -> String {
    let h = format!("{u:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

pub fn parse_uuid(s: &str) -> Option<u128> {
    let s = s.trim();
    if let Some(short) = s.strip_prefix("0x") {
        return u16::from_str_radix(short, 16).ok().map(sig_uuid);
    }
    let h: String = s.chars().filter(|c| *c != '-').collect();
    (h.len() == 32 && s.len() == 36)
        .then(|| u128::from_str_radix(&h, 16).ok())
        .flatten()
}

/// Best label for a service or characteristic UUID.
pub fn uuid_name(u: u128) -> Option<&'static str> {
    fuji_services::name(u)
        .or_else(|| fuji_characteristics::name(u))
        .or_else(|| sig_services::name(u))
        .or_else(|| sig_characteristics::name(u))
}

/// Short display form: the SIG number for base UUIDs, else the full UUID.
pub fn uuid_short(u: u128) -> String {
    if is_sig_uuid(u) {
        format!("0x{:04X}", (u >> 96) as u16)
    } else {
        uuid_to_string(u)
    }
}

/// Add the ATT error name to a stack message containing `ATT error: 0xNN`
/// (BlueZ's wording), e.g. `… 0x0e` → `… 0x0e (UnlikelyError)`.
pub fn annotate_att_error(msg: &str) -> String {
    let Some(i) = msg.find("ATT error: 0x") else {
        return msg.to_string();
    };
    let start = i + "ATT error: 0x".len();
    let code = msg
        .get(start..start + 2)
        .and_then(|h| u8::from_str_radix(h, 16).ok());
    match code.and_then(att_errors::name) {
        Some(name) => format!("{} ({name}){}", &msg[..start + 2], &msg[start + 2..]),
        None => msg.to_string(),
    }
}

/// True for SIG-assigned (16-bit base) UUIDs.
pub fn is_sig_uuid(u: u128) -> bool {
    u & !(0xFFFF_u128 << 96) == BASE_UUID && u >> 112 == 0
}

/// The value as text if it starts with printable ASCII up to a NUL. The X-T200
/// returns fixed 30-byte strings: NUL-padded (Device Information) or NUL-terminated
/// with leftover bytes after the NUL (lens info).
pub fn printable(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let text = &bytes[..end];
    (!text.is_empty() && text.iter().all(|b| (0x20..0x7F).contains(b)))
        .then(|| String::from_utf8_lossy(text).into_owned())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_tables_and_uuid_forms() {
        assert_eq!(company_ids::FUJIFILM, 0x04D8);
        assert_eq!(
            uuid_to_string(fuji_services::FUJI_SHUTTER),
            "6514eb81-4e8f-458d-aa2a-e691336cdfac"
        );
        assert_eq!(
            parse_uuid("6514EB81-4E8F-458D-AA2A-E691336CDFAC"),
            Some(fuji_services::FUJI_SHUTTER)
        );
        assert_eq!(
            uuid_to_string(sig_characteristics::DEVICE_NAME),
            "00002a00-0000-1000-8000-00805f9b34fb"
        );
        assert_eq!(parse_uuid("0x2A00"), Some(sig_characteristics::DEVICE_NAME));
        assert_eq!(
            uuid_name(sig_services::DEVICE_INFORMATION),
            Some("DeviceInformation")
        );
        assert_eq!(uuid_short(sig_uuid(0x180A)), "0x180A");
        assert_eq!(
            uuid_short(fuji_services::FUJI_TIME),
            "e872b11f-d526-4ae1-9bb4-89a99d48fa59"
        );
        assert_eq!(parse_uuid("not-a-uuid"), None);
    }

    #[test]
    fn printable_values() {
        let mut fw = b"1.16".to_vec();
        fw.resize(30, 0);
        assert_eq!(printable(&fw).as_deref(), Some("1.16"));
        assert_eq!(printable(b"X-T200\0").as_deref(), Some("X-T200"));
        assert_eq!(printable(&[0xff, 0xff, 0x00, 0x00]), None);
        assert_eq!(printable(&[0, 0]), None);
        assert_eq!(printable(b"1.00\0\0\xff\xef").as_deref(), Some("1.00"));
    }

    #[test]
    fn att_errors_are_named() {
        assert_eq!(
            annotate_att_error("org.bluez.Error.Failed: Operation failed with ATT error: 0x0e"),
            "org.bluez.Error.Failed: Operation failed with ATT error: 0x0e (UnlikelyError)"
        );
        assert_eq!(annotate_att_error("Not connected"), "Not connected");
        assert!(is_sig_uuid(sig_uuid(0x2A26)) && !is_sig_uuid(fuji_services::FUJI_TIME));
    }

    #[test]
    fn captured_x_t200_layout_is_labelled() {
        // Roles from cap-ble-20261017-app; unexplained ones keep placeholder names.
        assert_eq!(
            fuji_characteristics::FUJI_TIME_SET,
            parse_uuid("b9bfd37f-ccad-4d36-a1ee-018e792b3edf").unwrap()
        );
        assert_eq!(
            uuid_name(fuji_characteristics::FUJI_GEOTAG_SET),
            Some("FujiGeotagSet")
        );
        assert_eq!(
            uuid_name(fuji_characteristics::FUJI_SHUTTER_7FCF),
            Some("FujiShutter_7fcf")
        );
        assert_eq!(
            uuid_name(fuji_services::FUJI_LEGACY_PAIRING),
            Some("FujiLegacyPairing")
        );
        assert_eq!(
            uuid_name(sig_characteristics::PERIPHERAL_PREFERRED_CONNECTION_PARAMETERS),
            Some("PeripheralPreferredConnectionParameters")
        );
    }
}
