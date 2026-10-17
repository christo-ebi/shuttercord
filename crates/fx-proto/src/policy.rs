//! Safety blocklist from plan §10.1, enforced in code rather than by memory.

use crate::codes::{operations as op, properties as prop};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Policy {
    /// Allow operations that change the SD card (DeleteObject, Fuji write opcodes).
    /// Only set this with a scratch card in the camera.
    pub scratch_card: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Blocked {
    #[error("property 0x{0:04X} is never written (ResetSetting)")]
    NeverWrite(u16),
    #[error("operation 0x{0:04X} changes the SD card; needs the scratch-card policy")]
    NeedsScratchCard(u16),
    #[error("unknown vendor operation 0x{0:04X} with a data-out phase")]
    UnknownVendorWrite(u16),
    #[error("operation 0x{0:04X} is not allowed from this tool")]
    Forbidden(u16),
}

impl Policy {
    /// Check an operation before it is sent. `first_param` is the first command
    /// parameter (the property code for SetDevicePropValue).
    pub fn check(
        &self,
        code: u16,
        first_param: Option<u32>,
        has_data_out: bool,
    ) -> Result<(), Blocked> {
        match code {
            op::SET_DEVICE_PROP_VALUE | op::RESET_DEVICE_PROP_VALUE
                if first_param == Some(prop::FUJI_RESET_SETTING as u32) =>
            {
                Err(Blocked::NeverWrite(prop::FUJI_RESET_SETTING))
            }
            op::FORMAT_STORE | op::RESET_DEVICE => Err(Blocked::Forbidden(code)),
            op::DELETE_OBJECT
            | op::SEND_OBJECT_INFO
            | op::SEND_OBJECT
            | op::FUJI_VENDOR900_C
            | op::FUJI_VENDOR900_D
            | op::FUJI_VENDOR901_D
                if !self.scratch_card =>
            {
                Err(Blocked::NeedsScratchCard(code))
            }
            c if c >= 0x9000
                && has_data_out
                && !matches!(
                    c,
                    op::FUJI_VENDOR900_C | op::FUJI_VENDOR900_D | op::FUJI_VENDOR901_D
                ) =>
            {
                Err(Blocked::UnknownVendorWrite(c))
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocklist() {
        let safe = Policy::default();
        let scratch = Policy { scratch_card: true };
        assert!(safe.check(op::GET_OBJECT, Some(1), false).is_ok());
        assert_eq!(
            safe.check(op::DELETE_OBJECT, Some(1), false),
            Err(Blocked::NeedsScratchCard(op::DELETE_OBJECT))
        );
        assert!(scratch.check(op::DELETE_OBJECT, Some(1), false).is_ok());
        assert!(
            scratch
                .check(op::SET_DEVICE_PROP_VALUE, Some(0xD17F), true)
                .is_err()
        );
        assert!(
            scratch
                .check(op::SET_DEVICE_PROP_VALUE, Some(0x5010), true)
                .is_ok()
        );
        assert!(scratch.check(op::FORMAT_STORE, None, false).is_err());
        assert!(scratch.check(0x9123, None, true).is_err());
        assert!(safe.check(0x9123, None, false).is_ok());
        assert!(safe.check(op::FUJI_VENDOR900_C, None, true).is_err());
        assert!(scratch.check(op::FUJI_VENDOR900_C, None, true).is_ok());
    }
}
