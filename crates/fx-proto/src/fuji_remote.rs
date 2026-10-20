//! Values of Fujifilm's remote-mode controls, as observed from the official app over
//! Wi-Fi (spec/wifi.md, cap-wifi-20261020-app). Pure functions; no I/O.

use crate::codes::properties as prop;

/// Exposure compensation (0x5010) is a u16 holding signed thousandths of an EV.
pub fn ev(raw: u32) -> f32 {
    raw as u16 as i16 as f32 / 1000.0
}

/// `+1⅓`, `−⅔`, `±0`: how the camera shows compensation in ⅓-EV steps.
pub fn format_ev(raw: u32) -> String {
    let thirds = (ev(raw) * 3.0).round() as i32;
    if thirds == 0 {
        return "±0".into();
    }
    let sign = if thirds < 0 { '−' } else { '+' };
    let (whole, rest) = (thirds.abs() / 3, thirds.abs() % 3);
    let frac = ["", "⅓", "⅔"][rest as usize];
    if whole == 0 {
        format!("{sign}{frac}")
    } else {
        format!("{sign}{whole}{frac}")
    }
}

const ISO_AUTO: u32 = 0x8000_0000;
const ISO_EXTENDED: u32 = 0x4000_0000;

/// ISO (0xD02A): the value, with a flag for Auto (then the value is the ceiling) or
/// for the extended range (L below 200, H above 12800).
pub fn format_iso(raw: u32) -> String {
    let iso = raw & 0x00FF_FFFF;
    if raw & ISO_AUTO != 0 {
        format!("Auto (up to {iso})")
    } else if raw & ISO_EXTENDED != 0 {
        format!("{}{iso}", if iso < 200 { 'L' } else { 'H' })
    } else {
        iso.to_string()
    }
}

/// White balance (0x5005). The standard PTP values have names; Fujifilm's own
/// (0x8001…) are shown as codes until matched to the camera's menu.
pub fn format_white_balance(raw: u32) -> String {
    match raw {
        1 => "Manual".into(),
        2 => "Auto".into(),
        3 => "One-push".into(),
        4 => "Daylight".into(),
        5 => "Fluorescent".into(),
        6 => "Tungsten".into(),
        7 => "Flash".into(),
        v => format!("WB {v:#06X}"),
    }
}

/// Focus point (0xD17C, and the parameter of operation 0x9026): the low byte and
/// the next one are the two coordinates, the upper half a constant the camera
/// reports (0x1009 on the X-T200). Byte 1 is horizontal (0–13) and byte 0 vertical
/// (0–7) across the visible picture: confirmed by tapping the corners on the camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusPoint {
    pub x: u8,
    pub y: u8,
    /// The upper 16 bits, sent back unchanged.
    pub rest: u16,
}

impl FocusPoint {
    pub fn from_raw(raw: u32) -> Self {
        Self {
            x: (raw >> 8) as u8,
            y: raw as u8,
            rest: (raw >> 16) as u16,
        }
    }

    pub fn raw(self) -> u32 {
        (self.rest as u32) << 16 | (self.x as u32) << 8 | self.y as u32
    }
}

/// A short label for a remote-mode property, for readouts.
pub fn label(code: u16) -> Option<&'static str> {
    Some(match code {
        prop::EXPOSURE_BIAS_COMPENSATION => "Exposure compensation",
        prop::FUJI_ISO => "ISO",
        prop::WHITE_BALANCE => "White balance",
        prop::FUJI_FILM_SIMULATION => "Film simulation",
        prop::CAPTURE_DELAY => "Self-timer",
        prop::FLASH_MODE => "Flash",
        prop::FUJI_MOVIE_MODE => "Movie mode",
        prop::FUJI_FOCUS_POINT_VALUE => "Focus point",
        prop::FUJI_FOCUS_STATUS => "Focus",
        prop::FUJI_SHOTS_REMAINING => "Shots remaining",
        prop::BATTERY_LEVEL => "Battery",
        prop::EXPOSURE_PROGRAM_MODE => "Mode",
        _ => return None,
    })
}

/// Exposure program (0x500E), standard PTP values.
pub fn format_program(raw: u32) -> String {
    match raw {
        1 => "M".into(),
        2 => "P".into(),
        3 => "A".into(),
        4 => "S".into(),
        v => format!("mode {v}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposure_compensation() {
        assert_eq!(format_ev(0x3E8), "+1");
        assert_eq!(format_ev(0x0535), "+1⅓");
        assert_eq!(format_ev(0xFEB3), "−⅓"); // −333
        assert_eq!(format_ev(0xEC78), "−5"); // −5000
        assert_eq!(format_ev(0), "±0");
        assert_eq!(format_ev(0x0BB8), "+3");
    }

    #[test]
    fn iso() {
        assert_eq!(format_iso(0x8000_0C80), "Auto (up to 3200)");
        assert_eq!(format_iso(0x4000_0064), "L100");
        assert_eq!(format_iso(0x4000_C800), "H51200");
        assert_eq!(format_iso(0x320), "800");
    }

    #[test]
    fn focus_point_round_trip() {
        // Values Camera Remote sent and the camera reported.
        for raw in [0x1009_0505, 0x1009_0305, 0x1009_0504, 0x1009_0D07] {
            assert_eq!(FocusPoint::from_raw(raw).raw(), raw);
        }
        let p = FocusPoint::from_raw(0x1009_0D07);
        assert_eq!((p.x, p.y, p.rest), (13, 7, 0x1009));
    }
}
