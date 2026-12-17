//! Drawing straight on a screen nobody drives: a DRM lease of it (its connector, a CRTC and a
//! plane, as the display provider leases a seat's screen), a dumb buffer in its preferred mode,
//! and the legacy SETCRTC. For `--drm-fd`: a free screen shown so that it can be found.

use std::io;
use std::os::fd::{AsRawFd, BorrowedFd};

const fn iowr(nr: u64, size: usize) -> u64 {
    (3 << 30) | ((size as u64) << 16) | ((b'd' as u64) << 8) | nr
}

#[repr(C)]
#[derive(Default)]
struct CardRes {
    fb_id_ptr: u64,
    crtc_id_ptr: u64,
    connector_id_ptr: u64,
    encoder_id_ptr: u64,
    count_fbs: u32,
    count_crtcs: u32,
    count_connectors: u32,
    count_encoders: u32,
    min_width: u32,
    max_width: u32,
    min_height: u32,
    max_height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ModeInfo {
    clock: u32,
    pub hdisplay: u16,
    hsync_start: u16,
    hsync_end: u16,
    htotal: u16,
    hskew: u16,
    pub vdisplay: u16,
    vsync_start: u16,
    vsync_end: u16,
    vtotal: u16,
    vscan: u16,
    vrefresh: u32,
    flags: u32,
    kind: u32,
    name: [u8; 32],
}

#[repr(C)]
#[derive(Default)]
struct GetConnector {
    encoders_ptr: u64,
    modes_ptr: u64,
    props_ptr: u64,
    prop_values_ptr: u64,
    count_modes: u32,
    count_props: u32,
    count_encoders: u32,
    encoder_id: u32,
    connector_id: u32,
    connector_type: u32,
    connector_type_id: u32,
    connection: u32,
    mm_width: u32,
    mm_height: u32,
    subpixel: u32,
    pad: u32,
}

#[repr(C)]
#[derive(Default)]
struct CreateDumb {
    height: u32,
    width: u32,
    bpp: u32,
    flags: u32,
    handle: u32,
    pitch: u32,
    size: u64,
}

#[repr(C)]
#[derive(Default)]
struct MapDumb {
    handle: u32,
    pad: u32,
    offset: u64,
}

#[repr(C)]
#[derive(Default)]
struct FbCmd {
    fb_id: u32,
    width: u32,
    height: u32,
    pitch: u32,
    bpp: u32,
    depth: u32,
    handle: u32,
}

#[repr(C)]
#[derive(Default)]
struct Crtc {
    set_connectors_ptr: u64,
    count_connectors: u32,
    crtc_id: u32,
    fb_id: u32,
    x: u32,
    y: u32,
    gamma_size: u32,
    mode_valid: u32,
    mode: ModeInfo,
}

const GETRESOURCES: u64 = iowr(0xA0, std::mem::size_of::<CardRes>());
const SETCRTC: u64 = iowr(0xA2, std::mem::size_of::<Crtc>());
const GETCONNECTOR: u64 = iowr(0xA7, std::mem::size_of::<GetConnector>());
const ADDFB: u64 = iowr(0xAE, std::mem::size_of::<FbCmd>());
const RMFB: u64 = iowr(0xAF, std::mem::size_of::<u32>());
const CREATE_DUMB: u64 = iowr(0xB2, std::mem::size_of::<CreateDumb>());
const MAP_DUMB: u64 = iowr(0xB3, std::mem::size_of::<MapDumb>());
const DESTROY_DUMB: u64 = iowr(0xB4, std::mem::size_of::<u32>());

const MODE_TYPE_PREFERRED: u32 = 1 << 3;
const CONNECTED: u32 = 1;

fn ioctl<T>(fd: BorrowedFd, req: u64, arg: &mut T) -> io::Result<()> {
    loop {
        // SAFETY: `arg` is the struct this request takes, valid for the kernel to read and write.
        let r = unsafe { libc::ioctl(fd.as_raw_fd(), req as _, arg as *mut T) };
        if r == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::EINTR | libc::EAGAIN)) {
            return Err(e);
        }
    }
}

/// The leased screen: its connector, the CRTC, and the mode to show it in.
pub struct Screen {
    pub connector: u32,
    pub crtc: u32,
    pub mode: ModeInfo,
}

/// What the lease holds: its connected connector and its CRTC, the preferred mode.
pub fn screen(fd: BorrowedFd) -> io::Result<Screen> {
    let mut res = CardRes::default();
    ioctl(fd, GETRESOURCES, &mut res)?;
    let mut crtcs = vec![0u32; res.count_crtcs as usize];
    let mut conns = vec![0u32; res.count_connectors as usize];
    let mut res2 = CardRes {
        crtc_id_ptr: crtcs.as_mut_ptr() as u64,
        connector_id_ptr: conns.as_mut_ptr() as u64,
        count_crtcs: res.count_crtcs,
        count_connectors: res.count_connectors,
        ..Default::default()
    };
    ioctl(fd, GETRESOURCES, &mut res2)?;
    crtcs.truncate(res2.count_crtcs.min(res.count_crtcs) as usize);
    conns.truncate(res2.count_connectors.min(res.count_connectors) as usize);
    let crtc = *crtcs
        .first()
        .ok_or_else(|| io::Error::other("the lease holds no CRTC"))?;
    for id in conns {
        let mut c = GetConnector {
            connector_id: id,
            ..Default::default()
        };
        ioctl(fd, GETCONNECTOR, &mut c)?;
        if c.connection != CONNECTED || c.count_modes == 0 {
            continue;
        }
        let mut modes = vec![ModeInfo::default(); c.count_modes as usize];
        let mut c2 = GetConnector {
            connector_id: id,
            modes_ptr: modes.as_mut_ptr() as u64,
            count_modes: c.count_modes,
            ..Default::default()
        };
        ioctl(fd, GETCONNECTOR, &mut c2)?;
        modes.truncate(c2.count_modes.min(c.count_modes) as usize);
        let mode = modes
            .iter()
            .find(|m| m.kind & MODE_TYPE_PREFERRED != 0)
            .or(modes.first())
            .copied()
            .ok_or_else(|| io::Error::other("the screen has no mode"))?;
        return Ok(Screen {
            connector: id,
            crtc,
            mode,
        });
    }
    Err(io::Error::other("the lease holds no connected screen"))
}

/// A dumb buffer on the screen: `paint` fills its XRGB8888 pixels (width, height, stride), then it
/// is shown until `hold` returns; then everything goes.
pub fn show(
    fd: BorrowedFd,
    s: &Screen,
    paint: impl FnOnce(&mut [u8], i32, i32, i32) -> Result<(), String>,
    hold: impl FnOnce(),
) -> Result<(), String> {
    let (w, h) = (s.mode.hdisplay as u32, s.mode.vdisplay as u32);
    let mut dumb = CreateDumb {
        width: w,
        height: h,
        bpp: 32,
        ..Default::default()
    };
    ioctl(fd, CREATE_DUMB, &mut dumb).map_err(|e| format!("dumb buffer: {e}"))?;
    let destroy = |mut handle: u32| {
        let _ = ioctl(fd, DESTROY_DUMB, &mut handle);
    };
    let mut map = MapDumb {
        handle: dumb.handle,
        ..Default::default()
    };
    if let Err(e) = ioctl(fd, MAP_DUMB, &mut map) {
        destroy(dumb.handle);
        return Err(format!("mapping it: {e}"));
    }
    // SAFETY: mapping the buffer the kernel just made, at the offset it gave, its size.
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            dumb.size as usize,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd.as_raw_fd(),
            map.offset as libc::off_t,
        )
    };
    if ptr == libc::MAP_FAILED {
        destroy(dumb.handle);
        return Err(format!("mapping it: {}", io::Error::last_os_error()));
    }
    // SAFETY: the mapping is `size` bytes, ours until munmap below.
    let pixels = unsafe { std::slice::from_raw_parts_mut(ptr.cast::<u8>(), dumb.size as usize) };
    let result = (|| {
        paint(pixels, w as i32, h as i32, dumb.pitch as i32)?;
        let mut fb = FbCmd {
            width: w,
            height: h,
            pitch: dumb.pitch,
            bpp: 32,
            depth: 24,
            handle: dumb.handle,
            ..Default::default()
        };
        ioctl(fd, ADDFB, &mut fb).map_err(|e| format!("framebuffer: {e}"))?;
        let mut conn = s.connector;
        let mut set = Crtc {
            set_connectors_ptr: &mut conn as *mut u32 as u64,
            count_connectors: 1,
            crtc_id: s.crtc,
            fb_id: fb.fb_id,
            mode_valid: 1,
            mode: s.mode,
            ..Default::default()
        };
        let shown = ioctl(fd, SETCRTC, &mut set).map_err(|e| format!("showing it: {e}"));
        if shown.is_ok() {
            hold();
            // off again: the screen is free, as it was
            let mut off = Crtc {
                crtc_id: s.crtc,
                ..Default::default()
            };
            let _ = ioctl(fd, SETCRTC, &mut off);
        }
        let mut id = fb.fb_id;
        let _ = ioctl(fd, RMFB, &mut id);
        shown
    })();
    // SAFETY: the mapping made above, not used after this.
    unsafe { libc::munmap(ptr, dumb.size as usize) };
    destroy(dumb.handle);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ioctls_are_the_kernels() {
        // drm_mode.h's sizes, and two numbers as libdrm has them
        assert_eq!(std::mem::size_of::<ModeInfo>(), 68);
        assert_eq!(std::mem::size_of::<CardRes>(), 64);
        assert_eq!(std::mem::size_of::<GetConnector>(), 80);
        assert_eq!(std::mem::size_of::<Crtc>(), 104);
        assert_eq!(GETRESOURCES, 0xC04064A0);
        assert_eq!(SETCRTC, 0xC06864A2);
    }
}
