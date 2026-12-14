//! Just enough V4L2 to show the X-T200's USB WEBCAM stream (plan §8, Linux).
//!
//! The kernel's `uvcvideo` driver does the UVC work; this crate opens `/dev/videoN`,
//! negotiates MJPEG (or YUYV as a fallback), and hands out frames from mmap'd buffers.
//! Written directly against the kernel UAPI (`linux/videodev2.h`) so the build needs
//! no libv4l, bindgen or clang.

use std::{
    ffi::CStr,
    fs, io,
    os::fd::{AsRawFd, OwnedFd},
    path::{Path, PathBuf},
    time::Duration,
};

mod sys;
use sys::*;

#[derive(Debug, thiserror::Error)]
pub enum V4lError {
    #[error("{op} failed on {dev}: {err}")]
    Ioctl {
        op: &'static str,
        dev: String,
        err: io::Error,
    },
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0} offers neither MJPEG nor YUYV capture")]
    NoUsableFormat(String),
    #[error("no frame within {0:?}")]
    Timeout(Duration),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Mjpeg,
    Yuyv,
    Other(u32),
}

impl PixelFormat {
    fn fourcc(self) -> u32 {
        match self {
            Self::Mjpeg => FOURCC_MJPG,
            Self::Yuyv => FOURCC_YUYV,
            Self::Other(f) => f,
        }
    }
    fn from_fourcc(f: u32) -> Self {
        match f {
            FOURCC_MJPG => Self::Mjpeg,
            FOURCC_YUYV => Self::Yuyv,
            other => Self::Other(other),
        }
    }
}

impl std::fmt::Display for PixelFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let cc = self.fourcc().to_le_bytes();
        write!(f, "{}", String::from_utf8_lossy(&cc))
    }
}

#[derive(Debug, Clone)]
pub struct VideoDevice {
    pub path: PathBuf,
    pub card: String,
    pub driver: String,
    pub bus_info: String,
    /// USB vendor/product of the owning device, from sysfs.
    pub usb_id: Option<(u16, u16)>,
    pub formats: Vec<(PixelFormat, Vec<(u32, u32)>)>,
}

/// Every `/dev/video*` node that can capture video (metadata nodes are skipped).
pub fn list_devices() -> Vec<VideoDevice> {
    let mut nodes: Vec<PathBuf> = fs::read_dir("/dev")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("video"))
        })
        .collect();
    nodes.sort_by_key(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n[5..].parse::<u32>().ok())
            .unwrap_or(u32::MAX)
    });
    nodes
        .into_iter()
        .filter_map(|p| probe(&p).ok().flatten())
        .collect()
}

fn probe(path: &Path) -> Result<Option<VideoDevice>, V4lError> {
    let fd = open(path, false)?;
    let mut cap: v4l2_capability = unsafe { std::mem::zeroed() };
    xioctl(&fd, VIDIOC_QUERYCAP, &mut cap, "QUERYCAP", path)?;
    let caps = if cap.capabilities & CAP_DEVICE_CAPS != 0 {
        cap.device_caps
    } else {
        cap.capabilities
    };
    if caps & CAP_VIDEO_CAPTURE == 0 || caps & CAP_STREAMING == 0 {
        return Ok(None);
    }
    let mut formats = Vec::new();
    for index in 0.. {
        let mut d: v4l2_fmtdesc = unsafe { std::mem::zeroed() };
        d.index = index;
        d.type_ = BUF_TYPE_VIDEO_CAPTURE;
        if unsafe { libc::ioctl(fd.as_raw_fd(), VIDIOC_ENUM_FMT as _, &mut d) } < 0 {
            break;
        }
        let mut sizes = Vec::new();
        for si in 0.. {
            let mut s: v4l2_frmsizeenum = unsafe { std::mem::zeroed() };
            s.index = si;
            s.pixel_format = d.pixelformat;
            if unsafe { libc::ioctl(fd.as_raw_fd(), VIDIOC_ENUM_FRAMESIZES as _, &mut s) } < 0 {
                break;
            }
            if s.type_ == FRMSIZE_TYPE_DISCRETE {
                sizes.push((s.u[0], s.u[1]));
            } else {
                // Stepwise/continuous: report the maximum.
                sizes.push((s.u[1], s.u[4]));
                break;
            }
        }
        formats.push((PixelFormat::from_fourcc(d.pixelformat), sizes));
    }
    Ok(Some(VideoDevice {
        path: path.to_path_buf(),
        card: cstr(&cap.card),
        driver: cstr(&cap.driver),
        bus_info: cstr(&cap.bus_info),
        usb_id: usb_id(path),
        formats,
    }))
}

/// `/sys/class/video4linux/videoN/device` is the USB interface; its parent holds idVendor/idProduct.
fn usb_id(path: &Path) -> Option<(u16, u16)> {
    let name = path.file_name()?.to_str()?;
    let iface = fs::canonicalize(format!("/sys/class/video4linux/{name}/device")).ok()?;
    let dev = iface.parent()?;
    let read = |f: &str| u16::from_str_radix(fs::read_to_string(dev.join(f)).ok()?.trim(), 16).ok();
    Some((read("idVendor")?, read("idProduct")?))
}

pub enum Frame {
    /// A JPEG as sent by the camera (Huffman tables may be missing; see `fx_proto::mjpeg`).
    Jpeg(Vec<u8>),
    /// Converted from YUYV.
    Rgba {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
}

struct Mapping {
    ptr: *mut libc::c_void,
    len: usize,
}

pub struct Capture {
    fd: OwnedFd,
    path: PathBuf,
    buffers: Vec<Mapping>,
    pub format: PixelFormat,
    pub width: u32,
    pub height: u32,
}

// The mappings are only touched through `&mut self`.
unsafe impl Send for Capture {}

impl Capture {
    /// Open `path` and start streaming, preferring MJPEG at the largest size not above `max`.
    pub fn start(path: &Path, max: (u32, u32)) -> Result<Self, V4lError> {
        let dev =
            probe(path)?.ok_or_else(|| V4lError::NoUsableFormat(path.display().to_string()))?;
        let pick = |pf: PixelFormat| {
            let sizes = &dev.formats.iter().find(|(f, _)| *f == pf)?.1;
            let fits = sizes
                .iter()
                .filter(|(w, h)| *w <= max.0 && *h <= max.1)
                .max_by_key(|(w, h)| w * h);
            fits.or_else(|| sizes.iter().min_by_key(|(w, h)| w * h))
                .copied()
                .map(|s| (pf, s))
        };
        let (format, (w, h)) = pick(PixelFormat::Mjpeg)
            .or_else(|| pick(PixelFormat::Yuyv))
            .ok_or_else(|| V4lError::NoUsableFormat(path.display().to_string()))?;

        let fd = open(path, true)?;
        let mut f: v4l2_format = unsafe { std::mem::zeroed() };
        f.type_ = BUF_TYPE_VIDEO_CAPTURE;
        f.pix.width = w;
        f.pix.height = h;
        f.pix.pixelformat = format.fourcc();
        f.pix.field = FIELD_ANY;
        xioctl(&fd, VIDIOC_S_FMT, &mut f, "S_FMT", path)?;
        let format = PixelFormat::from_fourcc(f.pix.pixelformat);

        let mut req: v4l2_requestbuffers = unsafe { std::mem::zeroed() };
        req.count = 4;
        req.type_ = BUF_TYPE_VIDEO_CAPTURE;
        req.memory = MEMORY_MMAP;
        xioctl(&fd, VIDIOC_REQBUFS, &mut req, "REQBUFS", path)?;

        let mut cap = Self {
            fd,
            path: path.to_path_buf(),
            buffers: Vec::new(),
            format,
            width: f.pix.width,
            height: f.pix.height,
        };
        for index in 0..req.count {
            let mut b = cap.buffer(index);
            xioctl(&cap.fd, VIDIOC_QUERYBUF, &mut b, "QUERYBUF", path)?;
            let len = b.length as usize;
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    cap.fd.as_raw_fd(),
                    b.m.offset as libc::off_t,
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(io::Error::last_os_error().into());
            }
            cap.buffers.push(Mapping { ptr, len });
            xioctl(&cap.fd, VIDIOC_QBUF, &mut b, "QBUF", path)?;
        }
        let mut t = BUF_TYPE_VIDEO_CAPTURE as libc::c_int;
        xioctl(&cap.fd, VIDIOC_STREAMON, &mut t, "STREAMON", path)?;
        Ok(cap)
    }

    fn buffer(&self, index: u32) -> v4l2_buffer {
        let mut b: v4l2_buffer = unsafe { std::mem::zeroed() };
        b.index = index;
        b.type_ = BUF_TYPE_VIDEO_CAPTURE;
        b.memory = MEMORY_MMAP;
        b
    }

    /// Wait up to `timeout` for the next frame.
    pub fn next_frame(&mut self, timeout: Duration) -> Result<Frame, V4lError> {
        let mut pfd = libc::pollfd {
            fd: self.fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let r = unsafe { libc::poll(&mut pfd, 1, timeout.as_millis() as libc::c_int) };
        if r < 0 {
            return Err(io::Error::last_os_error().into());
        }
        if r == 0 {
            return Err(V4lError::Timeout(timeout));
        }
        let mut b = self.buffer(0);
        xioctl(&self.fd, VIDIOC_DQBUF, &mut b, "DQBUF", &self.path)?;
        let m = &self.buffers[b.index as usize];
        let used = (b.bytesused as usize).min(m.len);
        let data = unsafe { std::slice::from_raw_parts(m.ptr as *const u8, used) };
        let frame = match self.format {
            PixelFormat::Yuyv => Frame::Rgba {
                width: self.width,
                height: self.height,
                pixels: yuyv_to_rgba(data),
            },
            _ => Frame::Jpeg(data.to_vec()),
        };
        xioctl(&self.fd, VIDIOC_QBUF, &mut b, "QBUF", &self.path)?;
        Ok(frame)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let mut t = BUF_TYPE_VIDEO_CAPTURE as libc::c_int;
        unsafe {
            libc::ioctl(self.fd.as_raw_fd(), VIDIOC_STREAMOFF as _, &mut t);
            for m in &self.buffers {
                libc::munmap(m.ptr, m.len);
            }
        }
    }
}

/// BT.601 limited-range YUYV (YUV 4:2:2) to RGBA.
pub fn yuyv_to_rgba(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len() * 2);
    for px in src.as_chunks::<4>().0 {
        let (y0, u, y1, v) = (
            px[0] as f32,
            px[1] as f32 - 128.0,
            px[2] as f32,
            px[3] as f32 - 128.0,
        );
        for y in [y0, y1] {
            let c = 1.164 * (y - 16.0);
            let clamp = |x: f32| x.round().clamp(0.0, 255.0) as u8;
            out.extend_from_slice(&[
                clamp(c + 1.596 * v),
                clamp(c - 0.392 * u - 0.813 * v),
                clamp(c + 2.017 * u),
                255,
            ]);
        }
    }
    out
}

fn open(path: &Path, nonblock: bool) -> Result<OwnedFd, V4lError> {
    use std::os::unix::fs::OpenOptionsExt;
    let flags = if nonblock { libc::O_NONBLOCK } else { 0 };
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(flags | libc::O_CLOEXEC)
        .open(path)?;
    Ok(f.into())
}

fn xioctl<T>(
    fd: &OwnedFd,
    req: u64,
    arg: &mut T,
    op: &'static str,
    path: &Path,
) -> Result<(), V4lError> {
    loop {
        let r = unsafe { libc::ioctl(fd.as_raw_fd(), req as _, arg as *mut T) };
        if r >= 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(V4lError::Ioctl {
                op,
                dev: path.display().to_string(),
                err,
            });
        }
    }
}

fn cstr(b: &[u8]) -> String {
    CStr::from_bytes_until_nul(b)
        .map(|c| c.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yuyv_grey_and_white() {
        assert_eq!(
            yuyv_to_rgba(&[16, 128, 235, 128]),
            vec![0, 0, 0, 255, 255, 255, 255, 255]
        );
    }

    #[test]
    fn fourcc_display() {
        assert_eq!(PixelFormat::Mjpeg.to_string(), "MJPG");
    }
}
