//! Optional ASI loader bridge (`VICTORY_ASI_LOADER=1`), off by default.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

type LoaderFn = unsafe extern "C" fn();

pub struct AsiLoader {
    module: HMODULE,
    init: Option<LoaderFn>,
    tick: Option<extern "C" fn()>,
    shutdown: Option<LoaderFn>,
}

// SAFETY: `AsiLoader` owns the loaded DLL handle and function pointers for the process lifetime.
unsafe impl Send for AsiLoader {}

fn resolve_fn<T>(module: HMODULE, name: &[u8]) -> Option<T> {
    // SAFETY: `module` is a valid loaded HMODULE and `name` is NUL-terminated.
    let addr = unsafe { GetProcAddress(module, name.as_ptr()) }?;
    // SAFETY: caller matches the exported C function signature.
    Some(unsafe { std::mem::transmute_copy(&addr) })
}

/// Loads `asi_loader.dll` from `game_dir` when `VICTORY_ASI_LOADER=1` is set.
/// Returns `None` when unset or if the DLL cannot be loaded.
pub fn load_from_env(game_dir: &Path) -> Option<AsiLoader> {
    if !std::env::var_os("VICTORY_ASI_LOADER").is_some_and(|v| v == "1") {
        return None;
    }
    let path = game_dir.join("asi_loader.dll");
    let wide: Vec<u16> = OsStr::new(&path).encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is a valid NUL-terminated UTF-16 path.
    let module = unsafe { LoadLibraryW(wide.as_ptr()) };
    if module.is_null() {
        tracing::warn!(path = %path.display(), "VICTORY_ASI_LOADER=1: failed to load asi_loader.dll");
        return None;
    }
    let init = resolve_fn::<LoaderFn>(module, b"gta6_asi_loader_init\0");
    let tick = resolve_fn::<extern "C" fn()>(module, b"gta6_asi_loader_tick\0");
    let shutdown = resolve_fn::<LoaderFn>(module, b"gta6_asi_loader_shutdown\0");
    tracing::info!(
        path = %path.display(),
        has_init = init.is_some(),
        has_tick = tick.is_some(),
        has_shutdown = shutdown.is_some(),
        "VICTORY_ASI_LOADER=1: loaded asi_loader.dll"
    );
    Some(AsiLoader {
        module,
        init,
        tick,
        shutdown,
    })
}

impl AsiLoader {
    pub fn init(&self) {
        if let Some(f) = self.init {
            // SAFETY: `gta6_asi_loader_init` is an `extern "C" fn()` exported by `asi_loader.dll`.
            unsafe { f() };
        }
    }

    pub fn tick_fn(&self) -> Option<extern "C" fn()> {
        self.tick
    }

    pub fn shutdown(&mut self) {
        if let Some(f) = self.shutdown.take() {
            // SAFETY: `gta6_asi_loader_shutdown` is an `extern "C" fn()` exported by `asi_loader.dll`.
            unsafe { f() };
        }
    }
}

impl Drop for AsiLoader {
    fn drop(&mut self) {
        self.shutdown();
        if !self.module.is_null() {
            // SAFETY: `self.module` was returned by `LoadLibraryW` and is freed once on drop.
            unsafe {
                FreeLibrary(self.module);
            }
            self.module = std::ptr::null_mut();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_when_env_unset() {
        if std::env::var_os("VICTORY_ASI_LOADER").is_none() {
            assert!(load_from_env(Path::new(".")).is_none());
        }
    }
}
