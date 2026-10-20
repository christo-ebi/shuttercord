//! PTP transactions (ISO 15740 §9) and the browse/download operations built on them.

use fx_proto::{
    Container, ContainerHeader, ContainerKind, DecodeError, Reader,
    codes::{self, operations as op, properties as fprop, responses as rc},
    container::{HEADER_LEN, data_header},
    dataset::{DeviceInfo, DevicePropDesc, ObjectInfo, StorageInfo},
    policy::{Blocked, Policy, RemoteSettings},
};
use fx_transport::{PtpTransport, TransportError};

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error("malformed data from camera: {0}")]
    Decode(#[from] DecodeError),
    #[error("camera answered {name} (0x{code:04X}) to {op}")]
    Response { code: u16, name: String, op: String },
    #[error("blocked by safety policy: {0}")]
    Blocked(#[from] Blocked),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl SessionError {
    pub fn response_code(&self) -> Option<u16> {
        match self {
            Self::Response { code, .. } => Some(*code),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub code: u16,
    pub params: Vec<u32>,
}

/// One file or folder on the camera, with its path from the storage root.
#[derive(Debug, Clone)]
pub struct CameraEntry {
    pub handle: u32,
    pub path: String,
    pub info: ObjectInfo,
}

pub struct PtpSession<T: PtpTransport> {
    transport: T,
    policy: Policy,
    next_tid: u32,
    session_open: bool,
    leftover: Vec<u8>,
    device_info: Option<DeviceInfo>,
    /// Camera settings writable in remote mode (fx_proto::policy::RemoteSettings).
    remote_settings: Option<RemoteSettings>,
}

impl<T: PtpTransport> PtpSession<T> {
    pub fn new(transport: T, policy: Policy) -> Self {
        Self {
            transport,
            policy,
            next_tid: 0,
            session_open: false,
            leftover: Vec::new(),
            device_info: None,
            remote_settings: None,
        }
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    pub fn policy(&self) -> Policy {
        self.policy
    }

    pub fn set_policy(&mut self, policy: Policy) {
        self.policy = policy;
    }

    pub fn device_info(&self) -> Option<&DeviceInfo> {
        self.device_info.as_ref()
    }

    /// GetDeviceInfo, then OpenSession. Tolerates a session left open by a previous run.
    pub async fn open(&mut self) -> Result<&DeviceInfo, SessionError> {
        let info = DeviceInfo::decode(&self.get_data(op::GET_DEVICE_INFO, &[]).await?)?;
        tracing::info!(model = %info.model, version = %info.device_version, "camera identified");
        self.device_info = Some(info);
        match self
            .transaction(op::OPEN_SESSION, &[1], None, &mut |_, _| {})
            .await
        {
            Ok(_) => {}
            Err(e) if e.response_code() == Some(rc::SESSION_ALREADY_OPEN) => {
                tracing::warn!("session was already open; reusing it");
            }
            Err(e) => return Err(e),
        }
        self.next_tid = 1;
        self.session_open = true;
        Ok(self.device_info.as_ref().unwrap())
    }

    /// Fujifilm over Wi-Fi (spec/wifi.md): OpenSession first, with transaction ID 1,
    /// then GetDeviceInfo with ID 2. Call right after the Fuji init handshake.
    pub async fn open_fuji_wifi(&mut self) -> Result<&DeviceInfo, SessionError> {
        self.next_tid = 1;
        self.session_open = true;
        if let Err(e) = self
            .transaction(op::OPEN_SESSION, &[1], None, &mut |_, _| {})
            .await
        {
            self.session_open = false;
            return Err(e);
        }
        let info = DeviceInfo::decode(&self.get_data(op::GET_DEVICE_INFO, &[]).await?)?;
        tracing::info!(model = %info.model, version = %info.device_version, "camera identified over Wi-Fi");
        self.device_info = Some(info);
        Ok(self.device_info.as_ref().unwrap())
    }

    /// CloseSession (if open), then shut the transport down so the camera sees the
    /// link end even while this value lives on. Don't use the session afterwards.
    pub async fn close(&mut self) -> Result<(), SessionError> {
        let mut r = Ok(());
        if self.session_open {
            // CloseSession belongs to the session: send it with the next transaction ID.
            r = self
                .transaction(op::CLOSE_SESSION, &[], None, &mut |_, _| {})
                .await
                .map(drop);
            self.session_open = false;
        }
        self.transport.shutdown().await;
        r
    }

    /// Run one transaction. Incoming data is streamed to `sink(chunk, total_len)`.
    pub async fn transaction(
        &mut self,
        code: u16,
        params: &[u32],
        data_out: Option<&[u8]>,
        sink: &mut (dyn FnMut(&[u8], u64) + Send),
    ) -> Result<Response, SessionError> {
        self.policy.check_with(
            code,
            params.first().copied(),
            data_out,
            self.remote_settings.as_ref(),
        )?;
        // Operations outside a session, including OpenSession itself, use transaction ID 0.
        let tid = if self.session_open { self.next_tid } else { 0 };
        self.leftover.clear();
        tracing::trace!(op = %op_name(code), tid, ?params, "command");
        self.transport
            .send(&Container::command(code, tid, params).encode())
            .await?;
        if let Some(payload) = data_out {
            let mut buf = data_header(code, tid, payload.len()).to_vec();
            buf.extend_from_slice(payload);
            self.transport.send(&buf).await?;
        }

        let response = loop {
            let header = self.read_header().await?;
            match header.kind {
                ContainerKind::Data => {
                    let total = header.payload_len().ok_or_else(|| {
                        SessionError::Protocol(
                            "objects larger than 4 GiB are not supported yet".into(),
                        )
                    })?;
                    self.read_payload(total, sink).await?;
                }
                ContainerKind::Response => {
                    let body_len = header.length as usize - HEADER_LEN;
                    let mut raw = header.encode().to_vec();
                    raw.extend(self.read_exact(body_len).await?);
                    let c = Container::decode(&raw)?;
                    if c.transaction_id != tid {
                        return Err(SessionError::Protocol(format!(
                            "response for transaction {} while waiting for {tid}",
                            c.transaction_id
                        )));
                    }
                    break Response {
                        code: c.code,
                        params: c.params,
                    };
                }
                ContainerKind::Event => {
                    // Events belong on the interrupt endpoint; skip one that strays onto bulk.
                    let body_len = header.length as usize - HEADER_LEN;
                    self.read_exact(body_len).await?;
                }
                ContainerKind::Command => {
                    return Err(SessionError::Protocol(
                        "camera sent a command container".into(),
                    ));
                }
            }
        };
        if self.session_open {
            self.next_tid = self.next_tid.wrapping_add(1).max(1);
        }
        if response.code != rc::OK {
            return Err(SessionError::Response {
                code: response.code,
                name: codes::label(codes::responses::name(response.code), response.code),
                op: op_name(code),
            });
        }
        Ok(response)
    }

    async fn fill(&mut self) -> Result<(), SessionError> {
        let chunk = self.transport.recv().await?;
        self.leftover.extend_from_slice(&chunk);
        Ok(())
    }

    async fn read_exact(&mut self, n: usize) -> Result<Vec<u8>, SessionError> {
        while self.leftover.len() < n {
            self.fill().await?;
        }
        Ok(self.leftover.drain(..n).collect())
    }

    async fn read_header(&mut self) -> Result<ContainerHeader, SessionError> {
        let raw = self.read_exact(HEADER_LEN).await?;
        Ok(ContainerHeader::decode(&raw)?)
    }

    async fn read_payload(
        &mut self,
        total: u64,
        sink: &mut (dyn FnMut(&[u8], u64) + Send),
    ) -> Result<(), SessionError> {
        let mut remaining = total;
        while remaining > 0 {
            if self.leftover.is_empty() {
                self.fill().await?;
            }
            let take = (remaining as usize).min(self.leftover.len());
            sink(&self.leftover[..take], total);
            self.leftover.drain(..take);
            remaining -= take as u64;
        }
        Ok(())
    }

    /// Run a transaction and collect its data phase in memory.
    pub async fn get_data(&mut self, code: u16, params: &[u32]) -> Result<Vec<u8>, SessionError> {
        let mut out = Vec::new();
        self.transaction(code, params, None, &mut |chunk, total| {
            if out.is_empty() {
                out.reserve(total as usize);
            }
            out.extend_from_slice(chunk);
        })
        .await?;
        Ok(out)
    }

    pub async fn storage_ids(&mut self) -> Result<Vec<u32>, SessionError> {
        Ok(Reader::new(&self.get_data(op::GET_STORAGE_I_DS, &[]).await?).u32_array()?)
    }

    pub async fn storage_info(&mut self, storage: u32) -> Result<StorageInfo, SessionError> {
        Ok(StorageInfo::decode(
            &self.get_data(op::GET_STORAGE_INFO, &[storage]).await?,
        )?)
    }

    /// Handles in `storage` (0xFFFFFFFF = all stores) under `parent` (0 = everything).
    pub async fn object_handles(
        &mut self,
        storage: u32,
        parent: u32,
    ) -> Result<Vec<u32>, SessionError> {
        Ok(Reader::new(
            &self
                .get_data(op::GET_OBJECT_HANDLES, &[storage, 0, parent])
                .await?,
        )
        .u32_array()?)
    }

    pub async fn object_info(&mut self, handle: u32) -> Result<ObjectInfo, SessionError> {
        Ok(ObjectInfo::decode(
            &self.get_data(op::GET_OBJECT_INFO, &[handle]).await?,
        )?)
    }

    pub async fn thumbnail(&mut self, handle: u32) -> Result<Vec<u8>, SessionError> {
        self.get_data(op::GET_THUMB, &[handle]).await
    }

    /// Stream an object's bytes to `sink(chunk, total)`.
    /// A camera-resized copy of a JPEG over Wi-Fi: with 0xD226 = 1 the X-T200 sends
    /// 2048×1152 (~0.5 MB, ~0.1 s) instead of the original (spec/wifi.md). The property
    /// is set back to 2 afterwards, even if the download fails.
    pub async fn fuji_download_resized(&mut self, handle: u32) -> Result<Vec<u8>, SessionError> {
        self.set_prop_u16(fprop::FUJI_COMPRESS_SMALL, 1).await?;
        let r = self.get_data(op::GET_OBJECT, &[handle]).await;
        let back = self.set_prop_u16(fprop::FUJI_COMPRESS_SMALL, 2).await;
        let data = r?;
        back?;
        Ok(data)
    }

    /// GetPartialObject: up to `max` bytes from `offset`, streamed to `sink`.
    /// Returns the number of bytes the camera sent.
    pub async fn download_partial(
        &mut self,
        handle: u32,
        offset: u32,
        max: u32,
        sink: &mut (dyn FnMut(&[u8], u64) + Send),
    ) -> Result<u32, SessionError> {
        let r = self
            .transaction(op::GET_PARTIAL_OBJECT, &[handle, offset, max], None, sink)
            .await?;
        Ok(r.params.first().copied().unwrap_or(0))
    }

    pub async fn download(
        &mut self,
        handle: u32,
        sink: &mut (dyn FnMut(&[u8], u64) + Send),
    ) -> Result<(), SessionError> {
        self.transaction(op::GET_OBJECT, &[handle], None, sink)
            .await
            .map(|_| ())
    }

    pub async fn delete(&mut self, handle: u32) -> Result<(), SessionError> {
        self.transaction(op::DELETE_OBJECT, &[handle, 0], None, &mut |_, _| {})
            .await
            .map(|_| ())
    }

    /// Write a 16-bit property. Only allowlisted Fuji protocol values pass the policy.
    pub async fn set_prop_u16(&mut self, property: u16, value: u16) -> Result<(), SessionError> {
        let data = value.to_le_bytes();
        self.transaction(
            op::SET_DEVICE_PROP_VALUE,
            &[property as u32],
            Some(&data),
            &mut |_, _| {},
        )
        .await
        .map(|_| ())
    }

    /// Write a 32-bit property. Only allowlisted Fuji protocol values pass the policy.
    pub async fn set_prop_u32(&mut self, property: u16, value: u32) -> Result<(), SessionError> {
        let data = value.to_le_bytes();
        self.transaction(
            op::SET_DEVICE_PROP_VALUE,
            &[property as u32],
            Some(&data),
            &mut |_, _| {},
        )
        .await
        .map(|_| ())
    }

    /// Fujifilm event list (0xD212) as (property, value) pairs.
    pub async fn fuji_events(&mut self) -> Result<Vec<(u16, u32)>, SessionError> {
        let raw = self
            .get_data(op::GET_DEVICE_PROP_VALUE, &[fprop::FUJI_EVENTS_LIST as u32])
            .await?;
        let ev = fx_proto::dataset::decode_fuji_events(&raw);
        tracing::debug!(events = ?ev.iter().map(|(p, v)| format!("{p:04X}={v:X}")).collect::<Vec<_>>(), "fuji events");
        Ok(ev)
    }

    /// Over Wi-Fi the camera hides its card (StoreNotAvailable) until the client
    /// declares a mode. Tries "view all images" first, then libfuji's remote-gallery
    /// sequence (spec/wifi.md). Returns the object count; objects are handles 1..=N.
    pub async fn fuji_wifi_enter_gallery(&mut self) -> Result<u32, SessionError> {
        let count = |ev: &[(u16, u32)]| {
            ev.iter()
                .find(|(p, _)| *p == fprop::FUJI_OBJECT_COUNT)
                .map(|(_, v)| *v)
        };
        let ev = self.fuji_events().await?;
        let mut n = count(&ev).unwrap_or(0);
        tracing::info!(
            objects = n,
            state = ?ev.iter().find(|(p, _)| *p == fprop::FUJI_CAMERA_STATE),
            "camera state"
        );

        // ClientState = 2 ("view all images") is accepted but leaves the store
        // unavailable, and the camera drops the link ~3 s later (spec/wifi.md), so go
        // straight to libfuji's sequence for camera state 6.
        tracing::info!("libfuji remote-gallery sequence");
        let steps: [(&str, u16, u32, bool); 5] = [
            (
                "ClientState = 5 (remote)",
                fprop::FUJI_CLIENT_STATE,
                5,
                false,
            ),
            (
                "RemoteVersion = 0x2000C",
                fprop::FUJI_REMOTE_VERSION,
                0x2000C,
                true,
            ),
            ("CameraState = 6", fprop::FUJI_CAMERA_STATE, 6, false),
            (
                "ClientState = 11 (remote image view)",
                fprop::FUJI_CLIENT_STATE,
                11,
                false,
            ),
            (
                "RemoteGetObjectVersion = 5",
                fprop::FUJI_REMOTE_GET_OBJECT_VERSION,
                5,
                true,
            ),
        ];
        for (what, property, value, wide) in steps {
            tracing::info!("{what}");
            // Setting the client state can open an "accept connection?" dialog on the
            // camera (libfuji); the reply only comes once the user answers it.
            let prompt = property == fprop::FUJI_CLIENT_STATE;
            if prompt {
                tracing::warn!("if the camera asks to allow the connection, press OK");
                self.transport
                    .set_timeout(std::time::Duration::from_secs(90));
            }
            let r = if wide {
                self.set_prop_u32(property, value).await
            } else {
                self.set_prop_u16(property, value as u16).await
            };
            if prompt {
                self.transport
                    .set_timeout(std::time::Duration::from_secs(15));
            }
            if let Err(e) = r {
                tracing::warn!("{what} failed: {e}");
                return Err(e);
            }
            n = count(&self.fuji_events().await?).unwrap_or(n);
        }
        match self.object_info(1).await {
            Ok(_) => tracing::info!("gallery available"),
            Err(e) => tracing::warn!("GetObjectInfo(1) after setup: {e}"),
        }
        Ok(n)
    }

    /// Remote (live view) mode over Wi-Fi, libfuji's order for camera state 6:
    /// ClientState = 5 (may wait on a dialog on the camera), then RemoteVersion.
    pub async fn fuji_wifi_enter_remote(&mut self) -> Result<(), SessionError> {
        self.fuji_events().await?;
        tracing::warn!(
            "ClientState = 5 (remote): if the camera asks to allow the connection, press OK"
        );
        self.transport
            .set_timeout(std::time::Duration::from_secs(90));
        let r = self.set_prop_u16(fprop::FUJI_CLIENT_STATE, 5).await;
        self.transport
            .set_timeout(std::time::Duration::from_secs(15));
        r?;
        self.fuji_events().await?;
        self.set_prop_u32(fprop::FUJI_REMOTE_VERSION, 0x2000C)
            .await?;
        self.fuji_events().await?;
        Ok(())
    }

    /// InitiateOpenCapture(0, 0). On Fujifilm this enters remote mode and makes the
    /// camera open its event and live view sockets; it does not take a picture
    /// (libfuji hint). Returns the transaction ID, needed to terminate it.
    pub async fn initiate_open_capture(&mut self) -> Result<u32, SessionError> {
        let tid = self.next_tid;
        self.transaction(op::INITIATE_OPEN_CAPTURE, &[0, 0], None, &mut |_, _| {})
            .await?;
        Ok(tid)
    }

    pub async fn terminate_open_capture(&mut self, tid: u32) -> Result<(), SessionError> {
        self.remote_settings = None;
        self.transaction(op::TERMINATE_OPEN_CAPTURE, &[tid], None, &mut |_, _| {})
            .await
            .map(|_| ())
    }

    /// The controls remote mode offers (Fuji 0x902B): one DevicePropDesc each, with
    /// the values allowed in the camera's current mode. GetDevicePropDesc itself
    /// refuses over Wi-Fi (spec/wifi.md).
    pub async fn fuji_remote_props(&mut self) -> Result<Vec<DevicePropDesc>, SessionError> {
        let raw = self.get_data(op::FUJI_REMOTE_PROP_DESCS, &[]).await?;
        Ok(fx_proto::dataset::decode_fuji_prop_desc_list(&raw)?)
    }

    /// Open the remote-settings tier with the camera's control list (from
    /// [`Self::fuji_remote_props`]), replacing any earlier one. Only for remote mode;
    /// it is dropped again by TerminateOpenCapture.
    pub fn allow_remote_settings(&mut self, controls: &[DevicePropDesc]) {
        self.remote_settings = Some(RemoteSettings::from_descs(controls));
    }

    /// Set exposure compensation, ISO, white balance or film simulation, to one of
    /// the values the camera offered (refused by the policy otherwise).
    pub async fn set_remote_setting(
        &mut self,
        property: u16,
        value: u32,
    ) -> Result<(), SessionError> {
        let data = self
            .remote_settings
            .as_ref()
            .and_then(|r| r.encode(property, value))
            .ok_or(Blocked::RemoteValue(property, value))?;
        self.transaction(
            op::SET_DEVICE_PROP_VALUE,
            &[property as u32],
            Some(&data),
            &mut |_, _| {},
        )
        .await
        .map(|_| ())
    }

    /// Focus at a point (Fuji 0x9026). The camera reports `FujiFocusStatus` (0xD209)
    /// = 1 while focusing or holding focus, and event 0xC005.
    pub async fn fuji_focus_at(
        &mut self,
        point: fx_proto::fuji_remote::FocusPoint,
    ) -> Result<(), SessionError> {
        self.transaction(op::FUJI_FOCUS_POINT, &[point.raw()], None, &mut |_, _| {})
            .await
            .map(|_| ())
    }

    /// Let go of the focus (Fuji 0x9027); 0xD209 returns to 0.
    pub async fn fuji_release_focus(&mut self) -> Result<(), SessionError> {
        self.transaction(op::FUJI_RELEASE_FOCUS, &[], None, &mut |_, _| {})
            .await
            .map(|_| ())
    }

    /// InitiateCapture(0, 0) in remote mode: takes a photo onto the card. Works
    /// over Wi-Fi although DeviceInfo does not list it. Returns the transaction ID,
    /// which the capture events on port 55741 carry (0xC004, 0xC001, CaptureComplete).
    ///
    /// Right after a setting change or a previous photo the camera answers
    /// DeviceBusy for a moment (spec/wifi.md); this retries for up to 8 s.
    pub async fn fuji_initiate_capture(&mut self) -> Result<u32, SessionError> {
        let give_up = std::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let tid = self.next_tid;
            match self
                .transaction(op::INITIATE_CAPTURE, &[0, 0], None, &mut |_, _| {})
                .await
            {
                Ok(_) => return Ok(tid),
                Err(e)
                    if e.response_code() == Some(rc::DEVICE_BUSY)
                        && std::time::Instant::now() < give_up =>
                {
                    tracing::debug!("InitiateCapture: camera busy, retrying");
                    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Fuji 0x9022, which the official app sends once the camera reports the
    /// exposure (event 0xC001); CaptureComplete follows. Its exact purpose is unknown.
    pub async fn fuji_capture_continue(&mut self) -> Result<(), SessionError> {
        self.transaction(op::FUJI9022, &[], None, &mut |_, _| {})
            .await
            .map(|_| ())
    }

    /// From remote mode (after TerminateOpenCapture) to the gallery, as the official
    /// app does: CameraState 6, ClientState 11, RemoteGetObjectVersion 5. Returns
    /// the object count; objects are handles 1..=N, 1 the newest.
    pub async fn fuji_wifi_remote_to_gallery(&mut self) -> Result<u32, SessionError> {
        self.set_prop_u16(fprop::FUJI_CAMERA_STATE, 6).await?;
        self.set_prop_u16(fprop::FUJI_CLIENT_STATE, 11).await?;
        self.set_prop_u32(fprop::FUJI_REMOTE_GET_OBJECT_VERSION, 5)
            .await?;
        let ev = self.fuji_events().await?;
        Ok(ev
            .iter()
            .find(|(p, _)| *p == fprop::FUJI_OBJECT_COUNT)
            .map_or(0, |(_, v)| *v))
    }

    /// Files as handles 1..=count (how the camera numbers objects over Wi-Fi).
    pub async fn list_files_by_index(
        &mut self,
        count: u32,
    ) -> Result<Vec<CameraEntry>, SessionError> {
        let mut out = Vec::new();
        for handle in 1..=count {
            match self.object_info(handle).await {
                Ok(info) if !info.is_folder() => out.push(CameraEntry {
                    handle,
                    path: info.filename.clone(),
                    info,
                }),
                Ok(_) => {}
                Err(e) if e.response_code().is_some() => tracing::warn!(handle, "skipping: {e}"),
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    pub async fn prop_desc(&mut self, code: u16) -> Result<DevicePropDesc, SessionError> {
        Ok(DevicePropDesc::decode(
            &self
                .get_data(op::GET_DEVICE_PROP_DESC, &[code as u32])
                .await?,
        )?)
    }

    /// Every object on every store, with folder paths resolved, files only, sorted by path.
    pub async fn list_files(&mut self) -> Result<Vec<CameraEntry>, SessionError> {
        let mut all = Vec::new();
        for storage in self.storage_ids().await? {
            // Skip absent stores (empty slot) rather than failing the listing.
            match self.object_handles(storage, 0).await {
                Ok(handles) => {
                    for h in handles {
                        all.push((h, self.object_info(h).await?));
                    }
                }
                Err(e) if e.response_code() == Some(rc::STORE_NOT_AVAILABLE) => continue,
                Err(e) => return Err(e),
            }
        }
        let path_of = |mut parent: u32, name: &str| {
            let mut parts = vec![name.to_string()];
            let mut guard = 0;
            while parent != 0 && parent != 0xFFFF_FFFF && guard < 32 {
                let Some((_, p)) = all.iter().find(|(h, _)| *h == parent) else {
                    break;
                };
                parts.push(p.filename.clone());
                parent = p.parent_object;
                guard += 1;
            }
            parts.reverse();
            parts.join("/")
        };
        let mut files: Vec<CameraEntry> = all
            .iter()
            .filter(|(_, i)| !i.is_folder())
            .map(|(h, i)| CameraEntry {
                handle: *h,
                path: path_of(i.parent_object, &i.filename),
                info: i.clone(),
            })
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    }
}

pub fn op_name(code: u16) -> String {
    codes::label(codes::operations::name(code), code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fx_transport::sim::SimCamera;

    async fn opened(n: u32, policy: Policy) -> PtpSession<SimCamera> {
        let mut s = PtpSession::new(SimCamera::new(n), policy);
        s.open().await.unwrap();
        s
    }

    #[tokio::test]
    async fn open_and_list() {
        let mut s = opened(5, Policy::default()).await;
        assert_eq!(s.device_info().unwrap().manufacturer, "FUJIFILM");
        let files = s.list_files().await.unwrap();
        assert_eq!(files.len(), 7);
        assert_eq!(files[0].path, "DCIM/100_FUJI/DSCF0001.JPG");
        assert!(files.iter().any(|f| f.path.ends_with(".RAF")));
    }

    #[tokio::test]
    async fn download_multi_chunk_object() {
        let mut s = opened(1, Policy::default()).await;
        let raf = s
            .transport()
            .objects
            .iter()
            .find(|o| o.handle == 900)
            .unwrap()
            .data
            .clone();
        let mut got = Vec::new();
        let mut calls = 0;
        s.download(900, &mut |c, total| {
            assert_eq!(total, raf.len() as u64);
            calls += 1;
            got.extend_from_slice(c);
        })
        .await
        .unwrap();
        assert_eq!(got, raf);
        assert!(calls > 10, "expected streaming in chunks, got {calls}");
        // The next transaction still lines up after a large transfer.
        assert_eq!(
            s.storage_ids().await.unwrap(),
            vec![fx_transport::sim::STORAGE_ID]
        );
    }

    #[tokio::test]
    async fn thumbnails_and_errors() {
        let mut s = opened(2, Policy::default()).await;
        let thumb = s.thumbnail(100).await.unwrap();
        assert_eq!(&thumb[..2], &[0xFF, 0xD8]);
        let err = s.thumbnail(900).await.unwrap_err();
        assert_eq!(err.response_code(), Some(rc::NO_THUMBNAIL_PRESENT));
        let err = s.object_info(12345).await.unwrap_err();
        assert_eq!(err.response_code(), Some(rc::INVALID_OBJECT_HANDLE));
    }

    #[tokio::test]
    async fn remote_settings_only_offered_values() {
        use fx_proto::dataset::{PropForm, PropValue, datatype};
        let mut s = opened(2, Policy::default()).await;
        let iso = |s: &mut PtpSession<SimCamera>| {
            s.transport()
                .log
                .iter()
                .filter(|c| **c == op::SET_DEVICE_PROP_VALUE)
                .count()
        };
        // Outside remote mode: refused before anything is sent.
        let err = s
            .set_remote_setting(fprop::FUJI_ISO, 0x320)
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            SessionError::Blocked(Blocked::RemoteValue(..))
        ));
        s.allow_remote_settings(&[DevicePropDesc {
            code: fprop::FUJI_ISO,
            datatype: datatype::UINT32,
            writable: true,
            default: PropValue::UInt(0x320),
            current: PropValue::UInt(0x320),
            form: PropForm::Enum(vec![PropValue::UInt(0x320), PropValue::UInt(0x640)]),
        }]);
        let err = s
            .set_remote_setting(fprop::FUJI_ISO, 0x321)
            .await
            .unwrap_err();
        assert!(matches!(err, SessionError::Blocked(_)));
        assert_eq!(iso(&mut s), 0, "refused writes must not reach the camera");
        // An offered value is sent (the simulator may still refuse the property).
        let _ = s.set_remote_setting(fprop::FUJI_ISO, 0x640).await;
        assert_eq!(iso(&mut s), 1);
        // Leaving remote mode closes the tier.
        let _ = s.terminate_open_capture(1).await;
        let err = s
            .set_remote_setting(fprop::FUJI_ISO, 0x640)
            .await
            .unwrap_err();
        assert!(matches!(err, SessionError::Blocked(_)));
    }

    #[tokio::test]
    async fn delete_needs_scratch_policy() {
        let mut s = opened(2, Policy::default()).await;
        assert!(matches!(s.delete(100).await, Err(SessionError::Blocked(_))));
        assert!(
            !s.transport().log.contains(&op::DELETE_OBJECT),
            "blocked op must not reach the camera"
        );

        let mut s = opened(2, Policy { scratch_card: true }).await;
        s.delete(100).await.unwrap();
        assert_eq!(s.list_files().await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn fuji_wifi_open_uses_tid_1_and_close_stays_in_session() {
        let mut s = PtpSession::new(SimCamera::new(1), Policy::default());
        s.open_fuji_wifi().await.unwrap();
        assert_eq!(s.device_info().unwrap().manufacturer, "FUJIFILM");
        s.storage_ids().await.unwrap();
        s.close().await.unwrap();
        let t = &s.transport().tids;
        assert_eq!(
            t.as_slice(),
            &[
                (op::OPEN_SESSION, 1),
                (op::GET_DEVICE_INFO, 2),
                (op::GET_STORAGE_I_DS, 3),
                (op::CLOSE_SESSION, 4)
            ]
        );
    }

    /// Answers every command with `reply` until shut down.
    struct Closing {
        reply: Option<u16>,
        pending: Option<u32>,
        shut: bool,
    }

    impl PtpTransport for Closing {
        async fn send(&mut self, data: &[u8]) -> Result<(), TransportError> {
            if self.shut {
                return Err(TransportError::Disconnected);
            }
            self.pending = Some(Container::decode(data).unwrap().transaction_id);
            Ok(())
        }

        async fn recv(&mut self) -> Result<Vec<u8>, TransportError> {
            match (self.reply, self.pending.take()) {
                (Some(code), Some(tid)) if !self.shut => Ok(Container {
                    kind: ContainerKind::Response,
                    code,
                    transaction_id: tid,
                    params: vec![],
                }
                .encode()),
                _ => Err(TransportError::Disconnected),
            }
        }

        fn describe(&self) -> String {
            "closing".into()
        }

        async fn shutdown(&mut self) {
            self.shut = true;
        }
    }

    #[tokio::test]
    async fn close_always_shuts_the_transport_down() {
        for (reply, open, ok) in [
            (Some(rc::OK), true, true),
            (None, true, false),
            (Some(rc::OK), false, true),
        ] {
            let mut s = PtpSession::new(
                Closing {
                    reply,
                    pending: None,
                    shut: false,
                },
                Policy::default(),
            );
            s.session_open = open;
            assert_eq!(s.close().await.is_ok(), ok, "{reply:?} {open}");
            assert!(s.transport().shut);
            assert!(s.close().await.is_ok(), "closing twice is harmless");
        }
    }

    #[tokio::test]
    async fn partial_downloads_reassemble_the_object() {
        let mut s = opened(1, Policy::default()).await;
        let raf = s
            .transport()
            .objects
            .iter()
            .find(|o| o.handle == 900)
            .unwrap()
            .data
            .clone();
        let (mut got, mut off) = (Vec::new(), 0u32);
        while (off as usize) < raf.len() {
            let n = s
                .download_partial(900, off, 1 << 20, &mut |c, _| got.extend_from_slice(c))
                .await
                .unwrap();
            assert!(n > 0);
            off += n;
        }
        assert_eq!(got, raf);
    }

    #[tokio::test]
    async fn props() {
        let mut s = opened(0, Policy::default()).await;
        let d = s
            .prop_desc(fx_proto::codes::properties::BATTERY_LEVEL)
            .await
            .unwrap();
        assert_eq!(d.current, fx_proto::dataset::PropValue::UInt(67));
    }
}
