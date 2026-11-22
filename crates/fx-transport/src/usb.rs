//! USB PTP transport over usbfs via nusb (plan §8, Linux; `Device::from_fd` on Android).
//!
//! Follows the USB Still Image Capture Device Definition: interface class 6/1/1
//! with one bulk-in, one bulk-out and one interrupt-in endpoint.

use std::time::Duration;

use nusb::{
    Endpoint, Interface, MaybeFuture,
    descriptors::TransferType,
    transfer::{
        Buffer, Bulk, ControlOut, ControlType, Direction, In, Out, Recipient, TransferError,
    },
};

use crate::{PtpTransport, TransportError};

pub const CLASS_STILL_IMAGE: u8 = 0x06;
pub const CLASS_VIDEO: u8 = 0x0E;

/// What a connected USB device offers, judged by its interface classes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsbMode {
    /// PTP still-image interface (X-T200: USB CARD READER).
    Ptp,
    /// UVC video interface (X-T200: USB WEBCAM).
    Webcam,
}

#[derive(Debug, Clone)]
pub struct UsbCamera {
    pub vendor_id: u16,
    pub product_id: u16,
    pub bus: String,
    pub address: u8,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
    pub mode: UsbMode,
    pub info: nusb::DeviceInfo,
}

impl UsbCamera {
    pub fn label(&self) -> String {
        format!(
            "{} {} [{:04x}:{:04x}] bus {} addr {}",
            self.manufacturer.as_deref().unwrap_or("?"),
            self.product.as_deref().unwrap_or("?"),
            self.vendor_id,
            self.product_id,
            self.bus,
            self.address
        )
    }
}

/// List USB devices that expose a PTP or UVC interface, optionally filtered by vendor.
/// Not on Android: there `UsbManager` hands the app a device fd instead (plan §8).
#[cfg(not(target_os = "android"))]
pub fn list_cameras(vendor_id: Option<u16>) -> Result<Vec<UsbCamera>, TransportError> {
    let devices = nusb::list_devices().wait().map_err(usb_err)?;
    Ok(devices
        .filter(|d| vendor_id.is_none_or(|v| d.vendor_id() == v))
        .filter_map(|d| {
            let classes: Vec<u8> = d.interfaces().map(|i| i.class()).collect();
            let mode = if classes.contains(&CLASS_STILL_IMAGE) {
                UsbMode::Ptp
            } else if classes.contains(&CLASS_VIDEO) {
                UsbMode::Webcam
            } else {
                return None;
            };
            Some(UsbCamera {
                vendor_id: d.vendor_id(),
                product_id: d.product_id(),
                bus: d.bus_id().to_string(),
                address: d.device_address(),
                manufacturer: d.manufacturer_string().map(str::to_owned),
                product: d.product_string().map(str::to_owned),
                serial: d.serial_number().map(str::to_owned),
                mode,
                info: d,
            })
        })
        .collect())
}

pub struct UsbTransport {
    interface: Interface,
    ep_in: Endpoint<Bulk, In>,
    ep_out: Endpoint<Bulk, Out>,
    read_size: usize,
    timeout: Duration,
    label: String,
}

impl UsbTransport {
    /// Open the PTP interface of `camera`.
    pub fn open(camera: &UsbCamera) -> Result<Self, TransportError> {
        if camera.mode != UsbMode::Ptp {
            return Err(TransportError::Usb(
                "camera is in webcam mode, not USB CARD READER".into(),
            ));
        }
        let device = camera.info.open().wait().map_err(open_err)?;
        let number = camera
            .info
            .interfaces()
            .find(|i| i.class() == CLASS_STILL_IMAGE)
            .ok_or_else(|| TransportError::Usb("no still-image interface".into()))?
            .interface_number();
        Self::claim(&device, number, true, camera.label())
    }

    /// Open the camera from a usbfs file descriptor the platform handed us
    /// (Android: `UsbDeviceConnection.getFileDescriptor()`, duplicated). The
    /// device must be in USB CARD READER mode.
    #[cfg(any(target_os = "android", target_os = "linux"))]
    pub fn from_fd(fd: std::os::fd::OwnedFd, label: &str) -> Result<Self, TransportError> {
        let device = nusb::Device::from_fd(fd).wait().map_err(open_err)?;
        let config = device.active_configuration().map_err(|e| {
            TransportError::Usb(format!("camera has no active USB configuration: {e}"))
        })?;
        let mut still = None;
        let mut video = false;
        for alt in config.interface_alt_settings() {
            match alt.class() {
                CLASS_STILL_IMAGE => still = still.or(Some(alt.interface_number())),
                CLASS_VIDEO => video = true,
                _ => {}
            }
        }
        let Some(number) = still else {
            return Err(TransportError::Usb(if video {
                "the camera is in USB WEBCAM mode; set USB MODE to USB CARD READER".into()
            } else {
                "the device has no camera (PTP) interface".into()
            }));
        };
        // Android has no kernel driver on the interface; detaching would fail there.
        Self::claim(&device, number, false, label.to_string())
    }

    fn claim(
        device: &nusb::Device,
        number: u8,
        detach: bool,
        label: String,
    ) -> Result<Self, TransportError> {
        let interface = if detach {
            device.detach_and_claim_interface(number).wait()
        } else {
            device.claim_interface(number).wait()
        }
        .map_err(open_err)?;

        let (mut bulk_in, mut bulk_out) = (None, None);
        let desc = interface
            .descriptor()
            .ok_or_else(|| TransportError::Usb("no interface descriptor".into()))?;
        for ep in desc.endpoints() {
            match (ep.transfer_type(), ep.direction()) {
                (TransferType::Bulk, Direction::In) => bulk_in = Some(ep.address()),
                (TransferType::Bulk, Direction::Out) => bulk_out = Some(ep.address()),
                _ => {}
            }
        }
        let (Some(a_in), Some(a_out)) = (bulk_in, bulk_out) else {
            return Err(TransportError::Usb(
                "PTP interface lacks bulk endpoints".into(),
            ));
        };
        let ep_in = interface.endpoint::<Bulk, In>(a_in).map_err(usb_err)?;
        let ep_out = interface.endpoint::<Bulk, Out>(a_out).map_err(usb_err)?;
        let mps = ep_in.max_packet_size().max(1);
        let read_size = (512 * 1024 / mps) * mps;
        tracing::debug!(a_in, a_out, mps, "opened PTP interface");
        Ok(Self {
            interface,
            ep_in,
            ep_out,
            read_size,
            timeout: Duration::from_secs(15),
            label,
        })
    }

    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// PTP class request "Device Reset" (0x66), then clear both endpoint halts.
    pub async fn reset(&mut self) -> Result<(), TransportError> {
        let number = self.interface.interface_number();
        self.interface
            .control_out(
                ControlOut {
                    control_type: ControlType::Class,
                    recipient: Recipient::Interface,
                    request: 0x66,
                    value: 0,
                    index: number as u16,
                    data: &[],
                },
                Duration::from_secs(2),
            )
            .await
            .map_err(xfer_err)?;
        self.ep_in.clear_halt().await.map_err(usb_err)?;
        self.ep_out.clear_halt().await.map_err(usb_err)?;
        Ok(())
    }

    async fn write_one(&mut self, buf: Buffer) -> Result<(), TransportError> {
        self.ep_out.submit(buf);
        match tokio::time::timeout(self.timeout, self.ep_out.next_complete()).await {
            Ok(c) => c.status.map_err(xfer_err),
            Err(_) => {
                self.ep_out.cancel_all();
                let _ = self.ep_out.next_complete().await;
                Err(TransportError::Timeout)
            }
        }
    }
}

impl PtpTransport for UsbTransport {
    async fn send(&mut self, data: &[u8]) -> Result<(), TransportError> {
        self.write_one(Buffer::from(data.to_vec())).await?;
        // A transfer that ends on a packet boundary needs a zero-length packet.
        if data.len().is_multiple_of(self.ep_out.max_packet_size()) {
            self.write_one(Buffer::new(0)).await?;
        }
        Ok(())
    }

    async fn recv(&mut self) -> Result<Vec<u8>, TransportError> {
        loop {
            let buf = self.ep_in.allocate(self.read_size);
            self.ep_in.submit(buf);
            let completion =
                match tokio::time::timeout(self.timeout, self.ep_in.next_complete()).await {
                    Ok(c) => c,
                    Err(_) => {
                        self.ep_in.cancel_all();
                        let _ = self.ep_in.next_complete().await;
                        return Err(TransportError::Timeout);
                    }
                };
            if let Err(e) = completion.status {
                if e == TransferError::Stall {
                    let _ = self.ep_in.clear_halt().await;
                }
                return Err(xfer_err(e));
            }
            // Skip the zero-length packet that terminates an exact-multiple data phase.
            if completion.actual_len == 0 {
                continue;
            }
            let mut out = completion.buffer.into_vec();
            out.truncate(completion.actual_len);
            return Ok(out);
        }
    }

    fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    fn describe(&self) -> String {
        format!("USB {}", self.label)
    }
}

fn xfer_err(e: TransferError) -> TransportError {
    match e {
        TransferError::Disconnected => TransportError::Disconnected,
        other => TransportError::Usb(other.to_string()),
    }
}

fn usb_err(e: nusb::Error) -> TransportError {
    match e.kind() {
        nusb::ErrorKind::Disconnected => TransportError::Disconnected,
        _ => TransportError::Usb(e.to_string()),
    }
}

fn open_err(e: nusb::Error) -> TransportError {
    match e.kind() {
        nusb::ErrorKind::PermissionDenied => TransportError::Usb(
            "permission denied opening the camera; install packaging/udev/60-fujifilm-xt200.rules \
             and replug the camera"
                .into(),
        ),
        nusb::ErrorKind::Busy => TransportError::Usb(
            "camera is busy; another program holds it (on GNOME: \
             `systemctl --user stop gvfs-gphoto2-volume-monitor` and close any gphoto2/Shotwell)"
                .into(),
        ),
        _ => usb_err(e),
    }
}
