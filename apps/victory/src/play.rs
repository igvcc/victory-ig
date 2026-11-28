//! `victory play`, and `victory` started with no command at all (a double
//! click): the title with the settings this fork plays with, so that the
//! program alone, put beside the title's `game_scarlett_master.exe`, is all
//! there is to start. What `scripts\play-foxhound.ps1` does, built in.
//!
//! Nothing is written beside the program or into the title's folder: the
//! settings the F1 menu saves (`victory-settings.txt`), the logs and NVIDIA's
//! files are kept under `%LOCALAPPDATA%\victory`, where the caches and the
//! saves already are.
//!
//! NVIDIA's DLSS and frame generation files are NVIDIA's and are not part of
//! this program. Where they are missing, the first start asks once whether to
//! fetch them from NVIDIA's own GitHub (`victory get-dlss` does it later);
//! without them the title runs with its own upscaling.

use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// The title's executable, looked for beside this program.
const GAME: &str = "game_scarlett_master.exe";

/// `scripts\get-nvidia-sdks.ps1`, run by Windows PowerShell.
const FETCH: &str = include_str!("../../../scripts/get-nvidia-sdks.ps1");

/// The settings the title is started with (`scripts\play-foxhound.ps1` has
/// the same, with what each is for).
const SETTINGS: &[(&str, &str)] = &[
    // Submission and copy machinery
    ("VICTORY_THIN", "1"),
    ("VICTORY_JOIN_PARTS", "8"),
    ("VICTORY_RELAY", "2"),
    ("VICTORY_RELAY_COPY", "1"),
    ("VICTORY_WIDE_BACK", "1"),
    ("VICTORY_CARD_REHASH_RUNS", "1"),
    ("VICTORY_JOIN_COPIES", "1"),
    ("VICTORY_CARD_STEPS", "2"),
    ("VICTORY_CARD_AWAKE", "1"),
    ("VICTORY_CARD_BUFFERS_MIN_KB", "64"),
    ("VICTORY_INDIRECT_WINDOW", "1"),
    ("VICTORY_INDIRECT_BATCH", "2"),
    ("VICTORY_UPLOAD_AHEAD", "1"),
    ("VICTORY_SHOW_AFTER", "1"),
    ("VICTORY_MAP_THREADS", "1"),
    // Shader writes into big write-combined copies stay on the card
    ("VICTORY_WC_NO_BACK", "1"),
    ("VICTORY_WC_NO_BACK_MIN_KB", "1024"),
    // The title's page-mapping copies kept without Windows views
    ("VICTORY_SOFT_VIEWS", "1"),
    // Textures
    ("VICTORY_TEXTURE_POOL", "1"),
    ("VICTORY_RIPE_BLOCKS", "0"),
    ("VICTORY_TEXTURE_NO_WAIT", "1"),
    ("VICTORY_TEXTURE_CATCHUP", "0"),
    ("VICTORY_TEXTURE_STAGE_MS", "16"),
    ("VICTORY_LEVELS_ON_DEMAND", "0"),
    ("VICTORY_PRELUDE_UPLOADS", "1"),
    ("VICTORY_SHOW_NEW_LATER", "1"),
    ("VICTORY_POOL_SMALL", "0"),
    ("VICTORY_TABLED_REREAD", "1"),
    ("VICTORY_QUEUE_HOST_TEXTURES", "0"),
    // Descriptor heaps' records
    ("VICTORY_HEAP_SYNC_FIRST", "1"),
    ("VICTORY_SYNC_IN_PLACE", "1"),
    ("VICTORY_SPANS_QUICK", "1"),
    ("VICTORY_SYNC_FINE", "1"),
    ("VICTORY_HEAP_SYNC_AT_SUBMIT", "1"),
    // Light without the title's ray tracing
    ("VICTORY_AMBIENT", "0.8"),
    ("VICTORY_AMBIENT_AIR", "1.5"),
    ("VICTORY_AMBIENT_SPECULAR", "1"),
    ("VICTORY_AMBIENT_TUNE", "1"),
    // Pixel programs keep the console's early depth test
    ("VICTORY_EARLY_DEPTH", "1"),
    // Left out: the decal heap's defragmentation and the heat-haze pass
    ("VICTORY_LEAVE_OUT", "02384a60fda6f2d0,731a39171b568298"),
    // Pipelines the title makes are written down, for `victory warm`
    ("VICTORY_PIPELINE_BOOK", "1"),
];

/// The streaming and submitting-thread switches (`--fast` / `PLAY.cmd` Fast).
const FAST_SETTINGS: &[(&str, &str)] = &[
    ("VICTORY_PIPELINE_WAIT_ONCE", "1"),
    ("VICTORY_PIPELINE_WAIT_BACKLOG", "64"),
    ("VICTORY_PIPELINE_SLOW_WORKERS", "8"),
    ("VICTORY_TEXTURE_LOOK_ONCE", "1"),
    ("VICTORY_TEXTURE_READ_AHEAD", "1"),
    ("VICTORY_STAGING_NO_ZERO", "1"),
    ("VICTORY_SEND_COPIED_FIND", "1"),
    ("VICTORY_FILES_BUFFERED", "1"),
    ("VICTORY_MEMORY_FRESH", "1"),
    ("VICTORY_MEMORY_ARENAS_AHEAD", "1"),
    ("VICTORY_MEMORY_QUIET", "1"),
    ("VICTORY_MEMORY_LAND_SENT", "1"),
    ("VICTORY_MEMORY_ASK_RUNS", "1"),
    ("VICTORY_MEMORY_LEAN", "1"),
    ("VICTORY_MEMORY_DIRTY", "1"),
    ("VICTORY_MEMORY_BUFFER_FAULTS", "1"),
    ("VICTORY_MEMORY_FAULT_PAGES", "40000"),
    ("VICTORY_REFRESH_PROBE_US", "300"),
    ("VICTORY_DECLARE_ACROSS_LISTS", "1"),
    ("VICTORY_REFRESH_PROBE_TEXTURES", "1"),
    ("VICTORY_REFRESH_SPLIT", "1"),
    ("VICTORY_WAIT_SPLIT", "1"),
    ("VICTORY_DSTORAGE_STATS", "1"),
    ("VICTORY_PIPELINE_PIECES", "1"),
    ("VICTORY_PIPELINE_PIECES_REFUSE_UNTRANSLATED", "1"),
    ("VICTORY_PIPELINE_PIECES_ONLY", "graphics"),
    ("VICTORY_REFRESH_SET", "1"),
    ("VICTORY_TITLE_WRITE_RANGE", "1"),
    ("VICTORY_UNDER_PARTS", "1"),
    ("VICTORY_SEND_THREAD", "1"),
    ("VICTORY_WIDE_SPIN", "50"),
    ("VICTORY_FAST_REFRESH", "1"),
    ("VICTORY_WATCH_COALESCE", "1"),
    ("VICTORY_CARD_STEPS_FAST", "1"),
    ("VICTORY_INCREMENTAL_SWEEP", "1"),
    ("VICTORY_CACHE_RAW_VIEWS", "1"),
    ("VICTORY_DSTORAGE_CAP", "1"),
    ("VICTORY_WATCH_FAST", "1"),
    ("VICTORY_SUBMIT_FAST", "1"),
    ("VICTORY_WIDE_ATOMIC", "1"),
];

/// Path settings a start keeps from its surroundings; every other
/// `VICTORY_...` variable is cleared before the settings are put in (a
/// restart from the menu inherits the last run's).
const KEPT: &[&str] = &[
    "VICTORY_CONFIG",
    "VICTORY_GAME_DIR",
    "VICTORY_CACHE_DIR",
    "VICTORY_DATA_DIR",
    "VICTORY_STREAMLINE_DIR",
    "VICTORY_LOG",
    // Read before `main`, at the first allocation (`alloc.rs`): kept so the
    // menu's restarts choose the same.
    "VICTORY_ALLOCATOR",
];

const RESOLUTIONS: [&str; 5] = ["1440", "1080to1440", "4k", "wide", "ultrawide"];
const DLSS_MODES: [&str; 5] = ["off", "dlaa", "quality", "balanced", "performance"];
const RT_PRESETS: [&str; 6] = ["off", "ultra_low", "low", "medium", "high", "ultra"];
const UPSCALERS: [&str; 4] = ["auto", "dlss", "lanczos", "off"];

#[derive(clap::Args, Clone, Debug)]
pub(crate) struct Play {
    /// The title's executable. Without it: `game_scarlett_master.exe` beside
    /// this program, else in the current folder.
    exe: Option<PathBuf>,
    /// The Series S profile (1280x720 inside: faster, softer).
    #[arg(long)]
    series_s: bool,
    /// 1440: output and scene 2560x1440; 1080to1440: scene 1920x1080
    /// upscaled by the title; 4k: the stock 3840x2160 output; wide: the Series X
    /// output and scene made for 5120x1440 (32:9), the interface kept 16:9 in the
    /// middle (VICTORY_DISPLAY_WIDE; another size: --set VICTORY_DISPLAY_WIDE=2560x1080
    /// with --res 1440); ultrawide: the same at 3440x1440 (21:9).
    #[arg(long, default_value = "1440", value_parser = RESOLUTIONS)]
    res: String,
    /// DLSS in place of the title's upscaling (needs NVIDIA's files).
    #[arg(long, default_value = "quality", value_parser = DLSS_MODES)]
    dlss: String,
    /// DLSS frame generation on from the start: frames shown for each one
    /// rendered, 2 to 6. Without it, it is ready and the F1 menu switches it.
    #[arg(long, value_parser = clap::value_parser!(u32).range(2..=6))]
    framegen: Option<u32>,
    /// Frame generation not made ready at the start.
    #[arg(long)]
    no_framegen_ready: bool,
    /// Frames a second at most (30: the title's own rate; 1000: no cap).
    #[arg(long, default_value_t = 1000, value_parser = clap::value_parser!(u32).range(1..=1000))]
    fps: u32,
    /// Streaming, pipeline-from-pieces and submitting-thread speed switches.
    #[arg(long)]
    fast: bool,
    /// Ray tracing quality tier (`VICTORY_RT_PRESET`).
    #[arg(long, default_value = "off", value_parser = RT_PRESETS)]
    rt: String,
    /// Upscaler engine (`VICTORY_UPSCALER`). Omit it to leave the title's
    /// upscaler alone; an explicit `auto` chooses DLSS or Lanczos-2.
    #[arg(long, value_parser = UPSCALERS)]
    upscaler: Option<String>,
    /// Add or override a switch, as often as needed: `--set VICTORY_X=1`.
    #[arg(long = "set", value_name = "NAME=VALUE")]
    more: Vec<String>,
}

/// `%LOCALAPPDATA%\victory`.
fn home() -> Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .context("no %LOCALAPPDATA% to keep settings and logs in")?;
    Ok(PathBuf::from(base).join("victory"))
}

/// Where `victory get-dlss` puts NVIDIA's files.
fn nvidia_home() -> Result<PathBuf> {
    Ok(home()?.join("nvidia-sdk"))
}

fn has_streamline(dir: &Path) -> bool {
    dir.join("sl.interposer.dll").is_file()
}

/// The folder with NVIDIA's files: the one `VICTORY_STREAMLINE_DIR` names,
/// where `get-dlss` puts them, or beside this program (a repository's
/// `nvidia-sdk`, or the files themselves).
fn streamline_dir(here: &Path) -> Option<PathBuf> {
    let named = std::env::var_os("VICTORY_STREAMLINE_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let ours = nvidia_home()
        .ok()
        .map(|d| d.join("Streamline").join("bin").join("x64"));
    let beside = [
        here.join("nvidia-sdk")
            .join("Streamline")
            .join("bin")
            .join("x64"),
        here.to_path_buf(),
    ];
    named
        .into_iter()
        .chain(ours)
        .chain(beside)
        .find(|d| has_streamline(d))
}

/// The lines `NAME=value` of the menu's file.
fn parse_menu(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .filter(|(k, _)| {
            k.starts_with("VICTORY_")
                && k.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        })
        .collect()
}

/// The settings of a start and whether it is the Series S profile: the
/// options, what the menu saved over them (`menu`), `--set` over both.
/// `streamline`: the folder with NVIDIA's files, if there is one.
fn settings(
    o: &Play,
    menu: &[(String, String)],
    streamline: Option<&Path>,
) -> (BTreeMap<String, String>, bool) {
    let saved = |k: &str| {
        menu.iter()
            .rev()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    };
    let series_s = saved("VICTORY_MENU_CONSOLE").map_or(o.series_s, |c| c == "series-s");
    let res = saved("VICTORY_MENU_RES")
        .filter(|r| RESOLUTIONS.contains(r))
        .unwrap_or(&o.res);
    let dlss = saved("VICTORY_MENU_DLSS")
        .filter(|d| DLSS_MODES.contains(d))
        .unwrap_or(&o.dlss);
    // 0: off; 2 to 6: that many frames shown for each one rendered (1, from an older file: 2).
    let (mut framegen, mut times) = (o.framegen.is_some(), o.framegen.unwrap_or(2));
    if let Some(saved) = saved("VICTORY_MENU_FRAMEGEN") {
        let n = saved.parse::<u32>().ok().filter(|n| (1..=6).contains(n));
        framegen = n.is_some();
        if let Some(n) = n.filter(|n| *n >= 2) {
            times = n;
        }
    }
    let fps = saved("VICTORY_MENU_FPS")
        .and_then(|f| f.parse::<u32>().ok())
        .filter(|f| (1..=1000).contains(f))
        .unwrap_or(o.fps);

    let mut s: BTreeMap<String, String> = SETTINGS
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    if o.fast {
        for (k, v) in FAST_SETTINGS {
            s.insert((*k).to_owned(), (*v).to_owned());
        }
    }
    if o.rt != "off" {
        s.insert("VICTORY_RT_PRESET".to_owned(), o.rt.clone());
    }
    // The F1 menu is normally written after the command line. Its old AUTO
    // entry was empty, so accept it as `auto` while old settings files remain.
    let upscaler = saved("VICTORY_UPSCALER")
        .and_then(|v| {
            if v.is_empty() {
                Some("auto")
            } else {
                UPSCALERS.contains(&v).then_some(v)
            }
        })
        .or(o.upscaler.as_deref());
    if let Some(upscaler) = upscaler {
        s.insert("VICTORY_UPSCALER".to_owned(), upscaler.to_owned());
    }
    let mut set = |k: &str, v: &str| drop(s.insert(k.to_owned(), v.to_owned()));
    if !series_s {
        match res {
            "1440" => set("VICTORY_NATIVE_1440P", "1"),
            "1080to1440" => set("VICTORY_RENDER_1080P", "1"),
            "wide" => {
                set("VICTORY_NATIVE_1440P", "1");
                set("VICTORY_DISPLAY_WIDE", "5120x1440");
            }
            // 21:9, made the same way as 32:9
            "ultrawide" => {
                set("VICTORY_NATIVE_1440P", "1");
                set("VICTORY_DISPLAY_WIDE", "3440x1440");
            }
            _ => {}
        }
    }
    let (mut dlss_on, mut framegen_x) = (false, None);
    if dlss != "off"
        && let Some(dir) = streamline
    {
        dlss_on = true;
        set("VICTORY_DLSS", "1");
        set("VICTORY_DLSS_MODE", dlss);
        set("VICTORY_STREAMLINE_DIR", &dir.to_string_lossy());
        if framegen {
            framegen_x = Some(times);
        } else if !o.no_framegen_ready {
            framegen_x = Some(0); // ready, off
        }
        if let Some(x) = framegen_x {
            set("VICTORY_FRAMEGEN", "1");
            set("VICTORY_FRAMEGEN_X", &x.to_string());
            // Frame generation takes 1.5 to 2 GB of the card's memory, which the layer
            // otherwise fills with textures: on from the start it is left a fifth of the
            // budget; ready but off, a little less is held back.
            set(
                "VICTORY_TEXTURE_ROOM_PERCENT",
                if framegen { "80" } else { "86" },
            );
        }
    }
    set(
        "VICTORY_FRAME_INTERVAL_US",
        &(1_000_000.0 / f64::from(fps)).round().to_string(),
    );
    for (k, v) in menu
        .iter()
        // `VICTORY_UPSCALER` was normalized above so legacy empty AUTO has
        // the same meaning as the current explicit `auto` value.
        .filter(|(k, _)| !k.starts_with("VICTORY_MENU_") && k != "VICTORY_UPSCALER")
    {
        if v.is_empty() {
            s.remove(k);
        } else {
            s.insert(k.clone(), v.clone());
        }
    }
    for (k, v) in o.more.iter().filter_map(|m| m.split_once('=')) {
        s.insert(k.trim().to_owned(), v.trim().to_owned());
    }
    // For the menu: what it shows as the current choices.
    let mut set = |k: &str, v: &str| drop(s.insert(k.to_owned(), v.to_owned()));
    set(
        "VICTORY_MENU_CONSOLE",
        if series_s { "series-s" } else { "series-x" },
    );
    set("VICTORY_MENU_RES", res);
    set("VICTORY_MENU_DLSS", if dlss_on { dlss } else { "off" });
    set(
        "VICTORY_MENU_FRAMEGEN",
        &framegen_x.unwrap_or(0).to_string(),
    );
    set("VICTORY_MENU_FPS", &fps.to_string());
    (s, series_s)
}

/// Whether `gpu_name` may support hardware DLSS Frame Generation (`sl.dlss_g`:
/// GeForce RTX 40 / Ada and newer). Pre-Ada GeForce cards (GTX, RTX 20, RTX 30)
/// have no optical-flow frame generation in Streamline: keeping frame
/// generation "ready" on them only logs plugin warnings and holds back 14 % of
/// the card's VRAM (`VICTORY_TEXTURE_ROOM_PERCENT=86`) for nothing.
fn gpu_supports_dlss_framegen(gpu_name: &str) -> bool {
    let upper = gpu_name.to_ascii_uppercase();
    !(upper.contains("GTX ") || upper.contains("RTX 20") || upper.contains("RTX 30"))
}

/// Tunes `s` for the host's CPU topology, system RAM and GPU VRAM before the
/// F1 menu's saved switches (`menu`) and `--set` (`o.more`) are re-applied on
/// top, so an explicit user choice always wins (`VICTORY_NO_HOST_TUNE=1` skips
/// this altogether).
fn apply_host_tuning(
    s: &mut BTreeMap<String, String>,
    o: &Play,
    menu: &[(String, String)],
    hw: &victory_hle::HostHardware,
) {
    let saved = |k: &str| {
        menu.iter()
            .rev()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    };
    let explicit = |k: &str| {
        menu.iter().any(|(n, _)| n == k)
            || o.more
                .iter()
                .filter_map(|m| m.split_once('='))
                .any(|(n, _)| n.trim() == k)
    };

    // Pre-RTX 40 cards without an explicit `--framegen` request: drop the
    // "ready, off" frame generation reservation and hook Present for DLSS
    // resource retirement instead.
    let fg_requested = o.framegen.is_some()
        || saved("VICTORY_MENU_FRAMEGEN")
            .and_then(|v| v.parse::<u32>().ok())
            .is_some_and(|n| (1..=6).contains(&n));
    let dlss_active = s.get("VICTORY_DLSS").map(String::as_str) == Some("1");
    if !gpu_supports_dlss_framegen(&hw.gpu_name) && !fg_requested {
        if !explicit("VICTORY_FRAMEGEN") {
            s.remove("VICTORY_FRAMEGEN");
            s.remove("VICTORY_FRAMEGEN_X");
            s.insert("VICTORY_MENU_FRAMEGEN".to_owned(), "0".to_owned());
        }
        if !explicit("VICTORY_TEXTURE_ROOM_PERCENT") {
            s.remove("VICTORY_TEXTURE_ROOM_PERCENT");
        }
    }

    let active_rt = s
        .get("VICTORY_RT_PRESET")
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty() && v != "off" && v != "0");
    let mut put = |k: &str, v: &str| {
        if !explicit(k) {
            s.insert(k.to_owned(), v.to_owned());
        }
    };
    if active_rt.is_some() {
        put("VICTORY_RT_NATIVE", "1");
        put("VICTORY_BVH_BUILDER", "1");
    }
    if !gpu_supports_dlss_framegen(&hw.gpu_name) && !fg_requested && dlss_active {
        put("VICTORY_STREAMLINE_PRESENT", "1");
    }

    // 8 GB VRAM cards (8,192 MiB physical): cap raw resident VRAM at 94 %
    // (or 82-86 % when BVH ray tracing is active) so fragmented 64 MiB pool
    // blocks never push `MakeResident` over WDDM's budget into system commit
    // (`0x8007000E`), scale render-target headroom, and let Series S / 1080p
    // target pools settle. `VICTORY_LEVELS_ON_DEMAND` stays off (`0` in
    // `SETTINGS`) so `VICTORY_HELD_LEVELS=1` keeps staging and host copies to
    // viewed mip levels only instead of full mip chains.
    if hw.vram_mib > 0 && hw.vram_mib <= 8704 {
        let resident_cap = match active_rt.as_deref() {
            None => "94",
            Some("ultra_low" | "ultra-low" | "ultralow" | "low") => "86",
            Some("medium" | "med") => "84",
            Some(_) => "82",
        };
        put("VICTORY_RESIDENT_CAP_PERCENT", resident_cap);
        put("VICTORY_VRAM_AUTO_TARGETS", "1");
        put("VICTORY_TARGETS_SETTLE_MIN_MB", "960");
        put("VICTORY_ROOM_IGNORE_DEAD_FG", "1");
    }

    // Multi-core worker pools; on 16 GB RAM hosts keep thread counts moderate
    // so persistent per-thread texture read buffers and stacks leave commit
    // headroom for Series X's 24 GB virtual arenas and driver PSO compiles.
    // DirectStorage stays at its 32 overlapped workers + 512 MiB staging defaults.
    let tight_ram = hw.ram_mib > 0 && hw.ram_mib <= 18_432;
    if hw.logical_cpus >= 24 {
        put("VICTORY_THIN_THREADS", if tight_ram { "8" } else { "12" });
        put("VICTORY_UNDER_THREADS", if tight_ram { "6" } else { "8" });
        put("VICTORY_LAND_THREADS", if tight_ram { "6" } else { "8" });
        put("VICTORY_PLACED_ORDER", "1");
        put("VICTORY_HELPER_PRIORITY", "1");
    } else if hw.logical_cpus >= 16 {
        put("VICTORY_THIN_THREADS", if tight_ram { "8" } else { "12" });
        put("VICTORY_UNDER_THREADS", "6");
        put("VICTORY_LAND_THREADS", "6");
        put("VICTORY_PLACED_ORDER", "1");
        put("VICTORY_HELPER_PRIORITY", "1");
    }

    // Multi-CCD uniform-core processors (e.g. Ryzen 9 5900X: 2x 6-core CCDs):
    // keep `submit` + `wide` + `land` inside CCD0's 32 MB L3 and steer list
    // translators and pipeline workers onto CCD1.
    if hw.dual_ccd {
        put("VICTORY_CCD_SPLIT", "1");
    }

    // 16 GB system RAM (`<= 18,432` MiB): curb idle pinned upload blocks and
    // concurrent `nvwgf2umx.dll` PSO compiles (which faulted with `0x8007000E`
    // at 6+2 workers when 800+ pipelines queued at world entry).
    if tight_ram {
        put("VICTORY_TIGHT_RAM", "1");
        put(
            "VICTORY_PIPELINE_WORKERS",
            if hw.logical_cpus >= 24 { "5" } else { "4" },
        );
        if o.fast {
            put("VICTORY_PIPELINE_SLOW_WORKERS", "0");
        }
    }
}

/// `year-month-day-hour-minute-second` (UTC) of `seconds` since 1970.
fn stamp(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // (Howard Hinnant's civil-from-days.)
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// A new log file's name under `logs`, the ten newest of ours kept. The
/// process id is part of it: two starts in one second (a test beside a
/// player's own start, 2026-11-26) had the same name, and one of them was
/// left without a log.
fn log_file(logs: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(logs).with_context(|| format!("creating {}", logs.display()))?;
    let mut old: Vec<PathBuf> = std::fs::read_dir(logs)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("play-"))
        })
        .collect();
    old.sort();
    for gone in old.iter().rev().skip(9) {
        let _ = std::fs::remove_file(gone);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    Ok(logs.join(format!("play-{}-{}.log", stamp(now), std::process::id())))
}

/// Runs the fetcher: NVIDIA's files from NVIDIA's GitHub into `to`.
fn fetch(to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).with_context(|| format!("creating {}", to.display()))?;
    let script = to.join("get-nvidia-sdks.ps1");
    std::fs::write(&script, FETCH).with_context(|| format!("writing {}", script.display()))?;
    let status = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-To")
        .arg(to)
        .status()
        .context("starting Windows PowerShell")?;
    let _ = std::fs::remove_file(&script);
    anyhow::ensure!(
        status.success() && has_streamline(&to.join("Streamline").join("bin").join("x64")),
        "NVIDIA's files did not arrive (see above); the title runs without DLSS and frame generation"
    );
    Ok(())
}

/// `victory get-dlss`.
pub(crate) fn get_dlss() -> Result<()> {
    let to = nvidia_home()?;
    let _ = std::fs::remove_file(to.join("declined"));
    fetch(&to)
}

/// Asks once, at a start without NVIDIA's files, whether to fetch them.
fn offer_dlss() {
    let Ok(to) = nvidia_home() else { return };
    let declined = to.join("declined");
    if declined.exists() || !std::io::stdin().is_terminal() {
        println!(
            "No NVIDIA files: running without DLSS and frame generation (`victory get-dlss` fetches them)."
        );
        return;
    }
    println!(
        "NVIDIA's DLSS and frame generation files are not on this PC yet. They are NVIDIA's own,"
    );
    println!(
        "under NVIDIA's licences, and come from github.com/NVIDIA-RTX/Streamline (about 70 MB, once)."
    );
    print!("Download them now? [Y/n] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().read_line(&mut answer);
    if answer.trim().to_ascii_lowercase().starts_with('n') {
        let _ = std::fs::create_dir_all(&to);
        let _ = std::fs::write(&declined, "asked once; `victory get-dlss` fetches them\r\n");
        println!(
            "Not downloaded. `victory get-dlss` does it later; the title runs with its own upscaling."
        );
    } else if let Err(e) = fetch(&to) {
        println!("{e:#}");
    }
}

/// What a start needs once its settings are in the environment.
pub(crate) struct Ready {
    pub(crate) exe: PathBuf,
    pub(crate) series_s: bool,
}

/// Finds the title, puts the settings into the environment and names the
/// log file (`VICTORY_LOG_FILE`). Called first thing, before any thread of
/// ours is started and before logging is set up.
pub(crate) fn prepare(o: &Play) -> Result<Ready> {
    let program = std::env::current_exe().context("this program's own path")?;
    let here = program.parent().map(Path::to_path_buf).unwrap_or_default();
    let exe = match &o.exe {
        Some(exe) => exe.clone(),
        None => [here.join(GAME), PathBuf::from(GAME)].into_iter().find(|p| p.is_file()).with_context(|| {
            format!(
                "no {GAME} beside this program ({}): put the program into your own dump's folder, \
                 or name the title's executable (`victory play <path to {GAME}>`)",
                here.display()
            )
        })?,
    };
    anyhow::ensure!(exe.is_file(), "no {}", exe.display());
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    // (Windows' own long form `\\?\C:\...` back to the plain one.)
    let exe = PathBuf::from(exe.to_string_lossy().trim_start_matches(r"\\?\").to_owned());

    let home = home()?;
    std::fs::create_dir_all(&home).with_context(|| format!("creating {}", home.display()))?;
    let menu_file = home.join("victory-settings.txt");
    let menu = parse_menu(&std::fs::read_to_string(&menu_file).unwrap_or_default());
    let wants_dlss = menu
        .iter()
        .rev()
        .find(|(k, _)| k == "VICTORY_MENU_DLSS")
        .map_or(o.dlss.as_str(), |(_, v)| v.as_str())
        != "off";
    if wants_dlss && streamline_dir(&here).is_none() {
        offer_dlss();
    }
    let streamline = streamline_dir(&here);
    let (mut s, series_s) = settings(o, &menu, streamline.as_deref());
    if !std::env::var_os("VICTORY_NO_HOST_TUNE").is_some_and(|v| v == "1") {
        let hw = victory_hle::probe_host_hardware();
        apply_host_tuning(&mut s, o, &menu, &hw);
    }
    // Where the menu saves, and how it starts the title again (`--set` is not carried over).
    let quoted = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', "''"));
    s.insert(
        "VICTORY_MENU_FILE".to_owned(),
        menu_file.to_string_lossy().into_owned(),
    );
    s.insert(
        "VICTORY_MENU_PLAY".to_owned(),
        program.to_string_lossy().into_owned(),
    );
    s.insert(
        "VICTORY_MENU_ARGS".to_owned(),
        format!(
            "play {}{}{}{}{}",
            quoted(&exe),
            if o.no_framegen_ready {
                " --no-framegen-ready"
            } else {
                ""
            },
            if o.fast { " --fast" } else { "" },
            if o.rt != "off" {
                format!(" --rt {}", o.rt)
            } else {
                String::new()
            },
            o.upscaler
                .as_deref()
                .map_or_else(String::new, |upscaler| format!(" --upscaler {upscaler}")),
        ),
    );
    let log = log_file(&home.join("logs"))?;
    let console = if series_s { "series-s" } else { "series-x" };
    let line: Vec<String> = s.iter().map(|(k, v)| format!("{k}={v}")).collect();
    std::fs::write(
        &log,
        format!(
            "# console={console} build=release switches: {}\n",
            line.join(" ")
        ),
    )
    .with_context(|| format!("writing {}", log.display()))?;
    println!("Log: {}", log.display());
    s.insert(
        "VICTORY_LOG_FILE".to_owned(),
        log.to_string_lossy().into_owned(),
    );

    let leftover: Vec<String> = std::env::vars_os()
        .filter_map(|(k, _)| k.into_string().ok())
        .filter(|k| k.starts_with("VICTORY_") && !KEPT.contains(&k.as_str()))
        .collect();
    // SAFETY: the first thing this process does: no other thread of ours runs yet.
    unsafe {
        for k in leftover {
            std::env::remove_var(k);
        }
        for (k, v) in &s {
            std::env::set_var(k, v);
        }
    }
    Ok(Ready { exe, series_s })
}

/// After a start that went wrong in a window of its own (a double click):
/// the text stays until a key is pressed.
pub(crate) fn hold_window() {
    if std::io::stdin().is_terminal() {
        print!("Press Enter to close this window.");
        let _ = std::io::stdout().flush();
        let _ = std::io::stdin().read_line(&mut String::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Play {
        Play {
            exe: None,
            series_s: false,
            res: "1440".to_owned(),
            dlss: "quality".to_owned(),
            framegen: None,
            no_framegen_ready: false,
            fps: 1000,
            fast: false,
            rt: "off".to_owned(),
            upscaler: None,
            more: Vec::new(),
        }
    }

    #[test]
    fn a_plain_start_is_the_launchers() {
        let dir = Path::new(r"C:\nvidia");
        let (s, series_s) = settings(&options(), &[], Some(dir));
        assert!(!series_s);
        for (k, v) in SETTINGS {
            assert_eq!(s.get(*k).map(String::as_str), Some(*v), "{k}");
        }
        let get = |k: &str| s.get(k).map(String::as_str);
        assert_eq!(get("VICTORY_NATIVE_1440P"), Some("1"));
        assert_eq!(
            (get("VICTORY_DLSS"), get("VICTORY_DLSS_MODE")),
            (Some("1"), Some("quality"))
        );
        assert_eq!(get("VICTORY_STREAMLINE_DIR"), Some(r"C:\nvidia"));
        // frame generation ready, off, with a little memory held back for it
        assert_eq!(
            (get("VICTORY_FRAMEGEN"), get("VICTORY_FRAMEGEN_X")),
            (Some("1"), Some("0"))
        );
        assert_eq!(get("VICTORY_TEXTURE_ROOM_PERCENT"), Some("86"));
        assert_eq!(get("VICTORY_FRAME_INTERVAL_US"), Some("1000"));
        assert_eq!(get("VICTORY_UPSCALER"), None);
        assert_eq!(
            (get("VICTORY_MENU_DLSS"), get("VICTORY_MENU_FRAMEGEN")),
            (Some("quality"), Some("0"))
        );
        assert_eq!(
            (get("VICTORY_MENU_CONSOLE"), get("VICTORY_MENU_FPS")),
            (Some("series-x"), Some("1000"))
        );
    }

    #[test]
    fn without_nvidias_files_there_is_no_dlss() {
        let (s, _) = settings(&options(), &[], None);
        assert!(!s.contains_key("VICTORY_DLSS") && !s.contains_key("VICTORY_FRAMEGEN"));
        assert!(!s.contains_key("VICTORY_TEXTURE_ROOM_PERCENT"));
        assert_eq!(s.get("VICTORY_MENU_DLSS").map(String::as_str), Some("off"));
    }

    #[test]
    fn what_the_menu_saved_goes_over_the_options() {
        let menu = parse_menu(
            "# Saved by the F1 menu\r\nVICTORY_MENU_FRAMEGEN=6\r\nVICTORY_MENU_CONSOLE=series-s\r\n\
             VICTORY_MENU_DLSS=performance\r\nVICTORY_MENU_FPS=60\r\nVICTORY_BVH_BUILDER=\r\n\
             VICTORY_AMBIENT=0.5\r\nVICTORY_EARLY_DEPTH=\r\nnot a setting=1\r\n",
        );
        let (s, series_s) = settings(&options(), &menu, Some(Path::new("x")));
        let get = |k: &str| s.get(k).map(String::as_str);
        assert!(series_s);
        // the Series S profile has no picture size of its own
        assert_eq!(get("VICTORY_NATIVE_1440P"), None);
        assert_eq!(
            (get("VICTORY_DLSS_MODE"), get("VICTORY_FRAMEGEN_X")),
            (Some("performance"), Some("6"))
        );
        assert_eq!(get("VICTORY_TEXTURE_ROOM_PERCENT"), Some("80"));
        assert_eq!(get("VICTORY_FRAME_INTERVAL_US"), Some("16667"));
        // a switch with a value is set, an empty one unset; the menu's own choices are not switches
        assert_eq!(
            (get("VICTORY_AMBIENT"), get("VICTORY_EARLY_DEPTH")),
            (Some("0.5"), None)
        );
        assert_eq!(get("VICTORY_BVH_BUILDER"), None);
        assert_eq!(get("VICTORY_MENU_FRAMEGEN"), Some("6"));
    }

    #[test]
    fn options_and_set_are_applied() {
        let mut o = options();
        (o.res, o.dlss, o.framegen, o.fps) =
            ("1080to1440".to_owned(), "off".to_owned(), Some(4), 30);
        o.more = vec!["VICTORY_AMBIENT=0".to_owned(), "VICTORY_NEW = 2".to_owned()];
        let (s, _) = settings(&o, &[], Some(Path::new("x")));
        let get = |k: &str| s.get(k).map(String::as_str);
        assert_eq!(
            (get("VICTORY_RENDER_1080P"), get("VICTORY_NATIVE_1440P")),
            (Some("1"), None)
        );
        // no DLSS, so no frame generation either
        assert_eq!((get("VICTORY_DLSS"), get("VICTORY_FRAMEGEN")), (None, None));
        assert_eq!(get("VICTORY_FRAME_INTERVAL_US"), Some("33333"));
        assert_eq!(
            (get("VICTORY_AMBIENT"), get("VICTORY_NEW")),
            (Some("0"), Some("2"))
        );
    }

    #[test]
    fn upscaler_choice_distinguishes_an_omitted_auto_from_an_explicit_one() {
        let mut o = options();
        fn upscaler(s: &BTreeMap<String, String>) -> Option<&str> {
            s.get("VICTORY_UPSCALER").map(String::as_str)
        }

        // A direct `victory play` that did not name the new switch keeps the
        // old title path. The launcher names `auto` explicitly.
        assert_eq!(upscaler(&settings(&o, &[], None).0), None);
        o.upscaler = Some("auto".to_owned());
        assert_eq!(upscaler(&settings(&o, &[], None).0), Some("auto"));

        // F1 choices override the command line, including AUTO from older
        // settings files that encoded it as an empty value. An explicit set
        // is applied after both, as documented by `settings`.
        let saved = parse_menu("VICTORY_UPSCALER=lanczos\r\n");
        assert_eq!(upscaler(&settings(&o, &saved, None).0), Some("lanczos"));
        let old_auto = parse_menu("VICTORY_UPSCALER=\r\n");
        assert_eq!(upscaler(&settings(&o, &old_auto, None).0), Some("auto"));
        o.more = vec!["VICTORY_UPSCALER=off".to_owned()];
        assert_eq!(upscaler(&settings(&o, &saved, None).0), Some("off"));
    }

    #[test]
    fn the_wide_picture_sets_the_display_size() {
        let mut o = options();
        o.res = "wide".to_owned();
        let (s, _) = settings(&o, &[], Some(Path::new("x")));
        let get = |k: &str| s.get(k).map(String::as_str);
        assert_eq!(
            (get("VICTORY_NATIVE_1440P"), get("VICTORY_DISPLAY_WIDE")),
            (Some("1"), Some("5120x1440"))
        );
        assert_eq!(
            (get("VICTORY_MENU_RES"), get("VICTORY_RENDER_1080P")),
            (Some("wide"), None)
        );
        // the Series S profile has no picture size of its own, wide included
        o.series_s = true;
        let (s, _) = settings(&o, &[], Some(Path::new("x")));
        assert_eq!(
            (s.get("VICTORY_DISPLAY_WIDE"), s.get("VICTORY_NATIVE_1440P")),
            (None, None)
        );
        // the picture the F1 menu saved is accepted too
        let menu = parse_menu("VICTORY_MENU_RES=wide\r\n");
        let (s, _) = settings(&options(), &menu, Some(Path::new("x")));
        assert_eq!(
            s.get("VICTORY_DISPLAY_WIDE").map(String::as_str),
            Some("5120x1440")
        );
        // and 21:9, from the command line or the menu
        let mut o = options();
        o.res = "ultrawide".to_owned();
        let (s, _) = settings(&o, &[], Some(Path::new("x")));
        let get = |k: &str| s.get(k).map(String::as_str);
        assert_eq!(
            (get("VICTORY_NATIVE_1440P"), get("VICTORY_DISPLAY_WIDE")),
            (Some("1"), Some("3440x1440"))
        );
        let menu = parse_menu("VICTORY_MENU_RES=ultrawide\r\n");
        let (s, _) = settings(&options(), &menu, Some(Path::new("x")));
        assert_eq!(
            s.get("VICTORY_DISPLAY_WIDE").map(String::as_str),
            Some("3440x1440")
        );
    }

    #[test]
    fn stamps_are_dates() {
        assert_eq!(stamp(0), "19700101-000000");
        assert_eq!(stamp(1_795_753_200), "20261127-042000");
        assert_eq!(stamp(951_782_400), "20000229-000000");
    }

    #[test]
    fn host_tuning_fits_dual_ccd_16gb_ram_and_8gb_rtx30_without_clobbering_overrides() {
        let mut o = options();
        o.fast = true;
        o.more = vec!["VICTORY_DSTORAGE_WORKERS=10".to_owned()];
        let menu = parse_menu("VICTORY_VRAM_AUTO_TARGETS=0\r\n");
        let (mut s, _) = settings(&o, &menu, Some(Path::new(r"C:\nvidia")));
        let hw = victory_hle::HostHardware {
            logical_cpus: 24,
            dual_ccd: true,
            ram_mib: 16_306,
            vram_mib: 8_192,
            gpu_name: "NVIDIA GeForce RTX 3070".to_owned(),
        };
        apply_host_tuning(&mut s, &o, &menu, &hw);
        let get = |k: &str| s.get(k).map(String::as_str);

        // RTX 3070 drops dead frame-gen holdback, caps raw resident VRAM at
        // 94 % and keeps `VICTORY_LEVELS_ON_DEMAND=0` (`VICTORY_HELD_LEVELS`).
        assert_eq!(get("VICTORY_FRAMEGEN"), None);
        assert_eq!(get("VICTORY_TEXTURE_ROOM_PERCENT"), None);
        assert_eq!(get("VICTORY_MENU_FRAMEGEN"), Some("0"));
        assert_eq!(get("VICTORY_STREAMLINE_PRESENT"), Some("1"));
        assert_eq!(get("VICTORY_RESIDENT_CAP_PERCENT"), Some("94"));
        assert_eq!(get("VICTORY_TARGETS_SETTLE_MIN_MB"), Some("960"));
        assert_eq!(get("VICTORY_LEVELS_ON_DEMAND"), Some("0"));

        // Ryzen 9 5900X (24 threads, 2 CCDs) + 16 GB RAM: leaves DirectStorage
        // workers (32) and staging (512 MiB) unthrottled at HLE defaults.
        assert_eq!(get("VICTORY_CCD_SPLIT"), Some("1"));
        assert_eq!(get("VICTORY_THIN_THREADS"), Some("8"));
        assert_eq!(get("VICTORY_LAND_THREADS"), Some("6"));
        assert_eq!(get("VICTORY_TIGHT_RAM"), Some("1"));
        assert_eq!(get("VICTORY_DSTORAGE_STAGING_MB"), None);
        assert_eq!(get("VICTORY_PIPELINE_WORKERS"), Some("5"));
        assert_eq!(get("VICTORY_PIPELINE_SLOW_WORKERS"), Some("0"));

        // Explicit `--set` and saved F1 menu choices win over host defaults.
        assert_eq!(get("VICTORY_DSTORAGE_WORKERS"), Some("10"));
        assert_eq!(get("VICTORY_VRAM_AUTO_TARGETS"), Some("0"));

        // Without `--set VICTORY_DSTORAGE_WORKERS`, host tuning does not cap it at 8.
        let mut o_default = options();
        o_default.fast = true;
        let (mut s_default, _) = settings(&o_default, &[], Some(Path::new(r"C:\nvidia")));
        apply_host_tuning(&mut s_default, &o_default, &[], &hw);
        assert_eq!(s_default.get("VICTORY_DSTORAGE_WORKERS"), None);
        assert_eq!(s_default.get("VICTORY_DSTORAGE_STAGING_MB"), None);
        assert_eq!(
            s_default
                .get("VICTORY_RESIDENT_CAP_PERCENT")
                .map(String::as_str),
            Some("94")
        );
        assert_eq!(
            s_default.get("VICTORY_FAST_REFRESH").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            s_default.get("VICTORY_WIDE_SPIN").map(String::as_str),
            Some("50")
        );
        assert_eq!(
            s_default.get("VICTORY_DSTORAGE_CAP").map(String::as_str),
            Some("1")
        );
    }

    #[test]
    fn rt_preset_from_cli_or_saved_menu_enables_bvh_and_lowers_8gb_resident_cap() {
        let hw = victory_hle::HostHardware {
            logical_cpus: 24,
            dual_ccd: true,
            ram_mib: 16_306,
            vram_mib: 8_192,
            gpu_name: "NVIDIA GeForce RTX 3070".to_owned(),
        };
        let menu = parse_menu("VICTORY_RT_PRESET=medium\r\n");
        let (mut s, _) = settings(&options(), &menu, Some(Path::new(r"C:\nvidia")));
        apply_host_tuning(&mut s, &options(), &menu, &hw);
        assert_eq!(
            s.get("VICTORY_RT_PRESET").map(String::as_str),
            Some("medium")
        );
        assert_eq!(s.get("VICTORY_RT_NATIVE").map(String::as_str), Some("1"));
        assert_eq!(s.get("VICTORY_BVH_BUILDER").map(String::as_str), Some("1"));
        assert_eq!(
            s.get("VICTORY_RESIDENT_CAP_PERCENT").map(String::as_str),
            Some("84")
        );

        let mut o = options();
        o.rt = "high".to_owned();
        o.upscaler = Some("lanczos".to_owned());
        let (mut s_cli, _) = settings(&o, &[], None);
        apply_host_tuning(&mut s_cli, &o, &[], &hw);
        assert_eq!(
            s_cli.get("VICTORY_RT_PRESET").map(String::as_str),
            Some("high")
        );
        assert_eq!(
            s_cli.get("VICTORY_UPSCALER").map(String::as_str),
            Some("lanczos")
        );
        assert_eq!(
            s_cli.get("VICTORY_RT_NATIVE").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            s_cli.get("VICTORY_BVH_BUILDER").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            s_cli
                .get("VICTORY_RESIDENT_CAP_PERCENT")
                .map(String::as_str),
            Some("82")
        );
    }
}
