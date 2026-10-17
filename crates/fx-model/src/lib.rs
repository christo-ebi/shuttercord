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
}

pub const X_T200: Model = Model {
    name: "X-T200",
    // TODO(capture): `lsusb -v -d 04cb:` in each USB MODE (plan §10.3 step 1).
    ptp_pids: &[],
    webcam_pids: &[],
    usb_tether: false,
};

pub const MODELS: &[Model] = &[X_T200];

/// Best-effort model lookup from the PTP DeviceInfo model string or USB product string.
pub fn by_name(name: &str) -> Option<&'static Model> {
    let n = name.to_ascii_uppercase();
    MODELS.iter().find(|m| n.contains(m.name))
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
    }
}
