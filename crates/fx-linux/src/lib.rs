//! Linux glue shared by `fxctl` and `fx-desktop`: BlueZ and NetworkManager
//! implementations of the `fx-flow` seams. The flows themselves live in `fx-flow`
//! (shared with Android); protocol logic stays in `fx-session`.
//!
//! Progress is reported through a [`Say`] callback so a CLI can print it and a GUI
//! can show it.

pub mod camera;
pub mod nm;

pub use fx_flow::{Say, clock};
