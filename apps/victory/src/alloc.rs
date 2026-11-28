//! The process's allocator: Windows' own heap, as before, or mimalloc
//! (`VICTORY_ALLOCATOR=mimalloc`; anything else or unset: Windows' heap).
//!
//! Why: the frame on a PC whose card waits for us is the submitting thread's
//! (`docs/findings.md`), and that thread and the threads it hands refreshes to
//! make and drop many small `Vec`s and map entries a frame. Windows' heap
//! takes a lock for them that every thread shares; mimalloc keeps a heap per
//! thread. What it moves here is measured in the frame-rate lines, not assumed.
//!
//! The choice is made at the first allocation of the process, before `main`,
//! from the environment the process started with, and never changes: a block
//! must go back to the allocator that made it. So the switch is set in the
//! shell or the launcher's environment, not with `--set` (that runs later),
//! and `victory play` keeps it (`play::KEPT`). Diagnostics builds have their
//! own counting allocator (`victory-gpu`'s `copystat`) and leave this out.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

const UNKNOWN: u8 = 0;
const WINDOWS: u8 = 1;
const MIMALLOC: u8 = 2;

static CHOSEN: AtomicU8 = AtomicU8::new(UNKNOWN);

/// The allocator in use, chosen on the first call. Two threads that both see
/// it unknown read the same environment and choose the same.
#[inline]
fn chosen() -> u8 {
    match CHOSEN.load(Relaxed) {
        UNKNOWN => {
            let picked = from_environment();
            match CHOSEN.compare_exchange(UNKNOWN, picked, Relaxed, Relaxed) {
                Ok(_) => picked,
                Err(earlier) => earlier,
            }
        }
        known => known,
    }
}

/// `VICTORY_ALLOCATOR`, read with no allocation (this runs inside one).
fn from_environment() -> u8 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetEnvironmentVariableW(name: *const u16, buffer: *mut u16, size: u32) -> u32;
    }
    const NAME: &[u8] = b"VICTORY_ALLOCATOR\0";
    let mut name = [0u16; 18];
    for (to, &from) in name.iter_mut().zip(NAME) {
        *to = u16::from(from);
    }
    let mut value = [0u16; 16];
    // SAFETY: a NUL-terminated name and a buffer of the length given.
    let n = unsafe { GetEnvironmentVariableW(name.as_ptr(), value.as_mut_ptr(), value.len() as u32) } as usize;
    // 0: unset; a length past the buffer: some other, longer value.
    if n == 0 || n >= value.len() {
        return WINDOWS;
    }
    let wanted = b"mimalloc";
    let same = n == wanted.len() && value[..n].iter().zip(wanted).all(|(&v, &w)| v < 128 && (v as u8).eq_ignore_ascii_case(&w));
    if same { MIMALLOC } else { WINDOWS }
}

/// The allocator's name, for the log.
pub(crate) fn name() -> &'static str {
    match chosen() {
        MIMALLOC => "mimalloc",
        _ => "windows",
    }
}

pub(crate) struct Chosen;

// SAFETY: every call goes unchanged to one allocator, the same for the whole
// life of the process ([`chosen`]), so each block is freed where it was made.
unsafe impl GlobalAlloc for Chosen {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        unsafe {
            if chosen() == MIMALLOC { mimalloc::MiMalloc.alloc(layout) } else { System.alloc(layout) }
        }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        unsafe {
            if chosen() == MIMALLOC { mimalloc::MiMalloc.alloc_zeroed(layout) } else { System.alloc_zeroed(layout) }
        }
    }

    #[inline]
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract, passed on, to the allocator that made it.
        unsafe {
            if chosen() == MIMALLOC { mimalloc::MiMalloc.dealloc(at, layout) } else { System.dealloc(at, layout) }
        }
    }

    #[inline]
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller's contract, passed on, to the allocator that made it.
        unsafe {
            if chosen() == MIMALLOC { mimalloc::MiMalloc.realloc(at, layout, size) } else { System.realloc(at, layout, size) }
        }
    }
}
