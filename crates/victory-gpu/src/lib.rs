//! D3D12.X on host D3D12.
//!
//! D3D12.X records commands from code inlined into the title, which writes
//! packets into the command list while its put pointer is below a limit and
//! calls the list's method otherwise. Our lists keep the limits at zero, so
//! every command arrives here as a call, to be run on host D3D12. The
//! title's GPU addresses are CPU addresses (console memory is unified).
//!
//! [`device`] is the device object titles create, [`dxgi`] its adapter side,
//! [`resource`] heaps and resources, [`fence`] fences, [`queue`] command
//! queues, [`list`] command allocators and lists, [`descriptor`]
//! descriptor heaps, [`root`] root signatures, [`query`] query heaps,
//! [`signature`] command signatures, [`pipeline`] pipeline states,
//! [`frame`] frame pacing, [`object`] what all console graphics objects
//! share, [`console`] which console model the title sees. Planned:
//! `present` (swap chain).

#[cfg(windows)]
mod ambient;
#[cfg(windows)]
mod aspect;
#[cfg(all(windows, feature = "diagnostics"))]
mod capture;
#[cfg(windows)]
mod compose;
pub mod console;
#[cfg(all(windows, feature = "diagnostics"))]
mod copystat;
#[cfg(all(windows, feature = "diagnostics"))]
mod faultbook;
#[cfg(windows)]
mod cores;
pub mod descriptor;
pub mod device;
#[cfg(windows)]
mod draw;
pub mod dxgi;
#[cfg(windows)]
mod external;
pub mod fence;
pub mod frame;
#[cfg(all(windows, feature = "diagnostics"))]
mod book;
#[cfg(windows)]
mod heap_marks;
pub mod hdr;
#[cfg(windows)]
mod host;
/// The F1 settings menu is shown (`host/menu.rs`): the title gets no keyboard meanwhile
/// (read by the input module).
pub static SETTINGS_MENU_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Accumulated vertical mouse-wheel delta while [`SETTINGS_MENU_OPEN`] is true.
pub static MENU_WHEEL_DELTA: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// The keys of the keyboard's stand-in gamepad, which the F1 menu changes.
pub mod keybinds;
#[cfg(windows)]
mod indirect;
#[cfg(windows)]
mod inplace;
#[cfg(windows)]
mod port;
#[cfg(windows)]
mod land;
pub mod list;
#[cfg(windows)]
pub mod loading;
pub mod object;
pub mod pipeline;
#[cfg(windows)]
mod picked;
#[cfg(windows)]
mod pool;
#[cfg(all(windows, feature = "diagnostics"))]
mod popwatch;
#[cfg(windows)]
mod primitive;
pub mod query;
pub mod queue;
#[cfg(all(windows, feature = "diagnostics"))]
pub mod replay;
#[cfg(windows)]
mod residency;
pub mod resource;
pub mod root;
#[cfg(windows)]
mod safecopy;
#[cfg(windows)]
mod sampler;
#[cfg(windows)]
pub mod shader_cache;
#[cfg(windows)]
mod memory;
#[cfg(windows)]
mod shadow;
#[cfg(windows)]
mod tiles;
pub mod signature;
#[cfg(windows)]
pub mod streamline;
mod switch;
#[cfg(all(windows, feature = "diagnostics"))]
mod ab;
#[cfg(windows)]
mod tdr;
#[cfg(windows)]
mod texture;
pub mod timeline;
#[cfg(windows)]
pub mod titlewrite;
#[cfg(windows)]
mod upload;
pub mod upscale;
#[cfg(windows)]
mod watch;
#[cfg(windows)]
mod texback;

#[cfg(windows)]
pub use host::on_failure;

/// Whether `switch` is on now, if it is one of those `VICTORY_AB` turns on and
/// off while the title runs (`ab`).
#[cfg(all(windows, feature = "diagnostics"))]
pub fn switched(switch: &str) -> Option<bool> {
    ab::pick(switch)
}

/// What the frame is at (`copystat::phase`), for the sampling profiler.
#[cfg(all(windows, feature = "diagnostics"))]
pub fn frame_phase() -> u32 {
    copystat::phase()
}

/// Host CPU, memory and primary DXGI adapter properties read once by the
/// launcher (`victory play`) before switches are put into the environment.
#[cfg(windows)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostHardware {
    pub logical_cpus: usize,
    pub dual_ccd: bool,
    pub ram_mib: u64,
    pub vram_mib: u64,
    pub gpu_name: String,
}

/// Probes [`HostHardware`] without creating a D3D12 device.
#[cfg(windows)]
pub fn probe_host_hardware() -> HostHardware {
    let (gpu_name, vram_mib) = streamline::primary_adapter_vram_mib().unwrap_or_default();
    HostHardware {
        logical_cpus: std::thread::available_parallelism().map_or(0, |n| n.get()),
        dual_ccd: cores::has_dual_ccd(),
        ram_mib: residency::total_ram_mib(),
        vram_mib,
        gpu_name,
    }
}

/// Frames the title has begun (its frame waits that ended), for logs.
pub fn frames_begun() -> u64 {
    frame::current()
}

/// Re-reads `VICTORY_UPSCALER`, `VICTORY_SHARPEN`, and `VICTORY_CLARITY` so
/// live menu changes apply immediately.
pub fn sync_upscale_env() {
    upscale::sync_env();
}

/// Re-reads live environment variables for ambient, upscale, RT preset, and pipeline passes.
#[cfg(windows)]
pub fn sync_env() {
    pipeline::sync_rt_preset();
    ambient::sync_env();
    upscale::sync_env();
}

#[cfg(windows)]
static PRESENT_TICK: std::sync::atomic::AtomicPtr<()> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

/// Registers an optional callback invoked once per presented frame (`VICTORY_ASI_LOADER=1`).
#[cfg(windows)]
pub fn set_present_tick(cb: Option<extern "C" fn()>) {
    let ptr = cb.map_or(std::ptr::null_mut(), |f| f as *mut ());
    PRESENT_TICK.store(ptr, std::sync::atomic::Ordering::Release);
}

#[cfg(windows)]
pub(crate) fn run_present_tick() {
    let ptr = PRESENT_TICK.load(std::sync::atomic::Ordering::Acquire);
    if !ptr.is_null() {
        // SAFETY: `set_present_tick` only stores `None` or a valid `extern "C" fn()` pointer.
        let cb: extern "C" fn() = unsafe { std::mem::transmute(ptr) };
        cb();
    }
}
#[cfg(windows)]
pub use inplace::{title_memory_freeing, title_memory_section, title_memory_section_gone, title_memory_view};
#[cfg(windows)]
pub use memory::{structure_copied, structure_extent, structure_extent_from};
#[cfg(windows)]
pub use shadow::title_memory_write_combined;
#[cfg(windows)]
pub use watch::{
    SoftViews, kernel_writing, soft_view_guards, title_memory_allocated, title_memory_freed, title_memory_made_real,
    title_memory_reading, title_memory_remapped, title_memory_remapping, title_memory_splitting, title_memory_unmapping,
    title_memory_written, use_lazy_views, use_soft_views, writing as kernel_will_write,
};
