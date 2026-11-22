//! Make the simulated camera misbehave on purpose, to test how the app recovers
//! (instrumented tests and the simulator's debug options). Has no effect on a real
//! camera.

use std::sync::Mutex;

use fx_transport::sim::{SimCamera, SimFault};

/// A failure for the next simulated session to run into, once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SimulatedFault {
    None,
    /// The link drops (Wi-Fi gone, cable pulled) while importing file `at_file`.
    DropDuringImport {
        at_file: u32,
    },
    /// The camera stops answering while importing file `at_file`.
    FreezeDuringImport {
        at_file: u32,
    },
}

static NEXT: Mutex<Option<SimFault>> = Mutex::new(None);

/// Arm a fault for the next simulated camera session (Wi-Fi or USB). It fires
/// once; later sessions behave.
#[uniffi::export]
pub fn set_simulated_fault(fault: SimulatedFault) {
    *NEXT.lock().unwrap_or_else(|e| e.into_inner()) = match fault {
        SimulatedFault::None => None,
        // Imports read one chunk per small simulated file.
        SimulatedFault::DropDuringImport { at_file } => {
            Some(SimFault::DisconnectOnChunk(at_file.max(1)))
        }
        SimulatedFault::FreezeDuringImport { at_file } => {
            Some(SimFault::StallOnChunk(at_file.max(1)))
        }
    };
}

/// Apply (and use up) the armed fault.
pub(crate) fn armed(mut cam: SimCamera) -> SimCamera {
    cam.fault = NEXT.lock().unwrap_or_else(|e| e.into_inner()).take();
    cam
}
