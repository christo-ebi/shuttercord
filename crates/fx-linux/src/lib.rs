//! Linux glue shared by `fxctl` and `fx-desktop`: the multi-step flows that combine
//! BlueZ, NetworkManager and the PTP/IP transport. Protocol logic stays in
//! `fx-session`; this crate only sequences it and talks to the OS.
//!
//! Progress is reported through a [`Say`] callback so a CLI can print it and a GUI
//! can show it.

pub mod camera;
pub mod clock;
pub mod nm;

/// Progress callback: one human-readable line per step.
pub type Say<'a> = &'a mut (dyn FnMut(&str) + Send);
