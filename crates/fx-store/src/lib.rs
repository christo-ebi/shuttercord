//! Saved pairings: which cameras this computer is registered with, and the token to
//! present on each connection (spec/ble.md).
//!
//! Stored as JSON in the user's config directory (`~/.config/xt200-companion/` on
//! Linux) with owner-only permissions, because the token lets anyone nearby talk to
//! the camera as this client.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use fx_proto::ble_payload::PairingToken;
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("no config directory for this user")]
    NoConfigDir,
    #[error("{path}: {err}")]
    Io { path: PathBuf, err: std::io::Error },
    #[error("{path} is corrupt: {err}")]
    Corrupt {
        path: PathBuf,
        err: serde_json::Error,
    },
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Pairing {
    /// Bluetooth address, upper case `AA:BB:CC:DD:EE:FF`.
    pub address: String,
    /// The 4-byte token, hex.
    token: String,
    pub client_name: String,
    pub model: String,
    pub firmware: String,
    pub wifi_ssid: String,
    /// Unix seconds.
    pub paired_at: i64,
}

impl std::fmt::Debug for Pairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pairing")
            .field("address", &self.address)
            .field("model", &self.model)
            .field("client_name", &self.client_name)
            .finish_non_exhaustive()
    }
}

impl Pairing {
    pub fn new(
        address: &str,
        token: PairingToken,
        client_name: &str,
        model: &str,
        firmware: &str,
        wifi_ssid: &str,
        paired_at: i64,
    ) -> Self {
        Self {
            address: address.to_uppercase(),
            token: token.to_hex(),
            client_name: client_name.into(),
            model: model.into(),
            firmware: firmware.into(),
            wifi_ssid: wifi_ssid.into(),
            paired_at,
        }
    }

    pub fn token(&self) -> Option<PairingToken> {
        PairingToken::from_hex(&self.token)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Store {
    #[serde(default)]
    pub pairings: Vec<Pairing>,
    #[serde(skip)]
    path: PathBuf,
}

impl Store {
    pub fn default_path() -> Result<PathBuf, StoreError> {
        let dirs = directories::ProjectDirs::from("", "", "xt200-companion")
            .ok_or(StoreError::NoConfigDir)?;
        Ok(dirs.config_dir().join("pairings.json"))
    }

    /// Load from the default location (empty if the file doesn't exist yet).
    pub fn load() -> Result<Self, StoreError> {
        Self::load_from(&Self::default_path()?)
    }

    pub fn load_from(path: &Path) -> Result<Self, StoreError> {
        let mut store = match fs::read(path) {
            Ok(bytes) => {
                serde_json::from_slice::<Store>(&bytes).map_err(|err| StoreError::Corrupt {
                    path: path.into(),
                    err,
                })?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Store::default(),
            Err(err) => {
                return Err(StoreError::Io {
                    path: path.into(),
                    err,
                });
            }
        };
        store.path = path.into();
        Ok(store)
    }

    /// Write atomically (temp file + rename), readable by the owner only.
    pub fn save(&self) -> Result<(), StoreError> {
        let io = |err| StoreError::Io {
            path: self.path.clone(),
            err,
        };
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(io)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let mut f = opts.open(&tmp).map_err(io)?;
        f.write_all(&serde_json::to_vec_pretty(self).expect("serialisable"))
            .map_err(io)?;
        f.sync_all().map_err(io)?;
        fs::rename(&tmp, &self.path).map_err(io)
    }

    /// Add or replace the pairing for its address.
    pub fn upsert(&mut self, p: Pairing) {
        self.pairings.retain(|q| q.address != p.address);
        self.pairings.push(p);
    }

    pub fn remove(&mut self, address: &str) -> bool {
        let before = self.pairings.len();
        self.pairings
            .retain(|p| !p.address.eq_ignore_ascii_case(address));
        self.pairings.len() != before
    }

    /// The pairing for `address`, or the only one when no address is given.
    pub fn find(&self, address: Option<&str>) -> Option<&Pairing> {
        match address {
            Some(a) => self
                .pairings
                .iter()
                .find(|p| p.address.eq_ignore_ascii_case(a)),
            None if self.pairings.len() == 1 => self.pairings.first(),
            None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_permissions_and_lookup() {
        let dir = std::env::temp_dir().join(format!("fx-store-test-{}", std::process::id()));
        let path = dir.join("pairings.json");
        let _ = fs::remove_dir_all(&dir);

        let mut s = Store::load_from(&path).unwrap();
        assert!(s.pairings.is_empty());
        let token = PairingToken([1, 2, 3, 4]);
        s.upsert(Pairing::new(
            "aa:bb:cc:dd:ee:ff",
            token,
            "laptop",
            "X-T200",
            "1.16",
            "FUJIFILM-X-T200-0000",
            1,
        ));
        s.upsert(Pairing::new(
            "AA:BB:CC:DD:EE:FF",
            token,
            "laptop2",
            "X-T200",
            "1.16",
            "FUJIFILM-X-T200-0000",
            2,
        ));
        s.save().unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let s = Store::load_from(&path).unwrap();
        assert_eq!(s.pairings.len(), 1, "upsert replaces by address");
        let p = s.find(None).unwrap();
        assert_eq!(
            (p.client_name.as_str(), p.token()),
            ("laptop2", Some(token))
        );
        assert!(s.find(Some("aa:bb:cc:dd:ee:ff")).is_some());
        assert!(
            !format!("{p:?}").contains("01020304"),
            "Debug must not leak the token"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
