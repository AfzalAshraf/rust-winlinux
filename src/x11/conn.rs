//! A bound X11 connection with an attached MIT-SHM segment.
//!
//! The handle owns:
//! * the `RustConnection`,
//! * a System V shared-memory segment the X server can read into,
//! * a graphics context used by capture/input requests,
//! * the root window geometry and pixel layout.
//!
//! Dropping the handle detaches the SHM segment and releases the GC, so a
//! crashed session cannot leak shared memory.

use std::ptr;

use x11rb::connection::Connection;
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

use crate::error::{Error, Result};

/// Pixel packing of the root visual.
#[derive(Debug, Clone, Copy)]
pub struct PixelLayout {
    pub bits_per_pixel: u8,
    pub red_mask: u32,
    pub green_mask: u32,
    pub blue_mask: u32,
    pub red_shift: u8,
    pub green_shift: u8,
    pub blue_shift: u8,
}

/// A live X11 connection bound to one virtual display.
pub struct X11Handle {
    conn: RustConnection,
    pub screen_num: usize,
    pub root: xproto::Window,
    pub width: u16,
    pub height: u16,
    pub depth: u8,
    pixel: PixelLayout,
    shmseg: u32,
    shmid: libc::c_int,
    /// Stored as `usize` so the handle stays `Send + Sync` (raw pointers are
    /// neither). Cast back only when the segment is actually addressed.
    shm_ptr: usize,
    shm_size: usize,
    gc: xproto::Gcontext,
}

impl X11Handle {
    /// Connect to `:{display}` and attach a shared-memory capture buffer.
    pub fn connect(display: u32) -> Result<Self> {
        let dpy = format!(":{display}");
        let (conn, screen_num) = RustConnection::connect(Some(&dpy))?;

        let setup = conn.setup();
        let screen = &setup.roots[screen_num];
        let root = screen.root;
        let width = screen.width_in_pixels;
        let height = screen.height_in_pixels;
        let depth = screen.root_depth;
        let pixel = pixel_layout(setup, screen_num);

        // Allocate one segment large enough for a full 32-bit framebuffer.
        let bytes_per_pixel = (pixel.bits_per_pixel as usize).div_ceil(8).max(1);
        let shm_size = width as usize * height as usize * bytes_per_pixel;
        let shmid = unsafe {
            libc::shmget(
                libc::IPC_PRIVATE,
                shm_size,
                libc::IPC_CREAT | libc::IPC_EXCL | 0o600,
            )
        };
        if shmid < 0 {
            return Err(Error::internal(format!(
                "shmget({shm_size} bytes) failed: {}",
                std::io::Error::last_os_error()
            )));
        }

        let ptr = unsafe { libc::shmat(shmid, ptr::null(), 0) };
        if ptr as isize == -1 {
            let err = std::io::Error::last_os_error();
            unsafe {
                libc::shmctl(shmid, libc::IPC_RMID, ptr::null_mut());
            }
            return Err(Error::internal(format!("shmat failed: {err}")));
        }

        let shmseg = conn.generate_id()?;
        conn.shm_attach(shmseg, shmid as u32, false)?
            .check()?;
        conn.flush()?;

        let gc = conn.generate_id()?;
        conn.create_gc(gc, root, &xproto::CreateGCAux::new())?
            .check()?;

        Ok(Self {
            conn,
            screen_num,
            root,
            width,
            height,
            depth,
            pixel,
            shmseg,
            shmid,
            shm_ptr: ptr as usize,
            shm_size,
            gc,
        })
    }

    pub fn connection(&self) -> &RustConnection {
        &self.conn
    }

    pub fn pixel_layout(&self) -> PixelLayout {
        self.pixel
    }

    pub fn shm_segment(&self) -> u32 {
        self.shmseg
    }

    pub fn shm_ptr(&self) -> *const u8 {
        self.shm_ptr as *const u8
    }

    pub fn shm_size(&self) -> usize {
        self.shm_size
    }

    pub fn gc(&self) -> xproto::Gcontext {
        self.gc
    }
}

impl Drop for X11Handle {
    fn drop(&mut self) {
        let _ = self.conn.shm_detach(self.shmseg).and_then(|cookie| cookie.check());
        let _ = self.conn.free_gc(self.gc);
        unsafe {
            let buf: *mut libc::shmid_ds = ptr::null_mut();
            libc::shmctl(self.shmid, libc::IPC_RMID, buf);
            libc::shmdt(self.shm_ptr as *const core::ffi::c_void);
        }
    }
}

fn shift_of(mask: u32) -> u8 {
    if mask == 0 {
        0
    } else {
        mask.trailing_zeros() as u8
    }
}

fn pixel_layout(setup: &xproto::Setup, screen_num: usize) -> PixelLayout {
    let screen = &setup.roots[screen_num];
    let mut layout = PixelLayout {
        bits_per_pixel: 32,
        red_mask: 0x00ff_0000,
        green_mask: 0x0000_ff00,
        blue_mask: 0x0000_00ff,
        red_shift: 16,
        green_shift: 8,
        blue_shift: 0,
    };

    if let Some(format) = setup
        .pixmap_formats
        .iter()
        .find(|format| format.depth == screen.root_depth)
    {
        layout.bits_per_pixel = format.bits_per_pixel;
    }

    for depth in &screen.allowed_depths {
        if let Some(visual) = depth
            .visuals
            .iter()
            .find(|visual| visual.visual_id == screen.root_visual)
        {
            layout.red_mask = visual.red_mask;
            layout.green_mask = visual.green_mask;
            layout.blue_mask = visual.blue_mask;
            layout.red_shift = shift_of(visual.red_mask);
            layout.green_shift = shift_of(visual.green_mask);
            layout.blue_shift = shift_of(visual.blue_mask);
            break;
        }
    }

    layout
}
