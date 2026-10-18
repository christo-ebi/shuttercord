//! Wall-clock helpers for the camera's time and geotag payloads.

use fx_proto::ble_payload::BleDateTime;

/// This computer's local wall-clock time, for the camera clock (`FujiTimeSet`).
pub fn local_now() -> BleDateTime {
    // SAFETY: `time` and `localtime_r` with valid pointers.
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    BleDateTime {
        year: (tm.tm_year + 1900) as u16,
        month: (tm.tm_mon + 1) as u8,
        day: tm.tm_mday as u8,
        hour: tm.tm_hour as u8,
        minute: tm.tm_min as u8,
        second: tm.tm_sec.min(59) as u8,
    }
}

/// Current UTC time, for the geotag fix timestamp.
pub fn utc_now() -> BleDateTime {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    BleDateTime::from_unix_utc(secs)
}

#[cfg(test)]
mod tests {
    #[test]
    fn clocks_are_valid() {
        assert!(super::local_now().validate().is_ok());
        assert!(super::utc_now().year >= 2024);
    }
}
