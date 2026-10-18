//! Per-model facts. Each value cites where it came from; anything still waiting on
//! a capture (plan §10.3) is marked `None`/empty rather than guessed.

/// FUJIFILM's USB vendor ID (plan §3).
pub const FUJIFILM_VID: u16 = 0x04CB;

#[derive(Debug, Clone, Copy)]
pub struct Model {
    pub name: &'static str,
    /// USB product IDs in USB CARD READER (PTP) mode. Empty until captured.
    pub ptp_pids: &'static [u16],
    /// USB product IDs in USB WEBCAM (UVC) mode. Empty until captured.
    pub webcam_pids: &'static [u16],
    /// Whether the camera supports remote control over USB. X-T200: no (plan §1).
    pub usb_tether: bool,
    /// Text in the BLE GAP Device Name (0x2A00). Use this, not the Device
    /// Information model number, to recognise the camera over Bluetooth.
    pub ble_gap_name: &'static str,
    /// What the BLE Device Information *Model Number* (0x2A24) reports. It can
    /// name a different body because Fuji reuses its Bluetooth firmware.
    pub ble_dis_model: &'static str,
    /// Legacy (token) pairing rather than secure (bonded) pairing.
    pub ble_legacy_pairing: bool,
}

pub const X_T200: Model = Model {
    name: "X-T200",
    // USB CARD READER: `fxctl devices`, 2026-10-18. Webcam mode still to capture.
    ptp_pids: &[0x02E0],
    webcam_pids: &[],
    usb_tether: false,
    // cap-ble-20261017-read / -gatt on firmware 1.16 (spec/ble.md).
    ble_gap_name: "X-T200",
    ble_dis_model: "FUJIFILM X-A5",
    ble_legacy_pairing: true,
};

pub const MODELS: &[Model] = &[X_T200];

/// Best-effort model lookup from the PTP DeviceInfo model string or USB product string.
pub fn by_name(name: &str) -> Option<&'static Model> {
    let n = name.to_ascii_uppercase();
    MODELS.iter().find(|m| n.contains(m.name))
}

/// Model from the BLE GAP Device Name.
pub fn by_ble_gap_name(name: &str) -> Option<&'static Model> {
    MODELS
        .iter()
        .find(|m| name.trim_end_matches('\0') == m.ble_gap_name)
}

pub fn by_usb_pid(pid: u16) -> Option<&'static Model> {
    MODELS
        .iter()
        .find(|m| m.ptp_pids.contains(&pid) || m.webcam_pids.contains(&pid))
}

#[cfg(test)]
mod tests {
    #[test]
    fn lookup() {
        assert_eq!(super::by_name("X-T200 (simulated)").unwrap().name, "X-T200");
        assert!(super::by_name("X-T4").is_none());
        assert_eq!(super::by_ble_gap_name("X-T200\0").unwrap().name, "X-T200");
        // The Device Information model number names another body; it must not match.
        assert!(super::by_name(super::X_T200.ble_dis_model).is_none());
    }
}
