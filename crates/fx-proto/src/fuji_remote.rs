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

/// White balance (0x5005), in the camera menu's words. Confirmed against the photos'
/// maker notes (tag 0x1002) by `fxctl wifi remote-test` (spec/wifi.md).
pub fn format_white_balance(raw: u32) -> String {
    match raw {
        2 => "Auto".into(),
        4 => "Daylight".into(),
        6 => "Incandescent".into(),
        0x8001 => "Fluorescent 1".into(),
        0x8002 => "Fluorescent 2".into(),
        0x8003 => "Fluorescent 3".into(),
        0x8006 => "Shade".into(),
        0x800A => "Underwater".into(),
        0x800B => "Colour temperature".into(),
        0x800C => "Custom".into(),
        v => format!("WB {v:#06X}"),
    }
}

/// Film simulation (0xD001) on the X-T200, confirmed against the photos' maker notes
/// (film mode 0x1401, monochrome filter 0x1003) by `fxctl wifi remote-test`
/// (spec/wifi.md). libgphoto2's numbering does not match this camera.
pub fn format_film_simulation(raw: u32) -> String {
    match raw {
        1 => "PROVIA / Standard".into(),
        2 => "Velvia / Vivid".into(),
        3 => "ASTIA / Soft".into(),
        4 => "Monochrome".into(),
        5 => "Sepia".into(),
        6 => "PRO Neg. Hi".into(),
        7 => "PRO Neg. Std".into(),
        8 => "Monochrome + Ye".into(),
        9 => "Monochrome + R".into(),
        10 => "Monochrome + G".into(),
        11 => "Classic Chrome".into(),
        v => format!("Film simulation {v}"),
    }
}

/// A value of one of the remote settings, as shown in its control.
pub fn format_setting(code: u16, raw: u32) -> String {
    match code {
        prop::EXPOSURE_BIAS_COMPENSATION => format!("{} EV", format_ev(raw)),
        prop::FUJI_ISO => format_iso(raw),
        prop::WHITE_BALANCE => format_white_balance(raw),
        prop::FUJI_FILM_SIMULATION => format_film_simulation(raw),
        _ => format!("{raw:#X}"),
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

/// Where the focus points sit in the picture. Points are numbered from 1 (0 is
/// rejected: the camera resets to the centre), centred, with a fixed pitch; measured
/// on the X-T200 from the photos' focus positions (maker note 0x1023) by
/// `fxctl wifi remote-test`: 13 columns 404 px apart and rows 400 px apart on a
/// 6000 × 3376 picture (spec/wifi.md).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusGrid {
    pub cols: u8,
    pub rows: u8,
    /// Distance between neighbouring points, as fractions of the picture's size.
    pub pitch: (f32, f32),
    /// D17C's upper half, sent back unchanged.
    pub rest: u16,
}

impl FocusGrid {
    /// From the camera's range for D17C (its maximum is the last column and row).
    pub fn from_range_max(max: u32) -> Self {
        let m = FocusPoint::from_raw(max);
        Self {
            cols: m.x.max(1),
            rows: m.y.max(1),
            pitch: (404.0 / 6000.0, 400.0 / 3376.0),
            rest: m.rest,
        }
    }

    /// The point nearest to a position in the picture (fractions of its size).
    pub fn point_at(&self, fx: f32, fy: f32) -> FocusPoint {
        let index = |f: f32, n: u8, pitch: f32| {
            let mid = (n as f32 + 1.0) / 2.0;
            ((f - 0.5) / pitch + mid).round().clamp(1.0, n as f32) as u8
        };
        FocusPoint {
            x: index(fx, self.cols, self.pitch.0),
            y: index(fy, self.rows, self.pitch.1),
            rest: self.rest,
        }
    }

    /// The centre of a point in the picture (fractions of its size).
    pub fn centre(&self, p: FocusPoint) -> (f32, f32) {
        let at = |i: u8, n: u8, pitch: f32| 0.5 + (i as f32 - (n as f32 + 1.0) / 2.0) * pitch;
        (
            at(p.x, self.cols, self.pitch.0),
            at(p.y, self.rows, self.pitch.1),
        )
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
    fn focus_grid_matches_the_photos() {
        let g = FocusGrid::from_range_max(0x1009_0D07);
        assert_eq!((g.cols, g.rows, g.rest), (13, 7, 0x1009));
        // Measured centres (px on 6000 × 3376): (1,1) 562,485; (7,4) 2996,1680; (10,4) 4205.
        let px = |p: FocusPoint| {
            let (x, y) = g.centre(p);
            (x * 6000.0, y * 3376.0)
        };
        let near =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 25.0 && (a.1 - b.1).abs() < 25.0;
        let pt = |x, y| FocusPoint { x, y, rest: 0x1009 };
        assert!(near(px(pt(1, 1)), (562.0, 485.0)), "{:?}", px(pt(1, 1)));
        assert!(near(px(pt(7, 4)), (2996.0, 1680.0)));
        assert!(near(px(pt(10, 4)), (4205.0, 1680.0)));
        // Clicks map to the nearest point, corners to the corner points.
        assert_eq!(g.point_at(0.0, 0.0), pt(1, 1));
        assert_eq!(g.point_at(1.0, 1.0), pt(13, 7));
        assert_eq!(g.point_at(0.5, 0.5), pt(7, 4));
        assert_eq!(g.point_at(4205.0 / 6000.0, 0.5), pt(10, 4));
    }

    #[test]
    fn film_names_follow_the_photos() {
        assert_eq!(format_film_simulation(4), "Monochrome");
        assert_eq!(format_film_simulation(6), "PRO Neg. Hi");
        assert_eq!(format_film_simulation(11), "Classic Chrome");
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
