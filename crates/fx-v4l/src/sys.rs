//! Hand-written subset of `linux/videodev2.h`. Struct sizes are checked at compile time
//! against the kernel's 64-bit layout.
#![allow(non_camel_case_types)]

pub const CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
pub const CAP_STREAMING: u32 = 0x0400_0000;
pub const CAP_DEVICE_CAPS: u32 = 0x8000_0000;
pub const BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
pub const MEMORY_MMAP: u32 = 1;
pub const FIELD_ANY: u32 = 0;
pub const FRMSIZE_TYPE_DISCRETE: u32 = 1;

const fn fourcc(s: &[u8; 4]) -> u32 {
    s[0] as u32 | (s[1] as u32) << 8 | (s[2] as u32) << 16 | (s[3] as u32) << 24
}
pub const FOURCC_MJPG: u32 = fourcc(b"MJPG");
pub const FOURCC_YUYV: u32 = fourcc(b"YUYV");

#[repr(C)]
pub struct v4l2_capability {
    pub driver: [u8; 16],
    pub card: [u8; 32],
    pub bus_info: [u8; 32],
    pub version: u32,
    pub capabilities: u32,
    pub device_caps: u32,
    pub reserved: [u32; 3],
}

#[repr(C)]
pub struct v4l2_fmtdesc {
    pub index: u32,
    pub type_: u32,
    pub flags: u32,
    pub description: [u8; 32],
    pub pixelformat: u32,
    pub mbus_code: u32,
    pub reserved: [u32; 3],
}

#[repr(C)]
pub struct v4l2_frmsizeenum {
    pub index: u32,
    pub pixel_format: u32,
    pub type_: u32,
    /// discrete: [width, height]; stepwise: [min_w, max_w, step_w, min_h, max_h, step_h]
    pub u: [u32; 6],
    pub reserved: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct v4l2_pix_format {
    pub width: u32,
    pub height: u32,
    pub pixelformat: u32,
    pub field: u32,
    pub bytesperline: u32,
    pub sizeimage: u32,
    pub colorspace: u32,
    pub priv_: u32,
    pub flags: u32,
    pub ycbcr_enc: u32,
    pub quantization: u32,
    pub xfer_func: u32,
}

#[repr(C)]
pub struct v4l2_format {
    pub type_: u32,
    // The kernel union contains pointers, so it is 8-byte aligned and 200 bytes long.
    _pad: u32,
    pub pix: v4l2_pix_format,
    _rest: [u8; 200 - std::mem::size_of::<v4l2_pix_format>()],
}

#[repr(C)]
pub struct v4l2_requestbuffers {
    pub count: u32,
    pub type_: u32,
    pub memory: u32,
    pub capabilities: u32,
    pub flags: u8,
    pub reserved: [u8; 3],
}

#[repr(C)]
pub struct v4l2_timecode {
    pub type_: u32,
    pub flags: u32,
    pub frames: u8,
    pub seconds: u8,
    pub minutes: u8,
    pub hours: u8,
    pub userbits: [u8; 4],
}

#[repr(C)]
pub union v4l2_buffer_m {
    pub offset: u32,
    pub userptr: libc::c_ulong,
    pub planes: *mut libc::c_void,
    pub fd: i32,
}

#[repr(C)]
pub struct v4l2_buffer {
    pub index: u32,
    pub type_: u32,
    pub bytesused: u32,
    pub flags: u32,
    pub field: u32,
    pub timestamp: libc::timeval,
    pub timecode: v4l2_timecode,
    pub sequence: u32,
    pub memory: u32,
    pub m: v4l2_buffer_m,
    pub length: u32,
    pub reserved2: u32,
    pub request_fd: i32,
}

const fn ioc(dir: u64, nr: u64, size: usize) -> u64 {
    (dir << 30) | ((size as u64) << 16) | ((b'V' as u64) << 8) | nr
}
const R: u64 = 2;
const W: u64 = 1;
const RW: u64 = 3;
use std::mem::size_of;

pub const VIDIOC_QUERYCAP: u64 = ioc(R, 0, size_of::<v4l2_capability>());
pub const VIDIOC_ENUM_FMT: u64 = ioc(RW, 2, size_of::<v4l2_fmtdesc>());
pub const VIDIOC_S_FMT: u64 = ioc(RW, 5, size_of::<v4l2_format>());
pub const VIDIOC_REQBUFS: u64 = ioc(RW, 8, size_of::<v4l2_requestbuffers>());
pub const VIDIOC_QUERYBUF: u64 = ioc(RW, 9, size_of::<v4l2_buffer>());
pub const VIDIOC_QBUF: u64 = ioc(RW, 15, size_of::<v4l2_buffer>());
pub const VIDIOC_DQBUF: u64 = ioc(RW, 17, size_of::<v4l2_buffer>());
pub const VIDIOC_STREAMON: u64 = ioc(W, 18, size_of::<libc::c_int>());
pub const VIDIOC_STREAMOFF: u64 = ioc(W, 19, size_of::<libc::c_int>());
pub const VIDIOC_ENUM_FRAMESIZES: u64 = ioc(RW, 74, size_of::<v4l2_frmsizeenum>());

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<v4l2_capability>() == 104);
    assert!(size_of::<v4l2_fmtdesc>() == 64);
    assert!(size_of::<v4l2_frmsizeenum>() == 44);
    assert!(size_of::<v4l2_format>() == 208);
    assert!(size_of::<v4l2_requestbuffers>() == 20);
    assert!(size_of::<v4l2_buffer>() == 88);
    // Known values from the kernel headers on x86_64.
    assert!(VIDIOC_QUERYCAP == 0x8068_5600);
    assert!(VIDIOC_S_FMT == 0xC0D0_5605);
    assert!(VIDIOC_DQBUF == 0xC058_5611);
    assert!(VIDIOC_STREAMON == 0x4004_5612);
};
