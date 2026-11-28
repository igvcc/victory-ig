//! Which processors our own threads run on, where a processor has two kinds
//! of cores, or two last-level caches (CCDs). `cpu_sets` and
//! `keep_on_fast_cores` are fxceless/victory-fork's (`framelog.rs`, commit
//! 0b0074e0, GPL-3.0-or-later, as this).

/// A logical processor set of group 0: `(id, efficiency_class, llc_index)`.
type CpuSet = (u32, u8, u8);

/// The system's processor sets of group 0: each one's id, its efficiency
/// class (higher is faster) and its last-level cache index (on multi-CCD
/// Ryzen processors each CCD has its own 32 MB L3 index).
fn cpu_sets() -> Vec<CpuSet> {
    use windows_sys::Win32::System::SystemInformation::{GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut bytes = 0u32;
    // SAFETY: a size query, then the call into a buffer of that size.
    unsafe { GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut bytes, GetCurrentProcess(), 0) };
    let mut buffer = vec![0u64; (bytes as usize).div_ceil(8).max(1)];
    // SAFETY: as above; the buffer holds `bytes` bytes, aligned for the records.
    let ok = unsafe { GetSystemCpuSetInformation(buffer.as_mut_ptr().cast(), bytes, &mut bytes, GetCurrentProcess(), 0) };
    let mut sets = Vec::new();
    let mut at = 0usize;
    while ok != 0 && at + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= bytes as usize {
        // SAFETY: a record inside the buffer; each says its own size.
        let info = unsafe { &*(buffer.as_ptr().cast::<u8>().add(at).cast::<SYSTEM_CPU_SET_INFORMATION>()) };
        if info.Size == 0 {
            break;
        }
        // SAFETY: the record's type is CpuSet (the only one there is).
        let set = unsafe { &info.Anonymous.CpuSet };
        if set.Group == 0 {
            sets.push((set.Id, set.EfficiencyClass, set.LastLevelCacheIndex));
        }
        at += info.Size as usize;
    }
    sets
}

/// The sets of the fastest class, if there are slower ones too.
fn fast_of(sets: &[CpuSet]) -> Vec<u32> {
    let best = sets.iter().map(|c| c.1).max().unwrap_or(0);
    let fast: Vec<u32> = sets.iter().filter(|c| c.1 == best).map(|c| c.0).collect();
    if fast.len() == sets.len() { Vec::new() } else { fast }
}

/// Where all cores have one efficiency class and two or more last-level
/// caches of at least eight logical processors (such as a Ryzen 9 5900X:
/// 12 on `LLC=0` and 12 on `LLC=12`), splits them into the first L3 cache
/// (for the submitting thread and the helpers it waits for, so their shared
/// structures stay inside one 32 MB L3 without Infinity Fabric hops) and the
/// other L3 caches (for list translation and pipeline workers). Empty otherwise.
fn ccd_split_of(sets: &[CpuSet]) -> (Vec<u32>, Vec<u32>) {
    if !fast_of(sets).is_empty() || sets.len() < 16 {
        return (Vec::new(), Vec::new());
    }
    let first_llc = sets[0].2;
    let primary: Vec<u32> = sets.iter().filter(|c| c.2 == first_llc).map(|c| c.0).collect();
    let secondary: Vec<u32> = sets.iter().filter(|c| c.2 != first_llc).map(|c| c.0).collect();
    if primary.len() >= 8 && secondary.len() >= 8 {
        (primary, secondary)
    } else {
        (Vec::new(), Vec::new())
    }
}

/// Whether the host processor has two or more uniform-efficiency CCDs of at
/// least eight logical processors each ([`ccd_split_of`]).
pub(crate) fn has_dual_ccd() -> bool {
    !ccd_split_of(&cpu_sets()).0.is_empty()
}

/// `VICTORY_CCD_SPLIT=1` (off by default): on a uniform-core processor with
/// two or more CCDs ([`ccd_split_of`]), keeps the submitting thread and its
/// fork-join helpers (`victory-wide`, `victory-land`, `victory-relay`) on the
/// first CCD's L3 cache and steers background translators (`victory-list`,
/// `victory-under`, `victory-pipelines`) to the other CCD(s).
fn ccd_split() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_CCD_SPLIT").is_some_and(|v| v == "1"))
}

/// `VICTORY_FAST_CORES`: 0: no thread asks; 1: the threads a frame waits for
/// one by one; 2 (the default): the threads they share their work with too;
/// 3: those that work beside the rest as well (lists translated, descriptors
/// made): more threads by then than the fast cores run at a time, while the
/// slow ones stood idle.
fn stage() -> u32 {
    static STAGE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *STAGE.get_or_init(|| std::env::var("VICTORY_FAST_CORES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(2))
}

/// Asks the system to run the calling thread, which a frame waits for, on
/// the fast cores only, where the processor has two kinds. That fork's submit
/// thread was found on a slow one in 1,529 looks of 24,021. (A selection of
/// processors is a preference the scheduler keeps unless nothing of it is
/// free.) The title's threads are not asked for.
pub(crate) fn keep_on_fast_cores(what: &str) {
    ask(what, 1);
}

/// [`keep_on_fast_cores`] for one of the threads a submission's preparing or
/// a landing shares its work with.
pub(crate) fn keep_helper_on_fast_cores(what: &str) {
    ask(what, 2);
}

/// [`keep_on_fast_cores`] for one of many threads whose work is ahead of what
/// a frame waits for.
pub(crate) fn keep_many_on_fast_cores(what: &str) {
    ask(what, 3);
}

/// With `VICTORY_CCD_SPLIT=1`, asks the system to run background workers
/// (such as host pipeline compilation) on the secondary CCD(s) so they do not
/// evict L3 lines of the submitting thread's CCD. No priority change.
pub(crate) fn keep_background_on_other_ccd(what: &str) {
    if !ccd_split() {
        return;
    }
    let (_, secondary, of) = chosen_sets();
    if !secondary.is_empty() {
        select_sets(what, secondary, *of, "secondary CCD");
    }
}

/// Cached `(primary_or_fast, secondary_ccd, total_sets)`.
fn chosen_sets() -> &'static (Vec<u32>, Vec<u32>, usize) {
    static SETS: std::sync::OnceLock<(Vec<u32>, Vec<u32>, usize)> = std::sync::OnceLock::new();
    SETS.get_or_init(|| {
        let sets = cpu_sets();
        let fast = fast_of(&sets);
        if !fast.is_empty() {
            return (fast, Vec::new(), sets.len());
        }
        if ccd_split() {
            let (primary, secondary) = ccd_split_of(&sets);
            return (primary, secondary, sets.len());
        }
        (Vec::new(), Vec::new(), sets.len())
    })
}

fn select_sets(what: &str, ids: &[u32], of: usize, kind: &str) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadSelectedCpuSets};
    // SAFETY: our own thread and a list of the system's own set ids.
    let ok = unsafe { SetThreadSelectedCpuSets(GetCurrentThread(), ids.as_ptr(), ids.len() as u32) };
    if ok == 0 {
        tracing::warn!(what, kind, error = %std::io::Error::last_os_error(), "the thread could not be kept on the chosen CPU sets");
    } else {
        tracing::info!(what, kind, selected = ids.len(), of, "the thread is kept on a CPU set group");
    }
}

/// The priority our own threads that a frame waits for, and those they share
/// their work with, run at (`VICTORY_HELPER_PRIORITY=<n>`, a thread priority
/// from -2 to 2; not given: as made, normal, the submitting thread above
/// normal). A frame's timeline in the first gameplay area (run timeline,
/// 2026-11-26) had such threads woken and not running yet for 4-11 ms of its
/// chain: the listing threads up to 5.4 ms at a time, while the title's own
/// workers held every processor.
fn helper_priority() -> Option<i32> {
    static PRIORITY: std::sync::OnceLock<Option<i32>> = std::sync::OnceLock::new();
    *PRIORITY.get_or_init(|| {
        std::env::var("VICTORY_HELPER_PRIORITY").ok().and_then(|v| v.trim().parse::<i32>().ok()).map(|p| p.clamp(-2, 2))
    })
}

/// How many `victory-land` helper threads remain on the primary CCD when
/// `VICTORY_CCD_SPLIT=1` is active: `victory-relay` itself also runs on the
/// primary CCD, so keeping at most one helper there gives 2 landing threads on
/// CCD0 and steers the rest to the secondary CCD without starving `wide` or
/// `victory-submit` while `relay` waits idle for the card.
const PRIMARY_LAND_HELPERS: usize = 1;

/// Whether a helper thread (`from == 2`) should be placed on the secondary CCD
/// under `VICTORY_CCD_SPLIT=1` to avoid oversubscribing the primary CCD.
pub(crate) fn helper_prefers_secondary_ccd(what: &str, land_index: usize) -> bool {
    what == "victory-land" && land_index >= PRIMARY_LAND_HELPERS
}

/// Steers a `victory-land` helper beyond [`PRIMARY_LAND_HELPERS`] to the
/// secondary CCD under `VICTORY_CCD_SPLIT=1` (`true` if placed there).
fn balance_land_helper(what: &str, secondary: &[u32], of: usize) -> bool {
    if what != "victory-land" || secondary.is_empty() {
        return false;
    }
    static LAND_HELPERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let idx = LAND_HELPERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if helper_prefers_secondary_ccd(what, idx) {
        select_sets(what, secondary, of, "secondary CCD");
        true
    } else {
        false
    }
}

fn ask(what: &str, from: u32) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};
    if let Some(priority) = helper_priority() {
        // SAFETY: this thread's own priority.
        let set = unsafe { SetThreadPriority(GetCurrentThread(), priority) } != 0;
        tracing::debug!(what, priority, set, "the thread's priority (VICTORY_HELPER_PRIORITY)");
    }
    let (primary, secondary, of) = chosen_sets();
    // With a multi-CCD split, ahead-of-frame pools (`from == 3`: list
    // translation, under-writes) go to the secondary CCD even while `stage()`
    // is the default 2.
    if from == 3 && !secondary.is_empty() {
        select_sets(what, secondary, *of, "secondary CCD");
        return;
    }
    if from == 2 && balance_land_helper(what, secondary, *of) {
        return;
    }
    if stage() < from || primary.is_empty() {
        return;
    }
    let kind = if secondary.is_empty() { "fast cores" } else { "primary CCD" };
    select_sets(what, primary, *of, kind);
}

/// Whether the threads the submitting thread waits for run at its priority
/// (`VICTORY_HELPER_PRIORITY`, on unless `0`; `VICTORY_AB` can flip it while
/// the title runs): above normal, ahead of the title's threads and of the
/// threads that translate lists. They are the threads that spread its work
/// (`shadow::wide`, the pools of `land`), the one that makes the heaps'
/// records and the one that passes over the heap's views beside the lists.
///
/// On a processor with six cores (i5-12400F, 12 threads) the title's threads
/// and eight translating lists kept every core busy, and the submitting
/// thread (above normal since `queue::behind`) stood waiting for helpers at
/// normal priority that were not running. Measured with `VICTORY_AB` in one
/// run (run10, Series S at 540p, medians of 5-second windows in the world,
/// off / on): 8.6 / 9.6 fps, refreshes 23.1 / 17.6 ms a frame, waiting for
/// the heaps' records 6.2 / 2.5 ms, the card idle behind the submitting
/// thread 24.7 / 13.2 ms. Lowering the translating threads below normal as
/// well made each list call about 5 % slower, with no clear gain of its own.
fn helpers_raised() -> bool {
    crate::toggled!("VICTORY_HELPER_PRIORITY")
}

/// A helper's priority ([`helpers_raised`]). [`Self::keep`] is called before
/// each piece of work; it asks the system only when the switch has changed.
pub(crate) struct Priority {
    applied: Option<bool>,
}

impl Priority {
    pub(crate) fn new() -> Self {
        let mut priority = Self { applied: None };
        priority.keep();
        priority
    }

    pub(crate) fn keep(&mut self) {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_NORMAL,
        };
        let on = helpers_raised();
        if self.applied == Some(on) {
            return;
        }
        let priority = if on { THREAD_PRIORITY_ABOVE_NORMAL } else { THREAD_PRIORITY_NORMAL };
        // SAFETY: our own thread.
        unsafe { SetThreadPriority(GetCurrentThread(), priority) };
        self.applied = Some(on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fast_cores_are_those_of_the_best_class_if_there_is_a_worse_one() {
        assert_eq!(fast_of(&[(256, 1, 0), (257, 1, 0), (258, 0, 0)]), [256, 257]);
        assert!(fast_of(&[(256, 0, 0), (257, 0, 0)]).is_empty());
        assert!(fast_of(&[]).is_empty());
        assert!(!cpu_sets().is_empty());
        std::thread::spawn(|| keep_on_fast_cores("test")).join().unwrap();
    }

    #[test]
    fn dual_ccd_processors_split_by_last_level_cache_index() {
        // 12 logical processors on LLC=0 and 12 on LLC=12 (Ryzen 9 5900X).
        let ryzen_5900x: Vec<CpuSet> = (0..24)
            .map(|lp| (0x100 + lp, 0, if lp < 12 { 0 } else { 12 }))
            .collect();
        let (ccd0, ccd1) = ccd_split_of(&ryzen_5900x);
        assert_eq!(ccd0.len(), 12);
        assert_eq!(ccd1.len(), 12);
        assert_eq!(ccd0[0], 0x100);
        assert_eq!(ccd1[0], 0x10c);

        // Single-CCD 8-core (16 threads, one LLC): not split.
        let single_ccd: Vec<CpuSet> = (0..16).map(|lp| (0x100 + lp, 0, 0)).collect();
        assert_eq!(ccd_split_of(&single_ccd), (Vec::new(), Vec::new()));

        // Hybrid P/E processor: efficiency classes win over LLC splitting.
        let hybrid: Vec<CpuSet> = (0..24)
            .map(|lp| (0x100 + lp, if lp < 16 { 1 } else { 0 }, if lp < 16 { 0 } else { 1 }))
            .collect();
        assert_eq!(ccd_split_of(&hybrid), (Vec::new(), Vec::new()));
    }

    #[test]
    fn dual_ccd_balances_land_helpers_off_primary_ccd() {
        assert!(!helper_prefers_secondary_ccd("victory-wide", 0));
        assert!(!helper_prefers_secondary_ccd("victory-wide", 5));
        assert!(!helper_prefers_secondary_ccd("victory-land", 0));
        assert!(helper_prefers_secondary_ccd("victory-land", 1));
        assert!(helper_prefers_secondary_ccd("victory-land", 4));
    }
}
