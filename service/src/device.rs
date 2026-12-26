//! MiSTer memory: the framebuffer page the FPGA shows and the scaler's copy of
//! the game frame. The only module with unsafe code.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::ptr;

use crate::canvas::{Image, Rect};

/// Pages 1 and 2 of the framebuffer area in Main_MiSTer's video.cpp. Page 0 is the
/// Linux console, and some cores use what comes after them.
const PAGE_BYTES: usize = 1920 * 1080 * 4;
const PAGES: usize = 0x2200_0000 + PAGE_BYTES;
const PAGES_BYTES: usize = 2 * PAGE_BYTES;
/// Main_MiSTer's scaler.h.
const SCALER: usize = 0x2000_0000;
const SCALER_BYTES: usize = 2048 * 1024 * 3;

struct Mapping {
    at: *mut u8,
    len: usize,
}

impl Mapping {
    fn new(memory: &File, address: usize, len: usize) -> io::Result<Mapping> {
        // SAFETY: a fresh shared mapping of physical memory outside Linux's RAM.
        let at = unsafe {
            libc::mmap(
                ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                memory.as_raw_fd(),
                address as libc::off_t,
            )
        };
        if at == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Mapping { at: at.cast(), len })
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: `at` and `len` come from mmap.
        unsafe { libc::munmap(self.at.cast(), self.len) };
    }
}

pub struct Device {
    pages: Mapping,
    scaler: Mapping,
    /// Tells when a frame starts.
    console: Option<File>,
}

impl Device {
    pub fn open() -> io::Result<Device> {
        let memory = OpenOptions::new().read(true).write(true).custom_flags(libc::O_SYNC).open("/dev/mem")?;
        Ok(Device {
            pages: Mapping::new(&memory, PAGES, PAGES_BYTES)?,
            scaler: Mapping::new(&memory, SCALER, SCALER_BYTES)?,
            console: File::open("/dev/fb0").ok(),
        })
    }

    /// How many lines of this width there are.
    pub fn lines(&self, w: i32) -> i32 {
        (self.pages.len / 4) as i32 / w.max(1)
    }

    /// Waits for the start of the next frame.
    pub fn wait_frame(&self) {
        const FBIO_WAITFORVSYNC: u32 = 0x4004_4620;
        let zero = 0u32;
        // SAFETY: the request reads one u32.
        let waited = self
            .console
            .as_ref()
            .is_some_and(|c| unsafe { libc::ioctl(c.as_raw_fd(), FBIO_WAITFORVSYNC as _, &zero) } == 0);
        if !waited {
            std::thread::sleep(crate::slide::FRAME);
        }
    }

    /// Copies parts of the canvas, whose first line goes to the line `top`.
    pub fn present(&self, canvas: &Image, top: i32, damage: &[Rect]) {
        if top < 0 || top + canvas.h > self.lines(canvas.w) {
            return;
        }
        for r in damage.iter().map(|r| r.intersect(&canvas.rect())).filter(|r| !r.is_empty()) {
            for y in r.y..r.y + r.h {
                let row = canvas.row(y, r.x, r.w);
                let offset = ((top + y) * canvas.w + r.x) as usize * 4;
                // SAFETY: the row ends inside the canvas, which fits in the pages from `top`.
                unsafe { copy_out(row, self.pages.at.add(offset).cast()) };
            }
        }
    }

    /// The last frame the core drew, or None when the header makes no sense.
    pub fn capture(&self) -> Option<Image> {
        let mut header = [0u8; 16];
        self.read(0, &mut header)?;
        let word = |i: usize| u16::from_be_bytes([header[i], header[i + 1]]) as usize;
        let (start, w, h, stride) = (word(2), word(6), word(8), word(10));
        if header[..2] != [1, 1] || w == 0 || h == 0 || w > 2048 || h > 2048 || stride < w * 3 {
            return None;
        }
        let mut px = Vec::with_capacity(w * h);
        let mut row = vec![0u8; w * 3];
        for y in 0..h {
            self.read(start + y * stride, &mut row)?;
            px.extend(row.as_chunks().0.iter().map(|&[r, g, b]| u32::from_be_bytes([0xFF, r, g, b])));
        }
        Some(Image { w: w as i32, h: h as i32, px })
    }

    fn read(&self, offset: usize, to: &mut [u8]) -> Option<()> {
        if offset + to.len() > self.scaler.len {
            return None;
        }
        // SAFETY: the range was just checked against the mapping.
        unsafe { ptr::copy_nonoverlapping(self.scaler.at.add(offset), to.as_mut_ptr(), to.len()) };
        Some(())
    }
}

/// Makes this thread give way to the ones that move the picture.
pub fn give_way() {
    // SAFETY: plain call. In Linux 0 is this thread, not the whole program.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
}

/// Copies a row to video memory. The page is mapped uncached, where each store
/// instruction is one bus transfer, so the widest one wins by far.
///
/// # Safety
/// `to` must be valid for `from.len()` pixels.
unsafe fn copy_out(from: &[u32], to: *mut u32) {
    #[cfg(not(target_arch = "arm"))]
    let done = 0;
    #[cfg(target_arch = "arm")]
    let done = {
        // Pixels until `to` is 64-byte aligned.
        let head = (to.align_offset(64)).min(from.len());
        for i in 0..head {
            to.add(i).write_volatile(from[i]);
        }
        let blocks = (from.len() - head) / 16;
        if blocks > 0 {
            std::arch::asm!(
                "2:",
                "pld [{src}, #128]",
                "vldmia {src}!, {{d0-d7}}",
                "vstmia {dst}!, {{d0-d7}}",
                "subs {n}, {n}, #1",
                "bne 2b",
                src = inout(reg) from.as_ptr().add(head) => _,
                dst = inout(reg) to.add(head) => _,
                n = inout(reg) blocks => _,
                out("d0") _, out("d1") _, out("d2") _, out("d3") _,
                out("d4") _, out("d5") _, out("d6") _, out("d7") _,
            );
        }
        head + blocks * 16
    };
    ptr::copy_nonoverlapping(from.as_ptr().add(done), to.add(done), from.len() - done);
}
