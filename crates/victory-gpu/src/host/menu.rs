//! The F1 settings and fullscreen live-tuning overlay.
//!
//! F1 shows and hides the menu while our window has focus. When opened, mouse
//! capture unlocks automatically so both mouse (hover, left/right click, wheel)
//! and keyboard (Up/Down, Left/Right, Tab/Q/E or 1..5 for categories, PgUp/PgDn,
//! Enter, Esc) work cleanly in fullscreen and windowed mode.
//!
//! `VICTORY_AMBIENT*`, `VICTORY_SKIP_*`, `VICTORY_FULLSCREEN`, `VICTORY_MENU_FRAMEGEN`,
//! `VICTORY_FPS_LINE`, `VICTORY_PANEL`, `VICTORY_MOUSE_CAPTURE`, `VICTORY_IME_ENGLISH`,
//! and all `KEY_*` bindings take effect LIVE without restarting. Other switches
//! save to `VICTORY_MENU_FILE` for the next start ("SAVE AND RESTART").

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;
use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ScreenToClient,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_HOME, VK_LBUTTON, VK_LEFT, VK_MENU,
    VK_NEXT, VK_PRIOR, VK_RBUTTON, VK_RETURN, VK_RIGHT, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowLongW,
    GetWindowRect, GetWindowThreadProcessId, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER,
    SetWindowLongW, SetWindowPos, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_EX_STATICEDGE,
    WS_EX_WINDOWEDGE, WS_OVERLAPPEDWINDOW, WS_POPUP,
};

use super::font::{colours, glyph};
use super::{Host, HostList, transition};
use crate::keybinds::{self, BINDS};

const GLYPH: (u32, u32) = (5, 7);
const CELL: (u32, u32) = (6, 9);
/// Expanded tabbed panel geometry (1x texture: 480x237 RGBA8, ~455 KiB).
const COLUMNS: u32 = 78;
const ROWS: usize = 18;
const LINES: u32 = ROWS as u32 + 7;
const RIM: u32 = 6;
const TEX_W: u32 = COLUMNS * CELL.0 + 2 * RIM;
const TEX_H: u32 = LINES * CELL.1 + 2 * RIM;
const UPLOADS: usize = 4;

/// Tab indices.
const TAB_LIGHT: usize = 0;
const TAB_SHADERS: usize = 1;
const TAB_DISPLAY: usize = 2;
const TAB_PERF: usize = 3;
const TAB_KEYS: usize = 4;

const TABS: [&str; 5] = [
    "LIGHT/SHADOW",
    "SHADERS/RT",
    "DISPLAY/DLSS",
    "PERF",
    "KEYBINDS",
];

/// A setting: category tab, env var, label, preset values, whether live, and footer hint.
struct Item {
    tab: usize,
    var: &'static str,
    label: &'static str,
    values: &'static [(&'static str, &'static str)],
    live: bool,
    help: &'static str,
}

const ON_UNSET: &[(&str, &str)] = &[("1", "ON"), ("", "OFF")];
const UNSET_ON: &[(&str, &str)] = &[("", "OFF"), ("1", "ON")];
const STAGES: &[(&str, &str)] = &[("2", "2"), ("1", "1"), ("0", "0 OFF")];

#[rustfmt::skip]
const ITEMS: &[Item] = &[
    // Tab 0: LIGHT & SHADOWS (all LIVE)
    Item {
        tab: TAB_LIGHT, var: "VICTORY_AMBIENT", label: "INDIRECT LIGHT (GI)",
        values: &[("0.8", "0.8"), ("1", "1.0"), ("1.2", "1.2"), ("1.5", "1.5"), ("0.6", "0.6"), ("0.4", "0.4"), ("constant:0.25", "CONST 0.25"), ("constant:0.4", "CONST 0.4"), ("", "OFF")],
        live: true,
        help: "OVERALL INDIRECT BOUNCE LIGHT LEVEL OR CONSTANT FALLBACK.",
    },
    Item {
        tab: TAB_LIGHT, var: "VICTORY_AMBIENT_TUNE", label: "GI BALANCE (ANTI-BLACK)",
        values: &[("1", "1 ON"), ("0.5", "0.5 SOFT"), ("1.5", "1.5 STRONG"), ("", "OFF")],
        live: true,
        help: "PREVENTS BLACK CORNERS, OVEREXPOSED ROOMS, AND SLOW ADAPTATION.",
    },
    Item {
        tab: TAB_LIGHT, var: "VICTORY_AMBIENT_SHADE", label: "CREASE SHADOWS (AO)",
        values: &[("1,0.6", "DEFAULT 1 / 0.6M"), ("0,0.6", "OFF"), ("0.5,0.4", "LIGHT 0.5 / 0.4M"), ("1.4,0.8", "DEEP 1.4 / 0.8M"), ("1.8,1.1", "HEAVY 1.8 / 1.1M"), ("2.0,1.5", "WIDE 2.0 / 1.5M")],
        live: true,
        help: "CONTACT AMBIENT OCCLUSION STRENGTH AND RADIUS IN METRES.",
    },
    Item {
        tab: TAB_LIGHT, var: "VICTORY_AMBIENT_SHADOW_FLOOR", label: "SHADOW CREASE FLOOR",
        values: &[("", "DEFAULT (0.30)"), ("0.05", "0.05 DARK"), ("0.15", "0.15 DEEP"), ("0.30", "0.30 BALANCED"), ("0.45", "0.45 SOFT"), ("0.65", "0.65 LIGHT")],
        live: true,
        help: "MINIMUM LIGHT RETAINED INSIDE DEEP CREASES SO CORNERS STAY VISIBLE.",
    },
    Item {
        tab: TAB_LIGHT, var: "VICTORY_AMBIENT_CONTRAST", label: "DIRECTIONAL CONTRAST",
        values: &[("", "DEFAULT (1.2)"), ("0.6", "0.6 FLAT"), ("1.0", "1.0 SOFT"), ("1.2", "1.2 NATURAL"), ("1.7", "1.7 CRISP"), ("2.2", "2.2 DRAMATIC")],
        live: true,
        help: "CONTRAST BETWEEN LIT AND SHADOWED FACING NORMALS.",
    },
    Item {
        tab: TAB_LIGHT, var: "VICTORY_AMBIENT_DARK_FLOOR", label: "DARK ROOM LIFT",
        values: &[("", "DEFAULT"), ("0", "0 PURE BLACK"), ("0.002", "0.002 SUBTLE"), ("0.004", "0.004 BALANCED"), ("0.008", "0.008 BRIGHT"), ("0.015", "0.015 HIGH")],
        live: true,
        help: "MINIMUM INDIRECT BOUNCE FLOOR IN UNLIT INTERIORS AND NIGHT ALLEYS.",
    },
    Item {
        tab: TAB_LIGHT, var: "VICTORY_AMBIENT_ONCE", label: "ONE-BOUNCE MODE",
        values: UNSET_ON,
        live: true,
        help: "COUNTS ONLY TITLE LIGHT BOUNCES WITHOUT STAND-IN FEEDBACK.",
    },
    Item {
        tab: TAB_LIGHT, var: "VICTORY_AMBIENT_SPECULAR", label: "REFLECTION ESTIMATE",
        values: &[("1", "ON (1.0)"), ("0.6", "0.6"), ("1,0.25", "1.0 + 0.25 SKY"), ("0.7,0.4", "0.7 + 0.4 SKY"), ("", "OFF")],
        live: true,
        help: "ESTIMATES GLOSSY/WET REFLECTIONS WHEN RT STRUCTURES ARE OFF.",
    },
    Item {
        tab: TAB_LIGHT, var: "VICTORY_AMBIENT_SPECULAR_ALPHA", label: "ALPHA/WATER REFLECT",
        values: UNSET_ON,
        live: true,
        help: "INCLUDES TRANSPARENT LAYERS IN REFLECTIONS (MAY DARKEN WATER).",
    },
    Item {
        tab: TAB_LIGHT, var: "VICTORY_AMBIENT_AIR", label: "FOG / HAZE CAP",
        values: &[("1.5", "1.5 DEFAULT"), ("0.8", "0.8 CLEAR"), ("1", "1.0"), ("2", "2.0"), ("3", "3.0"), ("", "NONE")],
        live: true,
        help: "CAPS VOLUMETRIC FOG SCATTERING TO REMOVE INDOOR VEILS.",
    },

    // Tab 1: SHADERS & RT
    Item {
        tab: TAB_SHADERS, var: "VICTORY_RT_PRESET", label: "RAY TRACING TIER",
        values: &[("", "DEFAULT"), ("off", "OFF"), ("ultra_low", "ULTRA LOW"), ("low", "LOW"), ("medium", "MEDIUM"), ("high", "HIGH"), ("ultra", "ULTRA")],
        live: true,
        help: "SETS RT PASS TIER AND CADENCE (BVH NEEDS RT ENABLED AT STARTUP).",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_SKIP_RT_SHADOW", label: "SKIP RT SHADOW PASSES",
        values: UNSET_ON,
        live: true,
        help: "BYPASSES CS_RTSHADOWTRACE / LASER SHADOW COMPUTE DISPATCHES LIVE.",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_SKIP_VOLUMETRIC_RAYS", label: "SKIP VOLUMETRIC RAYMISS",
        values: UNSET_ON,
        live: true,
        help: "BYPASSES CS_RAYMISS_VOLUMETRICS FOG RAY DISPATCHES LIVE.",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_SKIP_HEAT_HAZE", label: "BYPASS HEAT HAZE PASS",
        values: UNSET_ON,
        live: true,
        help: "SKIPS HEAT-HAZE DRAW LIVE IF SHADER WAS COMPILED AT START.",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_SKIP_WATER_LIGHT", label: "BYPASS WATER VOLUMETRIC",
        values: UNSET_ON,
        live: true,
        help: "SKIPS TILED WATER VOLUME LIGHT LIVE IF ENABLED AT START.",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_LEAVE_OUT", label: "HEAT HAZE + DECAL DEFRAG",
        values: &[("02384a60fda6f2d0,731a39171b568298", "BOTH LEFT OUT"), ("02384a60fda6f2d0", "KEEP HEAT HAZE"), ("", "RUN ALL (SLOWER)")],
        live: false,
        help: "EXCLUDES SLOW DEFRAG (+11 MS) AND SMEARED HEAT-HAZE SHADERS.",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_WATER_LIGHT", label: "WATER LIGHT (32W)",
        values: &[("", "OFF (NO DARK BLOCKS)"), ("1", "ON (GREEN, BLOCKS)")],
        live: false,
        help: "ENABLES WAVE64 TILED WATER SHADERS ON NVIDIA 32-LANE GPUS.",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_EARLY_DEPTH", label: "EARLY DEPTH TEST",
        values: ON_UNSET,
        live: false,
        help: "KEEPS HARDWARE EARLY Z-TEST ON TRANSLATED PIXEL SHADERS.",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_SHADER_OPT", label: "SHADER COMPILER OPT",
        values: &[("", "DEFAULT"), ("127", "127 FULL"), ("63", "63 SAFE"), ("0", "0 NONE")],
        live: false,
        help: "CONTROLS LLVM/DXIL TRANSLATOR OPTIMIZATION PASSES ON SHADERS.",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_F16_NEAREST", label: "FP16 NEAREST ROUNDING",
        values: UNSET_ON,
        live: false,
        help: "ROUNDS 16-BIT FLOAT SHADER MATH TOWARD NEAREST EVEN.",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_FILTER_3D", label: "3D TEXTURE FILTER FIX",
        values: UNSET_ON,
        live: false,
        help: "SOFTWARE TRILINEAR INTERPOLATION FOR 3D VOLUME SHADER SAMPLES.",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_RT_RESOLVE", label: "RT RESOLVE SHADERS",
        values: UNSET_ON,
        live: false,
        help: "COMPILES CS_RAYTRACINGRESOLVE SHADERS (ONLY NEEDED WITH BVH).",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_ACTIVATE_RAYS", label: "RT ACTIVATE RAYS",
        values: UNSET_ON,
        live: false,
        help: "COMPILES CS_SCREENPROBES_ACTIVATERAYS (ONLY NEEDED WITH BVH).",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_BVH_BUILDER", label: "RAY TRACING (SLOW)",
        values: UNSET_ON,
        live: false,
        help: "RUNS GPU BVH ACCELERATION STRUCTURE BUILDER (EXPERIMENTAL).",
    },
    Item {
        tab: TAB_SHADERS, var: "VICTORY_RT_NATIVE", label: "RAY TRACING NATIVE",
        values: UNSET_ON,
        live: false,
        help: "ROUTES HLE BVH CALLS TO NATIVE HARDWARE PATH (UNTESTED).",
    },

    // Tab 2: DISPLAY & DLSS
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_FULLSCREEN", label: "FULLSCREEN (BORDERLESS)",
        values: UNSET_ON,
        live: true,
        help: "TOGGLES BORDERLESS FULLSCREEN ON CURRENT MONITOR LIVE (ALT+ENTER).",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_MENU_DLSS", label: "DLSS SUPER RESOLUTION",
        values: &[("quality", "QUALITY"), ("balanced", "BALANCED"), ("performance", "PERFORMANCE"), ("dlaa", "DLAA (NATIVE)"), ("off", "OFF")],
        live: false,
        help: "REPLACES FIDELITYFX UPSCALER WITH NVIDIA DLSS AT SELECTED QUALITY.",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_DLSS_PRESET", label: "DLSS MODEL PRESET",
        values: &[("", "DEFAULT"), ("k", "K (TRANSFORMER)"), ("j", "J"), ("m", "M"), ("l", "L")],
        live: false,
        help: "SELECTS SPECIFIC NVIDIA DLSS NETWORK MODEL PRESET.",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_MENU_FRAMEGEN", label: "DLSS FRAME GENERATION",
        values: &[("0", "OFF"), ("2", "2X"), ("3", "3X"), ("4", "4X"), ("5", "5X"), ("6", "6X (MOST)")],
        live: false,
        help: "MULTIPLIES PRESENTED FRAMES (LIVE WHEN STREAMLINE FG IS READY).",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_DLSS_RR", label: "RAY RECONSTRUCTION",
        values: UNSET_ON,
        live: false,
        help: "LOADS DLSS RAY RECONSTRUCTION PLUGIN BESIDE DLSS (DIAGNOSTIC).",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_UPSCALER", label: "UPSCALER ENGINE",
        values: &[("auto", "AUTO"), ("dlss", "NVIDIA DLSS"), ("lanczos", "LANCZOS-2 FLOW"), ("off", "OFF")],
        live: false,
        help: "SELECTS DLSS, LANCZOS-2 OR OFF (APPLIES ON NEXT START).",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_SHARPEN", label: "CAS SHARPENING",
        values: &[("", "OFF"), ("0.25", "25% LOW"), ("0.50", "50% BALANCED"), ("0.75", "75% CRISP"), ("1.0", "100% MAX")],
        live: true,
        help: "CONTRAST-ADAPTIVE SHARPENING PASS BEFORE OVERLAYS (0% TO 100%).",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_CLARITY", label: "LOCAL CLARITY",
        values: &[("", "OFF"), ("0.20", "20% SUBTLE"), ("0.45", "45% MEDIUM"), ("0.75", "75% STRONG")],
        live: true,
        help: "LOCAL CONTRAST ENHANCEMENT PASS BEFORE OVERLAYS.",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_MENU_FPS", label: "FRAME RATE CAP",
        values: &[("1000", "NONE"), ("120", "120"), ("60", "60"), ("30", "30 (THE GAME)")],
        live: false,
        help: "LIMITS OUTPUT FRAME PACING TO TARGET FPS.",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_MENU_CONSOLE", label: "CONSOLE PROFILE",
        values: &[("series-x", "SERIES X"), ("series-s", "SERIES S (FASTER)")],
        live: false,
        help: "SERIES S USES LOWER INTERNAL BUDGETS FOR FASTER 8GB PERFORMANCE.",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_MENU_RES", label: "SERIES X RESOLUTION",
        values: &[("1440", "2560X1440"), ("1080to1440", "1080P TO 1440P"), ("4k", "3840X2160"), ("wide", "5120X1440 (32:9)"), ("ultrawide", "3440X1440 (21:9)")],
        live: false,
        help: "SETS RENDER AND OUTPUT TARGET RESOLUTION WHEN USING SERIES X.",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_UI_LETTERBOX", label: "WIDE UI ASPECT",
        values: &[("", "16:9 CENTERED"), ("0", "STRETCHED"), ("16x9", "16:9 CENTERED")],
        live: false,
        help: "KEEPS HUD INSIDE 16:9 BAND OR STRETCHES ON ULTRAWIDE SCREENS.",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_HDR", label: "HDR10 OUTPUT",
        values: UNSET_ON,
        live: false,
        help: "ENABLES 10-BIT PQ HDR OUTPUT WHEN WINDOWS HDR IS ACTIVE.",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_HDR_WHITE", label: "HDR PAPER WHITE (NITS)",
        values: &[("", "203"), ("120", "120"), ("160", "160"), ("250", "250"), ("300", "300")],
        live: false,
        help: "SDR UI AND MENU BRIGHTNESS LEVEL IN NITS FOR HDR10 MODE.",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_FPS_LINE", label: "FPS COUNTER HUD",
        values: &[("1", "ON"), ("0", "OFF")],
        live: true,
        help: "SHOWS COMPACT FPS AND STREAMING STATUS IN TOP-LEFT CORNER.",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_PANEL", label: "STATS PANEL (F3)",
        values: &[("0", "OFF"), ("1", "ON")],
        live: true,
        help: "SHOWS DETAILED VRAM/TEXTURE/GPU DIAGNOSTIC BOX ON SCREEN.",
    },
    Item {
        tab: TAB_DISPLAY, var: "VICTORY_REFLEX", label: "NVIDIA REFLEX",
        values: &[("", "OFF"), ("on", "ON"), ("boost", "ON + BOOST")],
        live: false,
        help: "LOW-LATENCY QUEUE PACING THROUGH STREAMLINE REFLEX.",
    },

    // Tab 3: PERFORMANCE & SYSTEM
    Item {
        tab: TAB_PERF, var: "VICTORY_MOUSE_CAPTURE", label: "MOUSE CAPTURE",
        values: UNSET_ON,
        live: true,
        help: "LOCKS CURSOR FOR IN-GAME CAMERA (AUTO-UNLOCKED WHILE MENU IS OPEN).",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_IME_ENGLISH", label: "ENGLISH KEYBOARD",
        values: UNSET_ON,
        live: true,
        help: "ACTIVATES EN-US LAYOUT WHEN GAME WINDOW RECEIVES FOCUS.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_WC_NO_BACK", label: "SKIP BIG COPY-BACKS",
        values: ON_UNSET,
        live: false,
        help: "AVOIDS EXPENSIVE GPU-TO-CPU WRITE-COMBINED READBACKS.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_SOFT_VIEWS", label: "SOFT VIEWS (NO STUTTER)",
        values: &[("copies", "ON"), ("", "OFF")],
        live: false,
        help: "KEEPS MEMORY-MAPPING VIEWS ON GPU WITHOUT WINDOWS CUT FREEZES.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_TEXTURE_NO_WAIT", label: "TEXTURE NO WAIT",
        values: ON_UNSET,
        live: false,
        help: "NEVER STALLS FRAME RENDERING ON PENDING STREAMING TEXTURES.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_RELAY", label: "GPU RELAY STAGE",
        values: STAGES,
        live: false,
        help: "BATCHES GPU COMMAND SUBMISSION ACROSS THREADS.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_CARD_STEPS", label: "CARD STEPS STAGE",
        values: STAGES,
        live: false,
        help: "PERFORMS SMALL MEMORY FILLS ON GPU INSTEAD OF WAITING.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_INDIRECT_BATCH", label: "INDIRECT BATCH STAGE",
        values: STAGES,
        live: false,
        help: "GROUPS EXECUTEINDIRECT ARGUMENTS INTO FEWER HOST CALLS.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_CARD_BUFFERS_MIN_KB", label: "CARD BUFFER THRESHOLD",
        values: &[("64", "64 KB"), ("1024", "1024 KB")],
        live: false,
        help: "MINIMUM BUFFER SIZE PROMOTED TO GPU-SIDE COMPARE/UPLOAD.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_PORT_CONSTANTS", label: "CONSTANTS HEAP IN PLACE",
        values: UNSET_ON,
        live: false,
        help: "KEEPS CONSTANT PORT HEAP IN SYSTEM MEMORY (SLOW ON DISCRETE GPU).",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_CCD_SPLIT", label: "DUAL-CCD L3 SPLIT",
        values: UNSET_ON,
        live: false,
        help: "PINS WORKERS PER CCD FOR RYZEN 9 / DUAL-CCD CPUS.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_VRAM_AUTO_TARGETS", label: "AUTO TARGET RESERVE",
        values: UNSET_ON,
        live: false,
        help: "AUTOMATICALLY ADJUSTS RENDER TARGET VRAM RESERVE ON 8GB GPUS.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_RESIDENT_CAP_PERCENT", label: "RESIDENT VRAM CAP",
        values: &[("", "OFF / AUTO"), ("80", "80%"), ("84", "84%"), ("88", "88%"), ("94", "94%")],
        live: false,
        help: "SHRINKS HOST TEXTURE POOL WHEN GPU RESIDENT MEMORY NEARS LIMIT.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_FAST_REFRESH", label: "FAST BUFFER REFRESH",
        values: UNSET_ON,
        live: false,
        help: "SKIPS RE-CHECKING CLEAN BUFFER PAGES AGAINST WRITE WATCH EPOCH.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_WATCH_COALESCE", label: "COALESCED WRITE WATCH",
        values: UNSET_ON,
        live: false,
        help: "COALESCES ADJACENT WRITE-WATCH QUERIES WITH NARROW LOCKS.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_CARD_STEPS_FAST", label: "FAST CARD STEPS",
        values: UNSET_ON,
        live: false,
        help: "COALESCES SMALL CARD FILLS AND CACHES MAPPED PAGE LOOKUPS.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_INCREMENTAL_SWEEP", label: "INCREMENTAL VRAM SWEEP",
        values: UNSET_ON,
        live: false,
        help: "BOUNDS PER-FRAME RESOURCE AGE SWEEP ON THE SUBMITTING THREAD.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_CACHE_RAW_VIEWS", label: "CACHE RAW SRV TWINS",
        values: UNSET_ON,
        live: false,
        help: "DEDUPLICATES PER-FRAME RAW BUFFER SRV DESCRIPTORS ON HOST HEAP.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_WIDE_SPIN", label: "WIDE WORKER SPIN (US)",
        values: &[("", "0 (SLEEP)"), ("50", "50 US"), ("100", "100 US")],
        live: false,
        help: "MICROSECONDS WIDE WORKERS SPIN BEFORE SLEEPING ON WORK.",
    },
    Item {
        tab: TAB_PERF, var: "VICTORY_DSTORAGE_CAP", label: "DSTORAGE WORKER CAP",
        values: UNSET_ON,
        live: false,
        help: "CAPS DIRECTSTORAGE DECOMPRESSION WORKERS TO AT MOST 8.",
    },
];

const ACTIONS: [&str; 4] = ["SAVE AND RESTART", "SAVE", "RESET DEFAULTS", "CLOSE"];

fn get(var: &str) -> String {
    std::env::var(var).unwrap_or_default()
}

fn live(item: &Item) -> bool {
    item.live || (item.var == "VICTORY_MENU_FRAMEGEN" && crate::streamline::framegen_live())
}

fn fps_line_on() -> &'static AtomicBool {
    static ON: OnceLock<AtomicBool> = OnceLock::new();
    ON.get_or_init(|| {
        AtomicBool::new(std::env::var_os("VICTORY_FPS_LINE").is_none_or(|v| v != "0"))
    })
}

fn fps_line() -> Option<String> {
    if !fps_line_on().load(Ordering::Relaxed) || super::panel::shown().load(Ordering::Relaxed) {
        return None;
    }
    let fps = f64::from(super::METER_FPS_TENTHS.load(Ordering::Relaxed)) / 10.0;
    if fps <= 0.0 {
        return None;
    }
    let mut line = match crate::streamline::shown_per_frame() {
        1 => format!("FPS: {fps:.1}"),
        per => format!("FPS: {fps:.1}  FG: {:.1}", fps * f64::from(per)),
    };
    let making = crate::pipeline::making();
    if making > 0 {
        line.push_str(&format!("\nSHADERS: {making}"));
    }
    line.push_str(&crate::loading::lines());
    Some(line)
}

fn index_of(item: &Item, value: &str) -> Option<usize> {
    item.values.iter().position(|(v, _)| *v == value)
}

static CAPTURE: AtomicBool = AtomicBool::new(false);
const CAPTURED: u16 = 0x100;

struct InputState {
    keys: Vec<u16>,
    clicks: Vec<(u16, i32, i32)>,
    move_pos: Option<(i32, i32)>,
}

fn input_state() -> &'static Mutex<InputState> {
    static INPUT: OnceLock<Mutex<InputState>> = OnceLock::new();
    INPUT.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("settings menu keys".into())
            .spawn(|| {
                const ALWAYS: [u16; 1] = [VK_F1];
                const OPEN_KEYS: [u16; 17] = [
                    VK_UP,
                    VK_DOWN,
                    VK_LEFT,
                    VK_RIGHT,
                    VK_RETURN,
                    VK_ESCAPE,
                    VK_TAB,
                    VK_PRIOR,
                    VK_NEXT,
                    VK_HOME,
                    VK_END,
                    b'Q' as u16,
                    b'E' as u16,
                    b'1' as u16,
                    b'2' as u16,
                    b'3' as u16,
                    b'4' as u16,
                ];
                let mut was_always = [false; ALWAYS.len()];
                let mut was_open = [false; OPEN_KEYS.len()];
                let mut was_5 = false;
                let mut was_alt_enter = false;
                let mut was_lmb = false;
                let mut was_rmb = false;
                let mut last_cursor: Option<(i32, i32)> = None;
                let mut all_was = [false; 256];
                let mut scanning = false;
                loop {
                    std::thread::sleep(Duration::from_millis(10));
                    let mut process = 0;
                    // SAFETY: plain queries; room for the answer.
                    let fg = unsafe {
                        let h = GetForegroundWindow();
                        GetWindowThreadProcessId(h, &mut process);
                        h
                    };
                    let ours = process == std::process::id();
                    let open = crate::SETTINGS_MENU_OPEN.load(Ordering::Relaxed);
                    for (i, &vk) in ALWAYS.iter().enumerate() {
                        // SAFETY: plain query.
                        let down = ours && unsafe { GetAsyncKeyState(i32::from(vk)) } < 0;
                        if down && !was_always[i] {
                            input_state()
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .keys
                                .push(vk);
                        }
                        was_always[i] = down;
                    }
                    // Alt+Enter toggles borderless fullscreen even if the menu is closed.
                    // SAFETY: plain virtual key queries.
                    let alt_down = ours && unsafe { GetAsyncKeyState(i32::from(VK_MENU)) } < 0;
                    // SAFETY: plain virtual key query.
                    let ret_down = ours && unsafe { GetAsyncKeyState(i32::from(VK_RETURN)) } < 0;
                    let alt_enter = alt_down && ret_down;
                    if alt_enter && !was_alt_enter {
                        input_state()
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .keys
                            .push(0x200);
                    }
                    was_alt_enter = alt_enter;

                    if ours && open {
                        for (i, &vk) in OPEN_KEYS.iter().enumerate() {
                            // Do not treat Alt+Enter as plain Enter.
                            if vk == VK_RETURN && alt_down {
                                was_open[i] = false;
                                continue;
                            }
                            // SAFETY: plain query.
                            let down = unsafe { GetAsyncKeyState(i32::from(vk)) } < 0;
                            if down && !was_open[i] {
                                input_state()
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .keys
                                    .push(vk);
                            }
                            was_open[i] = down;
                        }
                        // SAFETY: plain query for '5'.
                        let down_5 = unsafe { GetAsyncKeyState(i32::from(b'5')) } < 0;
                        if down_5 && !was_5 {
                            input_state()
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .keys
                                .push(u16::from(b'5'));
                        }
                        was_5 = down_5;

                        let mut pt = POINT::default();
                        // SAFETY: valid POINT and HWND; plain query on foreground window.
                        if unsafe { GetCursorPos(&mut pt) } != 0
                            && unsafe { ScreenToClient(fg, &mut pt) } != 0
                        {
                            let pos = (pt.x, pt.y);
                            // SAFETY: plain virtual key queries.
                            let lmb = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) } < 0;
                            // SAFETY: plain virtual key queries.
                            let rmb = unsafe { GetAsyncKeyState(i32::from(VK_RBUTTON)) } < 0;
                            let mut st = input_state().lock().unwrap_or_else(|e| e.into_inner());
                            if last_cursor != Some(pos) {
                                last_cursor = Some(pos);
                                st.move_pos = Some(pos);
                            }
                            if lmb && !was_lmb {
                                st.clicks.push((VK_LBUTTON, pos.0, pos.1));
                            }
                            if rmb && !was_rmb {
                                st.clicks.push((VK_RBUTTON, pos.0, pos.1));
                            }
                            was_lmb = lmb;
                            was_rmb = rmb;
                        }
                    } else {
                        was_open.fill(false);
                        was_5 = false;
                        was_lmb = false;
                        was_rmb = false;
                        last_cursor = None;
                    }

                    if ours && CAPTURE.load(Ordering::Relaxed) {
                        for vk in (0x08..=0xFE_u8).filter(|&vk| keybinds::usable(vk) || vk == 0x1B)
                        {
                            // SAFETY: plain query.
                            let down = unsafe { GetAsyncKeyState(i32::from(vk)) } < 0;
                            if scanning && down && !all_was[usize::from(vk)] {
                                input_state()
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .keys
                                    .push(CAPTURED | u16::from(vk));
                            }
                            all_was[usize::from(vk)] = down;
                        }
                        scanning = true;
                    } else {
                        scanning = false;
                    }
                }
            });
        Mutex::new(InputState {
            keys: Vec::new(),
            clicks: Vec::new(),
            move_pos: None,
        })
    })
}

const fn box_size(scale: u32) -> (u32, u32) {
    (TEX_W * scale, TEX_H * scale)
}

fn lit(lines: &[String], x: u32, y: u32) -> bool {
    let (Some(x), Some(y)) = (x.checked_sub(RIM), y.checked_sub(RIM)) else {
        return false;
    };
    if x % CELL.0 >= GLYPH.0 || y % CELL.1 >= GLYPH.1 || x / CELL.0 >= COLUMNS {
        return false;
    }
    let Some(&c) = lines
        .get((y / CELL.1) as usize)
        .and_then(|l| l.as_bytes().get((x / CELL.0) as usize))
    else {
        return false;
    };
    (glyph(c.to_ascii_uppercase())[(y % CELL.1) as usize] >> (GLYPH.0 - 1 - x % CELL.0)) & 1 != 0
}

fn painted(lines: &[String], scale: u32, colours: [&[u8]; 2], pitch: usize) -> Vec<u8> {
    let (width, height) = box_size(scale);
    let bytes = colours[0].len();
    let mut out = vec![0; pitch * height as usize];
    for y in 0..height / scale {
        let top = pitch * (y * scale) as usize;
        for x in 0..width / scale {
            let colour = colours[usize::from(lit(lines, x, y))];
            for i in 0..scale {
                let at = top + (x * scale + i) as usize * bytes;
                out[at..at + bytes].copy_from_slice(colour);
            }
        }
        for i in 1..scale as usize {
            out.copy_within(top..top + pitch, top + i * pitch);
        }
    }
    out
}

#[derive(Clone, Copy)]
struct RowPaint {
    selected: bool,
    header: bool,
    dim: bool,
    live_badge: bool,
    warn_badge: bool,
}

fn paint_menu_rgba(
    lines: &[String],
    styles: &[RowPaint],
    active_tab: usize,
    action_hl: Option<usize>,
    pitch: usize,
) -> Vec<u8> {
    let mut out = vec![0u8; pitch * TEX_H as usize];
    const BG: [u8; 4] = [13, 17, 25, 236];
    const BORDER: [u8; 4] = [64, 156, 255, 255];
    const SEL_BG: [u8; 4] = [28, 66, 114, 255];
    const HDR_BG: [u8; 4] = [19, 27, 40, 245];
    const FG_WHITE: [u8; 4] = [242, 246, 252, 255];
    const FG_CYAN: [u8; 4] = [96, 210, 255, 255];
    const FG_DIM: [u8; 4] = [145, 162, 188, 255];
    const FG_GREEN: [u8; 4] = [86, 211, 100, 255];
    const FG_AMBER: [u8; 4] = [245, 185, 66, 255];

    let tab_spans = tab_col_spans();
    let act_spans = action_col_spans();

    for y in 0..TEX_H {
        let row_top = y as usize * pitch;
        let line_idx = y.checked_sub(RIM).map(|yy| (yy / CELL.1) as usize);
        let style = line_idx
            .and_then(|i| styles.get(i))
            .copied()
            .unwrap_or(RowPaint {
                selected: false,
                header: false,
                dim: false,
                live_badge: false,
                warn_badge: false,
            });
        for x in 0..TEX_W {
            let border = x == 0 || y == 0 || x + 1 == TEX_W || y + 1 == TEX_H;
            let pixel = if border {
                BORDER
            } else {
                let mut bg = if style.selected {
                    SEL_BG
                } else if style.header {
                    HDR_BG
                } else {
                    BG
                };
                if let Some(col) = x.checked_sub(RIM).map(|xx| xx / CELL.0) {
                    if line_idx == Some(1)
                        && col >= tab_spans[active_tab].0
                        && col < tab_spans[active_tab].1
                    {
                        bg = SEL_BG;
                    }
                    if line_idx == Some(3 + ROWS + 2)
                        && let Some(a) = action_hl
                        && col >= act_spans[a].0
                        && col < act_spans[a].1
                    {
                        bg = SEL_BG;
                    }
                }
                if lit(lines, x, y) {
                    let col = x.checked_sub(RIM).map_or(0, |xx| xx / CELL.0);
                    if line_idx == Some(0)
                        || (line_idx == Some(1)
                            && col >= tab_spans[active_tab].0
                            && col < tab_spans[active_tab].1)
                    {
                        FG_CYAN
                    } else if line_idx == Some(3 + ROWS + 1) {
                        FG_CYAN
                    } else if style.warn_badge && col >= COLUMNS - 7 {
                        FG_AMBER
                    } else if style.live_badge && col >= COLUMNS - 7 {
                        FG_GREEN
                    } else if line_idx == Some(3 + ROWS + 3) && style.warn_badge {
                        FG_AMBER
                    } else if style.dim {
                        FG_DIM
                    } else {
                        FG_WHITE
                    }
                } else {
                    bg
                }
            };
            let at = row_top + x as usize * 4;
            out[at..at + 4].copy_from_slice(&pixel);
        }
    }
    out
}

const OVERLAY_HLSL: &str = r#"
#define RS "RootConstants(num32BitConstants=8, b0), DescriptorTable(SRV(t0), visibility=SHADER_VISIBILITY_PIXEL), StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_POINT, addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP)"
cbuffer Box : register(b0) {
    float4 rect;
    uint out_mode; // 0: SDR, 1: HDR10 PQ, 2: scRGB linear
    float paper_nits;
    float2 pad;
};
Texture2D<float4> ui : register(t0);
SamplerState pt : register(s0);

static const float m1 = 2610.0 / 16384.0;
static const float m2 = 2523.0 / 4096.0 * 128.0;
static const float c1 = 3424.0 / 4096.0;
static const float c2 = 2413.0 / 4096.0 * 32.0;
static const float c3 = 2392.0 / 4096.0 * 32.0;
static const float3x3 p709_to_p2020 = float3x3(
    0.6274039, 0.3292830, 0.0433131,
    0.0690973, 0.9195404, 0.0113623,
    0.0163914, 0.0880133, 0.8955953);

float3 pq_encode(float3 nits) {
    float3 p = pow(saturate(nits / 10000.0), m1);
    return pow((c1 + c2 * p) / (1.0 + c3 * p), m2);
}

float4 encode_ui(float4 sdr) {
    if (out_mode == 1) {
        float3 nits = mul(p709_to_p2020, pow(max(sdr.rgb, 0), 2.2) * paper_nits);
        return float4(pq_encode(nits), sdr.a);
    }
    if (out_mode == 2) {
        return float4(pow(max(sdr.rgb, 0), 2.2) * (paper_nits / 80.0), sdr.a);
    }
    return sdr;
}

struct V { float4 at : SV_Position; float2 uv : TEXCOORD0; };
[RootSignature(RS)]
V vs(uint id : SV_VertexID) {
    V v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.at = float4(v.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}

[RootSignature(RS)]
float4 ps(V v) : SV_Target {
    if (v.uv.x >= rect.x && v.uv.x <= rect.z && v.uv.y >= rect.y && v.uv.y <= rect.w) {
        float2 buv = (v.uv - rect.xy) / (rect.zw - rect.xy);
        return encode_ui(ui.SampleLevel(pt, buv, 0));
    }
    return encode_ui(float4(0.02, 0.03, 0.05, 0.72));
}
"#;

fn compile_overlay(
    entry: windows::core::PCSTR,
    target: windows::core::PCSTR,
) -> windows::core::Result<ID3DBlob> {
    let mut code: Option<ID3DBlob> = None;
    // SAFETY: static shader string and entry/target literals live across the call.
    unsafe {
        D3DCompile(
            OVERLAY_HLSL.as_ptr().cast(),
            OVERLAY_HLSL.len(),
            s!("menu_overlay"),
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            None,
        )?;
    }
    code.ok_or_else(windows::core::Error::empty)
}

struct Overlay {
    format: DXGI_FORMAT,
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    heap: ID3D12DescriptorHeap,
    tex: ID3D12Resource,
    uploads: Vec<(ID3D12Resource, *mut u8)>,
    pitch: u32,
    turn: usize,
    fresh: bool,
    used: bool,
}

// SAFETY: D3D12 objects are free-threaded and only driven under the presenter lock.
unsafe impl Send for Overlay {}

impl Overlay {
    fn new(host: &Host, format: DXGI_FORMAT) -> Option<Overlay> {
        let vs = compile_overlay(s!("vs"), s!("vs_5_1")).ok()?;
        let ps = compile_overlay(s!("ps"), s!("ps_5_1")).ok()?;
        let pitch = (TEX_W * 4).next_multiple_of(256);
        let bytes = u64::from(pitch) * u64::from(TEX_H);
        let uploads = (0..UPLOADS)
            .map(|_| host.upload_buffer(bytes))
            .collect::<Option<Vec<_>>>()?;
        let tex_heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let tex_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(TEX_W),
            Height: TEX_H,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            ..Default::default()
        };
        // SAFETY: creating self-contained UI root sig, PSO, descriptor heap, and texture.
        unsafe {
            let mut tex: Option<ID3D12Resource> = None;
            host.device
                .CreateCommittedResource(
                    &tex_heap,
                    D3D12_HEAP_FLAG_NONE,
                    &tex_desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut tex,
                )
                .ok()?;
            let tex = tex?;
            let heap: ID3D12DescriptorHeap = host
                .device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 1,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .ok()?;
            let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV {
                        MipLevels: 1,
                        ..Default::default()
                    },
                },
            };
            host.device.CreateShaderResourceView(
                Some(&tex),
                Some(&srv),
                heap.GetCPUDescriptorHandleForHeapStart(),
            );
            let vs_bytes =
                std::slice::from_raw_parts(vs.GetBufferPointer().cast::<u8>(), vs.GetBufferSize());
            let root: ID3D12RootSignature = host.device.CreateRootSignature(0, vs_bytes).ok()?;
            let mut pso_desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                VS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: vs.GetBufferPointer(),
                    BytecodeLength: vs.GetBufferSize(),
                },
                PS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: ps.GetBufferPointer(),
                    BytecodeLength: ps.GetBufferSize(),
                },
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                ..Default::default()
            };
            pso_desc.RTVFormats[0] = format;
            let rt = &mut pso_desc.BlendState.RenderTarget[0];
            rt.BlendEnable = true.into();
            rt.SrcBlend = D3D12_BLEND_SRC_ALPHA;
            rt.DestBlend = D3D12_BLEND_INV_SRC_ALPHA;
            rt.BlendOp = D3D12_BLEND_OP_ADD;
            rt.SrcBlendAlpha = D3D12_BLEND_ONE;
            rt.DestBlendAlpha = D3D12_BLEND_ZERO;
            rt.BlendOpAlpha = D3D12_BLEND_OP_ADD;
            rt.RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
            let pso: ID3D12PipelineState =
                host.device.CreateGraphicsPipelineState(&pso_desc).ok()?;
            Some(Overlay {
                format,
                root,
                pso,
                heap,
                tex,
                uploads,
                pitch,
                turn: 0,
                fresh: false,
                used: false,
            })
        }
    }

    fn write(
        &mut self,
        lines: &[String],
        styles: &[RowPaint],
        active_tab: usize,
        action_hl: Option<usize>,
    ) {
        let picture = paint_menu_rgba(lines, styles, active_tab, action_hl, self.pitch as usize);
        self.turn = (self.turn + 1) % UPLOADS;
        // SAFETY: mapped upload buffer matching `TEX_H * pitch`.
        unsafe {
            std::ptr::copy_nonoverlapping(
                picture.as_ptr(),
                self.uploads[self.turn].1,
                picture.len(),
            )
        };
        self.fresh = true;
    }

    fn record(
        &mut self,
        host: &Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        (width, height): (u32, u32),
        dst: (u32, u32, u32, u32),
    ) {
        let out_mode: u32 = if self.format == DXGI_FORMAT_R10G10B10A2_UNORM && crate::hdr::active()
        {
            1
        } else if self.format == DXGI_FORMAT_R16G16B16A16_FLOAT {
            2
        } else {
            0
        };
        let paper_nits = crate::hdr::paper_white_nits();
        let rect = [
            dst.0 as f32 / width.max(1) as f32,
            dst.1 as f32 / height.max(1) as f32,
            (dst.0 + dst.2) as f32 / width.max(1) as f32,
            (dst.1 + dst.3) as f32 / height.max(1) as f32,
        ];
        let words: [u32; 8] = [
            rect[0].to_bits(),
            rect[1].to_bits(),
            rect[2].to_bits(),
            rect[3].to_bits(),
            out_mode,
            paper_nits.to_bits(),
            0,
            0,
        ];
        // SAFETY: open command list, live resources, valid states (`back` in COPY_DEST on entry and exit).
        unsafe {
            if std::mem::take(&mut self.fresh) {
                if std::mem::replace(&mut self.used, true) {
                    list.ResourceBarrier(&[transition(
                        &self.tex,
                        D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    )]);
                }
                let src = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&self.uploads[self.turn].0),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                                Width: TEX_W,
                                Height: TEX_H,
                                Depth: 1,
                                RowPitch: self.pitch,
                            },
                        },
                    },
                };
                let to = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&self.tex),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        SubresourceIndex: 0,
                    },
                };
                list.CopyTextureRegion(&to, 0, 0, 0, &src, None);
                list.ResourceBarrier(&[transition(
                    &self.tex,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                )]);
            }
            list.ResourceBarrier(&[transition(
                back,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )]);
            let rtv = host.rtv(Some(back), None);
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            let vp = D3D12_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: width as f32,
                Height: height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            let sc = windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            };
            list.RSSetViewports(&[vp]);
            list.RSSetScissorRects(&[sc]);
            list.SetDescriptorHeaps(&[Some(self.heap.clone())]);
            list.SetGraphicsRootSignature(&self.root);
            list.SetPipelineState(&self.pso);
            list.SetGraphicsRoot32BitConstants(0, 8, words.as_ptr().cast(), 0);
            list.SetGraphicsRootDescriptorTable(1, self.heap.GetGPUDescriptorHandleForHeapStart());
            list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            list.DrawInstanced(3, 1, 0, 0);
            list.ResourceBarrier(&[transition(
                back,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
        }
    }
}

struct Buffers {
    format: DXGI_FORMAT,
    scale: u32,
    pitch: u32,
    uploads: Vec<(ID3D12Resource, *mut u8)>,
    card: ID3D12Resource,
    turn: usize,
    fresh: bool,
    used: bool,
}

// SAFETY: free-threaded resources written only under presenter lock.
unsafe impl Send for Buffers {}

impl Buffers {
    fn new(host: &Host, format: DXGI_FORMAT, scale: u32) -> Option<Buffers> {
        let (width, height) = box_size(scale);
        let pitch = (width * colours(format)?[0].len() as u32).next_multiple_of(256);
        let bytes = u64::from(pitch) * u64::from(height);
        let uploads = (0..UPLOADS)
            .map(|_| host.upload_buffer(bytes))
            .collect::<Option<Vec<_>>>()?;
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut card: Option<ID3D12Resource> = None;
        // SAFETY: plain default-heap buffer allocation.
        unsafe {
            host.device
                .CreateCommittedResource(
                    &heap,
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut card,
                )
                .ok()?;
        }
        Some(Buffers {
            format,
            scale,
            pitch,
            uploads,
            card: card?,
            turn: 0,
            fresh: false,
            used: false,
        })
    }

    fn write(&mut self, lines: &[String]) {
        let Some(colours) = colours(self.format) else {
            return;
        };
        let picture = painted(lines, self.scale, colours, self.pitch as usize);
        self.turn = (self.turn + 1) % UPLOADS;
        // SAFETY: mapped upload buffer matching size.
        unsafe {
            std::ptr::copy_nonoverlapping(
                picture.as_ptr(),
                self.uploads[self.turn].1,
                picture.len(),
            )
        };
        self.fresh = true;
    }
}

fn tab_bar_line() -> String {
    format!(
        " [1] {} [2] {} [3] {} [4] {} [5] {}",
        TABS[0], TABS[1], TABS[2], TABS[3], TABS[4]
    )
}

fn tab_col_spans() -> [(u32, u32); 5] {
    let bar = tab_bar_line();
    let mut spans = [(0u32, 0u32); 5];
    for (i, name) in TABS.iter().enumerate() {
        let pat = format!("[{}] {}", i + 1, name);
        if let Some(pos) = bar.find(&pat) {
            spans[i] = (pos as u32, (pos + pat.len()) as u32);
        }
    }
    spans
}

fn action_bar_line() -> String {
    format!(
        "   [ {} ]    [ {} ]    [ {} ]    [ {} ]",
        ACTIONS[0], ACTIONS[1], ACTIONS[2], ACTIONS[3]
    )
}

fn action_col_spans() -> [(u32, u32); 4] {
    let bar = action_bar_line();
    let mut spans = [(0u32, 0u32); 4];
    for (i, name) in ACTIONS.iter().enumerate() {
        let pat = format!("[ {} ]", name);
        if let Some(pos) = bar.find(&pat) {
            spans[i] = (pos as u32, (pos + pat.len()) as u32);
        }
    }
    spans
}

fn panel_dst_rect(width: u32, height: u32) -> (u32, u32, u32, u32) {
    let max_w = (width * 94 / 100).max(1);
    let max_h = (height * 92 / 100).max(1);
    let int_scale = (max_w / TEX_W).min(max_h / TEX_H);
    let (dw, dh) = if int_scale >= 1 {
        (TEX_W * int_scale, TEX_H * int_scale)
    } else {
        let ratio = (max_w as f32 / TEX_W as f32).min(max_h as f32 / TEX_H as f32);
        (
            ((TEX_W as f32 * ratio) as u32).max(1),
            ((TEX_H as f32 * ratio) as u32).max(1),
        )
    };
    let x = width.saturating_sub(dw) / 2;
    let y = height.saturating_sub(dh) / 2;
    (x, y, dw, dh)
}

/// Saved windowed position & style before switching to borderless fullscreen.
static WINDOWED_SAVE: Mutex<Option<(isize, RECT, u32, u32)>> = Mutex::new(None);
/// Coalesced pending fullscreen update so `Menu::frame` never blocks under `presenter.lock()`.
static FULLSCREEN_REQ: Mutex<Option<(usize, bool)>> = Mutex::new(None);
static FULLSCREEN_WORKER: std::sync::Once = std::sync::Once::new();

fn notify_cursor(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    // SAFETY: asynchronous message nudge (`WM_SETCURSOR` with HTCLIENT) on live HWND.
    unsafe {
        let h = hwnd.0 as windows_sys::Win32::Foundation::HWND;
        let _ = windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
            h,
            windows_sys::Win32::UI::WindowsAndMessaging::WM_SETCURSOR,
            h as usize,
            0x0200_0001,
        );
    }
}

fn apply_fullscreen_sync(h: windows_sys::Win32::Foundation::HWND, on: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::SWP_ASYNCWINDOWPOS;
    let key = h as isize;
    // SAFETY: valid top-level HWND on live window; Win32 style & size queries.
    unsafe {
        if on {
            let style = GetWindowLongW(h, GWL_STYLE) as u32;
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            if style & WS_POPUP == 0 {
                let mut rc = RECT::default();
                if GetWindowRect(h, &mut rc) != 0 {
                    *WINDOWED_SAVE.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some((key, rc, style, ex));
                }
            }
            let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let (x, y, w, ht) = if !mon.is_null() && GetMonitorInfoW(mon, &mut info) != 0 {
                let r = info.rcMonitor;
                (r.left, r.top, r.right - r.left, r.bottom - r.top)
            } else {
                (0, 0, 1920, 1080)
            };
            SetWindowLongW(
                h,
                GWL_STYLE,
                ((style & !WS_OVERLAPPEDWINDOW) | WS_POPUP) as i32,
            );
            SetWindowLongW(
                h,
                GWL_EXSTYLE,
                (ex & !(WS_EX_CLIENTEDGE
                    | WS_EX_WINDOWEDGE
                    | WS_EX_DLGMODALFRAME
                    | WS_EX_STATICEDGE)) as i32,
            );
            SetWindowPos(
                h,
                std::ptr::null_mut(),
                x,
                y,
                w,
                ht,
                SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            );
        } else {
            let saved = WINDOWED_SAVE
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .filter(|s| s.0 == key);
            if let Some((_, rc, style, ex)) = saved {
                SetWindowLongW(h, GWL_STYLE, style as i32);
                SetWindowLongW(h, GWL_EXSTYLE, ex as i32);
                SetWindowPos(
                    h,
                    std::ptr::null_mut(),
                    rc.left,
                    rc.top,
                    (rc.right - rc.left).max(640),
                    (rc.bottom - rc.top).max(360),
                    SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            } else {
                let style = (GetWindowLongW(h, GWL_STYLE) as u32 & !WS_POPUP) | WS_OVERLAPPEDWINDOW;
                SetWindowLongW(h, GWL_STYLE, style as i32);
                SetWindowPos(
                    h,
                    std::ptr::null_mut(),
                    80,
                    60,
                    1280,
                    720,
                    SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            }
        }
    }
}

fn apply_fullscreen(hwnd: HWND, on: bool) {
    if hwnd.0.is_null() {
        return;
    }
    *FULLSCREEN_REQ.lock().unwrap_or_else(|e| e.into_inner()) = Some((hwnd.0 as usize, on));
    FULLSCREEN_WORKER.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("victory-fullscreen".into())
            .spawn(|| {
                loop {
                    let next = FULLSCREEN_REQ
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take();
                    match next {
                        Some((raw, on)) => {
                            apply_fullscreen_sync(raw as windows_sys::Win32::Foundation::HWND, on);
                        }
                        None => std::thread::sleep(Duration::from_millis(25)),
                    }
                }
            });
    });
}

/// The menu of a presenter.
pub(super) struct Menu {
    values: Vec<String>,
    started: Vec<String>,
    tab: usize,
    /// Cursor inside active tab: `0..tab_len` for items/binds, `tab_len` for the action bar.
    at: usize,
    /// Highlighted button in the bottom action bar (`0..4`).
    action_at: usize,
    note: String,
    changed: bool,
    painted: Option<String>,
    buffers: Option<Buffers>,
    overlay: Option<Overlay>,
    overlay_failed: bool,
    failed: bool,
    capturing: Option<usize>,
    last_dst: (u32, u32, u32, u32),
    last_first: usize,
}

fn bind_at_row(tab: usize, pos: usize) -> Option<usize> {
    (tab == TAB_KEYS && pos < BINDS.len()).then_some(pos)
}

fn bound_key(j: usize, value: &str) -> u8 {
    keybinds::parse(value).unwrap_or(BINDS[j].default)
}

fn tab_indices(tab: usize) -> Vec<usize> {
    if tab == TAB_KEYS {
        (0..BINDS.len()).map(|j| ITEMS.len() + j).collect()
    } else {
        ITEMS
            .iter()
            .enumerate()
            .filter_map(|(i, item)| (item.tab == tab).then_some(i))
            .collect()
    }
}

impl Menu {
    pub(super) fn new() -> Menu {
        let _ = input_state();
        if std::env::var_os("VICTORY_MENU_OPEN").is_some_and(|v| v == "1") {
            crate::SETTINGS_MENU_OPEN.store(true, Ordering::Relaxed);
        }
        let values: Vec<String> = ITEMS
            .iter()
            .map(|i| i.var)
            .chain(BINDS.iter().map(|b| b.var))
            .map(get)
            .collect();
        Menu {
            started: values.clone(),
            values,
            tab: TAB_LIGHT,
            at: 0,
            action_at: 0,
            note: String::new(),
            changed: true,
            painted: None,
            buffers: None,
            overlay: None,
            overlay_failed: false,
            failed: false,
            capturing: None,
            last_dst: panel_dst_rect(1920, 1080),
            last_first: 0,
        }
    }

    fn open() -> bool {
        crate::SETTINGS_MENU_OPEN.load(Ordering::Relaxed)
    }

    fn tab_len(&self) -> usize {
        tab_indices(self.tab).len()
    }

    fn switch_tab(&mut self, tab: usize) {
        self.tab = tab % TABS.len();
        self.at = 0;
        self.stop_capture();
        self.note.clear();
        self.changed = true;
    }

    fn render_content(&mut self) -> (Vec<String>, Vec<RowPaint>, Option<usize>) {
        let row_map = tab_indices(self.tab);
        let len = row_map.len();
        let in_actions = self.at >= len;
        let item_at = if in_actions {
            len.saturating_sub(1)
        } else {
            self.at
        };
        let first = item_at
            .saturating_sub(ROWS / 2)
            .min(len.saturating_sub(ROWS));
        self.last_first = first;

        let mut out = Vec::with_capacity(LINES as usize);
        let mut styles = Vec::with_capacity(LINES as usize);

        out.push(
            " VICTORY CONTROL CENTER               F1/ESC:CLOSE  TAB/Q/E:TAB  MOUSE".to_owned(),
        );
        styles.push(RowPaint {
            selected: false,
            header: true,
            dim: false,
            live_badge: false,
            warn_badge: false,
        });

        out.push(tab_bar_line());
        styles.push(RowPaint {
            selected: false,
            header: true,
            dim: false,
            live_badge: false,
            warn_badge: false,
        });

        out.push("-".repeat(COLUMNS as usize));
        styles.push(RowPaint {
            selected: false,
            header: false,
            dim: true,
            live_badge: false,
            warn_badge: false,
        });

        for pos in first..(first + ROWS).min(len) {
            let selected = !in_actions && pos == self.at;
            let global = row_map[pos];
            if let Some(item) = ITEMS.get(global) {
                let value = &self.values[global];
                let shown = index_of(item, value).map_or_else(
                    || value.to_ascii_uppercase(),
                    |i| item.values[i].1.to_owned(),
                );
                let modified = *value != self.started[global];
                let is_live = live(item);
                let mark = if modified {
                    if is_live { "*LIVE" } else { "  *  " }
                } else if is_live {
                    " LIVE"
                } else {
                    "     "
                };
                let cursor = if selected { '>' } else { ' ' };
                let line = format!(" {cursor} {:<26} < {:<24} > {mark}", item.label, shown);
                out.push(line.chars().take(COLUMNS as usize).collect());
                styles.push(RowPaint {
                    selected,
                    header: false,
                    dim: false,
                    live_badge: is_live,
                    warn_badge: modified,
                });
            } else if let Some(j) = bind_at_row(self.tab, pos) {
                let shown = if self.capturing == Some(j) {
                    "PRESS A KEY (ESC:CANCEL)".to_owned()
                } else {
                    keybinds::name(bound_key(j, &self.values[global]))
                };
                let modified = self.values[global] != self.started[global];
                let mark = if modified { "*LIVE" } else { " LIVE" };
                let cursor = if selected { '>' } else { ' ' };
                let line = format!(" {cursor} {:<26} < {:<24} > {mark}", BINDS[j].label, shown);
                out.push(line.chars().take(COLUMNS as usize).collect());
                styles.push(RowPaint {
                    selected,
                    header: false,
                    dim: false,
                    live_badge: true,
                    warn_badge: modified,
                });
            }
        }
        while out.len() < 3 + ROWS {
            out.push(String::new());
            styles.push(RowPaint {
                selected: false,
                header: false,
                dim: false,
                live_badge: false,
                warn_badge: false,
            });
        }

        out.push("-".repeat(COLUMNS as usize));
        styles.push(RowPaint {
            selected: false,
            header: false,
            dim: true,
            live_badge: false,
            warn_badge: false,
        });

        let help = if in_actions {
            match self.action_at {
                0 => "SAVE CHANGES TO FILE AND RELAUNCH GAME NOW.",
                1 => "SAVE CHANGES TO SETTINGS FILE FOR NEXT LAUNCH.",
                2 => "DELETE OVERRIDES AND RESTORE PLAY DEFAULTS ON NEXT START.",
                _ => "CLOSE CONTROL CENTER AND RETURN TO GAME.",
            }
        } else {
            let global = row_map[self.at];
            ITEMS.get(global).map_or(
                "PRESS ENTER OR CLICK TO REBIND, LEFT/RIGHT TO RESET DEFAULT.",
                |i| i.help,
            )
        };
        out.push(format!(" {help}").chars().take(COLUMNS as usize).collect());
        styles.push(RowPaint {
            selected: false,
            header: false,
            dim: false,
            live_badge: false,
            warn_badge: false,
        });

        out.push(action_bar_line());
        styles.push(RowPaint {
            selected: false,
            header: true,
            dim: false,
            live_badge: false,
            warn_badge: false,
        });

        let note = if self.note.is_empty() {
            " LIVE = INSTANT PREVIEW   * = CHANGED (APPLIES NEXT START UNLESS LIVE)"
        } else {
            &self.note
        };
        out.push(note.chars().take(COLUMNS as usize).collect());
        styles.push(RowPaint {
            selected: false,
            header: false,
            dim: self.note.is_empty(),
            live_badge: false,
            warn_badge: !self.note.is_empty(),
        });

        (out, styles, in_actions.then_some(self.action_at))
    }

    fn lines(&mut self) -> Vec<String> {
        self.render_content().0
    }

    fn change(&mut self, i: usize, step: isize, hwnd: HWND) {
        let item = &ITEMS[i];
        let n = item.values.len() as isize;
        let now = index_of(item, &self.values[i]).map_or(-1, |x| x as isize);
        let next = if now < 0 {
            if step > 0 { 0 } else { n - 1 }
        } else {
            (now + step).rem_euclid(n)
        };
        self.values[i] = item.values[next as usize].0.to_owned();
        if live(item) {
            self.apply_live(i, hwnd);
        }
        self.note.clear();
    }

    fn bind(&mut self, j: usize, vk: Option<u8>) {
        let row = ITEMS.len() + j;
        self.values[row] = vk
            .filter(|&vk| vk != BINDS[j].default)
            .map(keybinds::value)
            .unwrap_or_default();
        let vk = bound_key(j, &self.values[row]);
        keybinds::set(j, vk);
        let other = (0..BINDS.len()).find(|&k| k != j && keybinds::key(k) == vk);
        self.note = match other {
            Some(k) => format!(
                " {} IS ALSO {}",
                keybinds::name(vk),
                BINDS[k].label.trim_start_matches("KEY: ")
            ),
            None => format!(
                " {} IS NOW {}",
                BINDS[j].label.trim_start_matches("KEY: "),
                keybinds::name(vk)
            ),
        };
    }

    fn captured(&mut self, j: usize, vk: u8) {
        self.stop_capture();
        if vk == 0x1B {
            self.note = " KEY NOT CHANGED".to_owned();
        } else if keybinds::usable(vk) {
            self.bind(j, Some(vk));
        } else {
            self.note = " THAT KEY CANNOT BE USED".to_owned();
        }
    }

    fn stop_capture(&mut self) {
        self.capturing = None;
        CAPTURE.store(false, Ordering::Relaxed);
    }

    fn apply_live(&self, i: usize, hwnd: HWND) {
        let (var, value) = (ITEMS[i].var, &self.values[i]);
        // SAFETY: live variables are read safely from process env or reloaded atomically below.
        unsafe {
            if value.is_empty() {
                std::env::remove_var(var);
            } else {
                std::env::set_var(var, value);
            }
        }
        match var {
            "VICTORY_MENU_FRAMEGEN" => crate::streamline::set_framegen(value.parse().unwrap_or(0)),
            "VICTORY_FPS_LINE" => fps_line_on().store(value != "0", Ordering::Relaxed),
            "VICTORY_PANEL" => super::panel::shown().store(value == "1", Ordering::Relaxed),
            "VICTORY_FULLSCREEN" => apply_fullscreen(hwnd, value == "1"),
            "VICTORY_RT_PRESET" => {
                crate::pipeline::sync_rt_preset();
                crate::ambient::sync_env();
                crate::memory::sync_env();
            }
            "VICTORY_UPSCALER" | "VICTORY_SHARPEN" | "VICTORY_CLARITY" => {
                crate::upscale::sync_env()
            }
            v if v.starts_with("VICTORY_AMBIENT") => crate::ambient::sync_env(),
            v if v.starts_with("VICTORY_SKIP_") => crate::pipeline::sync_live_passes(),
            _ => {}
        }
    }

    fn toggle_fullscreen_hotkey(&mut self, hwnd: HWND) {
        if let Some(i) = ITEMS.iter().position(|it| it.var == "VICTORY_FULLSCREEN") {
            let next_on = self.values[i] != "1";
            self.values[i] = if next_on {
                "1".to_owned()
            } else {
                String::new()
            };
            self.apply_live(i, hwnd);
            self.note = if next_on {
                " FULLSCREEN BORDERLESS: ON"
            } else {
                " FULLSCREEN BORDERLESS: OFF"
            }
            .to_owned();
            self.changed = true;
        }
    }

    fn run_action(&mut self, act: usize) {
        match act {
            0 => {
                if self.save() {
                    self.restart();
                }
            }
            1 => {
                self.save();
            }
            2 => self.reset(),
            _ => crate::SETTINGS_MENU_OPEN.store(false, Ordering::Relaxed),
        }
    }

    fn save(&mut self) -> bool {
        let Some(path) = std::env::var_os("VICTORY_MENU_FILE") else {
            self.note = " NO SETTINGS FILE: START WITH VICTORY PLAY".to_owned();
            return false;
        };
        let mut kept: Vec<(String, String)> = std::fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                l.split_once('=')
                    .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
            })
            .filter(|(k, _)| k.starts_with("VICTORY_"))
            .collect();
        let vars = ITEMS
            .iter()
            .map(|i| i.var)
            .chain(BINDS.iter().map(|b| b.var));
        for (i, var) in vars.enumerate() {
            if self.values[i] == self.started[i] {
                continue;
            }
            kept.retain(|(k, _)| k != var);
            kept.push((var.to_owned(), self.values[i].clone()));
        }
        let mut text = String::from(
            "# Saved by the F1 menu; applied over the play settings at every start (an empty value: unset).\r\n",
        );
        for (k, v) in &kept {
            text.push_str(&format!("{k}={v}\r\n"));
        }
        match std::fs::write(&path, text) {
            Ok(()) => {
                tracing::info!(path = %std::path::Path::new(&path).display(), "settings menu: saved");
                self.started = self.values.clone();
                self.note = " SAVED. LIVE SETTINGS APPLIED; OTHERS ON NEXT START".to_owned();
                true
            }
            Err(e) => {
                tracing::warn!(error = %e, "settings menu: not saved");
                self.note = " COULD NOT SAVE THE SETTINGS FILE".to_owned();
                false
            }
        }
    }

    fn restart(&mut self) {
        use std::os::windows::process::CommandExt;
        let Some(play) = std::env::var_os("VICTORY_MENU_PLAY") else {
            self.note = " SAVED. START THE LAUNCHER AGAIN YOURSELF".to_owned();
            return;
        };
        let play = play.to_string_lossy().replace('\'', "''");
        let args = get("VICTORY_MENU_ARGS");
        let command = format!("Start-Sleep 3; & '{play}' {args}");
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        match std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &command,
            ])
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
        {
            Ok(_) => {
                tracing::info!(command, "settings menu: restarting");
                // SAFETY: terminating own process after relaunch helper spawns.
                unsafe {
                    use windows_sys::Win32::System::Threading::{
                        GetCurrentProcess, TerminateProcess,
                    };
                    TerminateProcess(GetCurrentProcess(), 0);
                }
                std::process::exit(0);
            }
            Err(e) => {
                tracing::warn!(error = %e, "settings menu: restart failed");
                self.note = " SAVED, BUT THE RESTART FAILED".to_owned();
            }
        }
    }

    fn reset(&mut self) {
        if let Some(path) = std::env::var_os("VICTORY_MENU_FILE") {
            let _ = std::fs::remove_file(path);
        }
        self.note = " RESET. PLAY DEFAULTS AT THE NEXT START".to_owned();
    }

    fn client_to_tex(
        &self,
        hwnd: HWND,
        (width, height): (u32, u32),
        cx: i32,
        cy: i32,
    ) -> Option<(u32, u32)> {
        if hwnd.0.is_null() {
            return None;
        }
        let mut client = RECT::default();
        // SAFETY: plain GetClientRect on valid HWND.
        if unsafe { GetClientRect(hwnd.0 as windows_sys::Win32::Foundation::HWND, &mut client) }
            == 0
        {
            return None;
        }
        let cw = (client.right - client.left).max(1) as f32;
        let ch = (client.bottom - client.top).max(1) as f32;
        let sx = (cx as f32 / cw) * width as f32;
        let sy = (cy as f32 / ch) * height as f32;
        let (dx, dy, dw, dh) = self.last_dst;
        if sx < dx as f32 || sy < dy as f32 || sx >= (dx + dw) as f32 || sy >= (dy + dh) as f32 {
            return None;
        }
        let tx = ((sx - dx as f32) * TEX_W as f32 / dw as f32) as u32;
        let ty = ((sy - dy as f32) * TEX_H as f32 / dh as f32) as u32;
        let col = tx.checked_sub(RIM)? / CELL.0;
        let line = ty.checked_sub(RIM)? / CELL.1;
        Some((col, line))
    }

    pub(super) fn frame(&mut self, hwnd: HWND, screen: (u32, u32)) {
        let was_open = Self::open();
        let (pressed, clicks, move_pos) = {
            let mut st = input_state().lock().unwrap_or_else(|e| e.into_inner());
            (
                std::mem::take(&mut st.keys),
                std::mem::take(&mut st.clicks),
                st.move_pos.take(),
            )
        };
        let wheel = crate::MENU_WHEEL_DELTA.swap(0, Ordering::Relaxed);
        if pressed.is_empty() && clicks.is_empty() && move_pos.is_none() && wheel == 0 {
            return;
        }
        for vk in pressed {
            if vk == 0x200 {
                self.toggle_fullscreen_hotkey(hwnd);
                continue;
            }
            let open = Self::open();
            if let Some(j) = self.capturing {
                if vk & CAPTURED != 0 {
                    self.captured(j, (vk & 0xFF) as u8);
                    self.changed = true;
                    continue;
                }
                if vk != VK_F1 {
                    continue;
                }
                self.stop_capture();
            }
            if vk & CAPTURED != 0 {
                continue;
            }
            if vk == VK_F1 || (open && vk == VK_ESCAPE) {
                let next = !open && vk == VK_F1;
                crate::SETTINGS_MENU_OPEN.store(next, Ordering::Relaxed);
                self.note.clear();
                self.changed = true;
                continue;
            }
            if !open {
                continue;
            }
            let row_map = tab_indices(self.tab);
            let len = row_map.len();
            let slots = len + 1;
            match vk {
                VK_UP => self.at = (self.at + slots - 1) % slots,
                VK_DOWN => self.at = (self.at + 1) % slots,
                VK_PRIOR => self.at = self.at.saturating_sub(ROWS / 2),
                VK_NEXT => self.at = (self.at + ROWS / 2).min(len),
                VK_HOME => self.at = 0,
                VK_END => self.at = len,
                VK_TAB | 0x45 /* 'E' */ => {
                    self.switch_tab((self.tab + 1) % TABS.len());
                    continue;
                }
                0x51 /* 'Q' */ => {
                    self.switch_tab((self.tab + TABS.len() - 1) % TABS.len());
                    continue;
                }
                k if (b'1' as u16..=b'5' as u16).contains(&k) => {
                    self.switch_tab((k - b'1' as u16) as usize);
                    continue;
                }
                VK_LEFT if self.at < len => {
                    let g = row_map[self.at];
                    if g < ITEMS.len() {
                        self.change(g, -1, hwnd);
                    } else {
                        self.bind(g - ITEMS.len(), None);
                    }
                }
                VK_RIGHT if self.at < len => {
                    let g = row_map[self.at];
                    if g < ITEMS.len() {
                        self.change(g, 1, hwnd);
                    } else {
                        self.bind(g - ITEMS.len(), None);
                    }
                }
                VK_LEFT if self.at >= len => self.action_at = (self.action_at + ACTIONS.len() - 1) % ACTIONS.len(),
                VK_RIGHT if self.at >= len => self.action_at = (self.action_at + 1) % ACTIONS.len(),
                VK_RETURN if self.at < len => {
                    let g = row_map[self.at];
                    if g < ITEMS.len() {
                        self.change(g, 1, hwnd);
                    } else {
                        let j = g - ITEMS.len();
                        self.capturing = Some(j);
                        CAPTURE.store(true, Ordering::Relaxed);
                        self.note = " PRESS THE NEW KEY. ESC KEEPS THE OLD ONE".to_owned();
                    }
                }
                VK_RETURN => self.run_action(self.action_at),
                _ => {}
            }
            self.changed = true;
        }

        if Self::open() {
            let len = self.tab_len();
            if wheel != 0 {
                let steps = -(wheel / 120) as isize;
                let next = (self.at as isize + steps).clamp(0, len as isize) as usize;
                if next != self.at {
                    self.at = next;
                    self.changed = true;
                }
            }
            if let Some((cx, cy)) = move_pos
                && self.capturing.is_none()
                && let Some((col, line)) = self.client_to_tex(hwnd, screen, cx, cy)
            {
                if (3..3 + ROWS as u32).contains(&line) {
                    let pos = self.last_first + (line - 3) as usize;
                    if pos < len && self.at != pos {
                        self.at = pos;
                        self.changed = true;
                    }
                } else if line == 3 + ROWS as u32 + 2 {
                    let spans = action_col_spans();
                    if let Some(a) = spans.iter().position(|&(s, e)| col >= s && col < e)
                        && (self.at != len || self.action_at != a)
                    {
                        self.at = len;
                        self.action_at = a;
                        self.changed = true;
                    }
                }
            }
            for (btn, cx, cy) in clicks {
                if self.capturing.is_some() {
                    continue;
                }
                let Some((col, line)) = self.client_to_tex(hwnd, screen, cx, cy) else {
                    continue;
                };
                if line == 1 && btn == VK_LBUTTON {
                    let spans = tab_col_spans();
                    if let Some(t) = spans.iter().position(|&(s, e)| col >= s && col < e) {
                        self.switch_tab(t);
                        continue;
                    }
                }
                if (3..3 + ROWS as u32).contains(&line) {
                    let pos = self.last_first + (line - 3) as usize;
                    let row_map = tab_indices(self.tab);
                    if pos < row_map.len() {
                        self.at = pos;
                        let g = row_map[pos];
                        if g < ITEMS.len() {
                            let step = if btn == VK_RBUTTON || (29..=42).contains(&col) {
                                -1
                            } else {
                                1
                            };
                            self.change(g, step, hwnd);
                        } else if btn == VK_LBUTTON {
                            let j = g - ITEMS.len();
                            self.capturing = Some(j);
                            CAPTURE.store(true, Ordering::Relaxed);
                            self.note = " PRESS THE NEW KEY. ESC KEEPS THE OLD ONE".to_owned();
                        } else {
                            self.bind(g - ITEMS.len(), None);
                        }
                        self.changed = true;
                    }
                } else if line == 3 + ROWS as u32 + 2 && btn == VK_LBUTTON {
                    let spans = action_col_spans();
                    if let Some(a) = spans.iter().position(|&(s, e)| col >= s && col < e) {
                        self.at = self.tab_len();
                        self.action_at = a;
                        self.changed = true;
                        self.run_action(a);
                    }
                }
            }
        }
        if Self::open() != was_open {
            notify_cursor(hwnd);
        }
    }

    /// Records the fullscreen menu overlay (`open == true`) or compact top-left FPS box (`open == false`).
    pub(super) fn draw(
        &mut self,
        host: &Host,
        list: &HostList,
        back: &ID3D12Resource,
        (width, height): (u32, u32),
        format: DXGI_FORMAT,
        _slot: usize,
    ) {
        if self.failed {
            return;
        }
        let open = Self::open();
        let line = if open { None } else { fps_line() };
        if !open && line.is_none() {
            return;
        }
        #[cfg(feature = "diagnostics")]
        let _ours = crate::replay::record::unrecorded();

        if open && !self.overlay_failed {
            if self.overlay.as_ref().is_none_or(|o| o.format != format) {
                std::mem::forget(self.overlay.take());
                self.overlay = Overlay::new(host, format);
                self.overlay_failed = self.overlay.is_none();
                self.changed = true;
            }
            let pending = self.changed.then(|| {
                self.changed = false;
                self.painted = None;
                (self.render_content(), self.tab)
            });
            if let Some(ov) = &mut self.overlay {
                if let Some(((lines, styles, action_hl), tab)) = pending {
                    ov.write(&lines, &styles, tab, action_hl);
                }
                let dst = panel_dst_rect(width, height);
                self.last_dst = dst;
                ov.record(host, &list.list, back, (width, height), dst);
                return;
            }
        }

        // Fallback (also used when closed with `fps_line` enabled): compact copy-region box.
        let scale = (height / 540).max(1);
        if self
            .buffers
            .as_ref()
            .is_none_or(|b| (b.format, b.scale) != (format, scale))
        {
            std::mem::forget(self.buffers.take());
            self.buffers = Buffers::new(host, format, scale);
            self.failed = self.buffers.is_none();
            self.changed = true;
        }
        if self.painted != line {
            self.painted = line.clone();
            self.changed = true;
        }
        let lines = if self.changed {
            Some(line.as_ref().map_or_else(
                || self.lines(),
                |l| l.split('\n').map(String::from).collect(),
            ))
        } else {
            None
        };
        let Some(buffers) = &mut self.buffers else {
            return;
        };
        if let Some(lines) = lines {
            self.changed = false;
            buffers.write(&lines);
        }
        let (w, h) = match &line {
            Some(l) => {
                let widest = l.split('\n').map(str::len).max().unwrap_or(0) as u32;
                let rows = l.split('\n').count() as u32;
                (
                    (widest * CELL.0 + 2 * RIM) * scale,
                    (rows * CELL.1 + 2 * RIM) * scale,
                )
            }
            None => box_size(scale),
        };
        let (w, h) = (w.min(width), h.min(height));
        let (x, y) = if line.is_some() {
            (0, 0)
        } else {
            ((width - w) / 2, (height - h) / 2)
        };
        let list = &list.list;
        // SAFETY: open command list with `back` in COPY_DEST and valid host resources.
        unsafe {
            if std::mem::take(&mut buffers.fresh) {
                if std::mem::replace(&mut buffers.used, true) {
                    list.ResourceBarrier(&[transition(
                        &buffers.card,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    )]);
                }
                list.CopyResource(&buffers.card, &buffers.uploads[buffers.turn].0);
                list.ResourceBarrier(&[transition(
                    &buffers.card,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
            }
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&buffers.card),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: format,
                            Width: box_size(scale).0,
                            Height: box_size(scale).1,
                            Depth: 1,
                            RowPitch: buffers.pitch,
                        },
                    },
                },
            };
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(back),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: 0,
                },
            };
            let part = D3D12_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: w,
                bottom: h,
                back: 1,
            };
            list.CopyTextureRegion(&to, x, y, 0, &from, Some(&part));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_fits_and_every_character_has_a_picture() {
        let mut menu = Menu {
            values: vec![String::new(); ITEMS.len() + BINDS.len()],
            started: Vec::new(),
            tab: 0,
            at: 0,
            action_at: 0,
            note: String::new(),
            changed: false,
            painted: None,
            buffers: None,
            overlay: None,
            overlay_failed: false,
            failed: false,
            capturing: None,
            last_dst: panel_dst_rect(1920, 1080),
            last_first: 0,
        };
        menu.started = menu.values.clone();
        for tab in 0..TABS.len() {
            menu.tab = tab;
            let len = menu.tab_len();
            for at in 0..=len {
                menu.at = at;
                menu.capturing = (tab == TAB_KEYS && at < BINDS.len()).then_some(at);
                for line in menu.lines() {
                    assert!(line.len() <= COLUMNS as usize, "tab={tab} at={at}: {line}");
                    for c in line.bytes() {
                        assert_ne!(
                            glyph(c.to_ascii_uppercase()),
                            glyph(b'#'),
                            "tab={tab} {line}: {}",
                            c as char
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn loading_lines_have_a_picture_for_every_character() {
        let text = crate::loading::render([1234, 5, 6, 7]);
        for c in text.bytes().filter(|&c| c != b'\n') {
            assert_ne!(glyph(c.to_ascii_uppercase()), glyph(b'#'), "{}", c as char);
        }
        let longest = text
            .split('\n')
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0);
        assert!(longest <= COLUMNS as usize, "{text}");
    }

    #[test]
    fn values_cycle_both_ways() {
        let mut menu = Menu {
            values: ITEMS
                .iter()
                .map(|i| i.values[0].0.to_owned())
                .chain(BINDS.iter().map(|_| String::new()))
                .collect(),
            started: Vec::new(),
            tab: 0,
            at: 0,
            action_at: 0,
            note: String::new(),
            changed: false,
            painted: None,
            buffers: None,
            overlay: None,
            overlay_failed: false,
            failed: false,
            capturing: None,
            last_dst: panel_dst_rect(1920, 1080),
            last_first: 0,
        };
        menu.started = menu.values.clone();
        let n = ITEMS[0].values.len();
        for _ in 0..n {
            menu.change(0, 1, HWND::default());
        }
        assert_eq!(menu.values[0], ITEMS[0].values[0].0);
        menu.change(0, -1, HWND::default());
        assert_eq!(menu.values[0], ITEMS[0].values[n - 1].0);
    }

    #[test]
    fn every_key_name_and_note_has_a_picture() {
        let mut menu = Menu {
            values: vec![String::new(); ITEMS.len() + BINDS.len()],
            started: Vec::new(),
            tab: TAB_KEYS,
            at: 0,
            action_at: 0,
            note: String::new(),
            changed: false,
            painted: None,
            buffers: None,
            overlay: None,
            overlay_failed: false,
            failed: false,
            capturing: None,
            last_dst: panel_dst_rect(1920, 1080),
            last_first: 0,
        };
        menu.started = menu.values.clone();
        for vk in (0..=0xFF_u8).filter(|&vk| keybinds::usable(vk)) {
            menu.values[ITEMS.len() + crate::keybinds::control::RIGHT_STICK_RIGHT] =
                keybinds::value(vk);
            menu.at = crate::keybinds::control::RIGHT_STICK_RIGHT;
            menu.note = format!(" {} IS ALSO {}", keybinds::name(vk), "RIGHT STICK RIGHT");
            for line in menu.lines() {
                assert!(line.len() <= COLUMNS as usize, "{line}");
                for c in line.bytes() {
                    assert_ne!(
                        glyph(c.to_ascii_uppercase()),
                        glyph(b'#'),
                        "{line}: {}",
                        c as char
                    );
                }
            }
        }
    }

    #[test]
    fn a_saved_key_reads_back_and_the_default_saves_as_unset() {
        let j = crate::keybinds::control::A;
        assert_eq!(bound_key(j, ""), BINDS[j].default);
        assert_eq!(bound_key(j, &keybinds::value(b'P')), b'P');
        assert_eq!(bound_key(j, "nonsense"), BINDS[j].default);
    }

    #[test]
    fn panel_fits_every_resolution() {
        for (w, h) in [
            (1280, 720),
            (1920, 1080),
            (2560, 1440),
            (3840, 2160),
            (5120, 1440),
        ] {
            let (x, y, dw, dh) = panel_dst_rect(w, h);
            assert!(x + dw <= w && y + dh <= h && dw > 0 && dh > 0);
        }
    }

    #[test]
    fn overlay_shaders_compile() {
        compile_overlay(s!("vs"), s!("vs_5_1")).expect("overlay vs compiles");
        compile_overlay(s!("ps"), s!("ps_5_1")).expect("overlay ps compiles");
    }
}
