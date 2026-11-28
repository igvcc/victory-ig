//! Shared Sony PlayStation HID support (DualSense and DualShock 4):
//! common input layout helpers, XInput-first slot assignment, and the Windows
//! HID discovery, reader, and rumble transport.

use super::{
    A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PADS, PadState, RIGHT, RIGHT_SHOULDER,
    RIGHT_STICK, UP, VIEW, X, Y,
};

#[cfg(windows)]
pub(super) const SONY: u16 = 0x054C;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Off,
    Auto,
    Both,
}

#[cfg(any(windows, test))]
pub(super) fn mode_from_env(var: &str) -> Mode {
    match std::env::var(var).as_deref() {
        Ok("0") => Mode::Off,
        Ok("1") => Mode::Both,
        _ => Mode::Auto,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeviceKind {
    DualSense,
    DualShock4 { dongle: bool },
}

impl DeviceKind {
    #[cfg(windows)]
    pub(super) fn from_product(product: u16) -> Option<Self> {
        if super::dualsense::PRODUCTS.contains(&product) {
            Some(Self::DualSense)
        } else if product == super::dualshock::DONGLE {
            Some(Self::DualShock4 { dongle: true })
        } else if super::dualshock::PRODUCTS.contains(&product) {
            Some(Self::DualShock4 { dongle: false })
        } else {
            None
        }
    }

    #[cfg(windows)]
    fn name(self) -> &'static str {
        match self {
            Self::DualSense => "DualSense",
            Self::DualShock4 { dongle: true } => "DualShock 4 wireless adaptor",
            Self::DualShock4 { dongle: false } => "DualShock 4",
        }
    }

    #[cfg(windows)]
    fn enabled(self) -> bool {
        match self {
            Self::DualSense => super::dualsense::mode() != Mode::Off,
            Self::DualShock4 { .. } => super::dualshock::mode() != Mode::Off,
        }
    }

    #[cfg(windows)]
    fn parse(self, report: &[u8], bluetooth: bool) -> Option<PadState> {
        match self {
            Self::DualSense => super::dualsense::parse(report, bluetooth),
            Self::DualShock4 { dongle: true } if super::dualshock::is_dongle_disconnected(report) => {
                None
            }
            Self::DualShock4 { .. } => super::dualshock::parse(report, bluetooth),
        }
    }
}

/// The D-pad hat (low nibble of the first button byte): 0 up, clockwise in
/// eighths, 8 and above centred.
pub(super) fn hat(value: u8) -> u32 {
    match value & 0xF {
        0 => UP,
        1 => UP | RIGHT,
        2 => RIGHT,
        3 => RIGHT | DOWN,
        4 => DOWN,
        5 => DOWN | LEFT,
        6 => LEFT,
        7 => LEFT | UP,
        _ => 0,
    }
}

/// Face buttons in the first button byte, the rest in the second and third
/// (the PS button and the mute button have no console pad button).
pub(super) const BUTTONS: [(usize, u8, u32); 11] = [
    (0, 0x10, X), // square
    (0, 0x20, A), // cross
    (0, 0x40, B), // circle
    (0, 0x80, Y), // triangle
    (1, 0x01, LEFT_SHOULDER),
    (1, 0x02, RIGHT_SHOULDER),
    (1, 0x10, VIEW), // share / create
    (1, 0x20, MENU), // options
    (1, 0x40, LEFT_STICK),
    (1, 0x80, RIGHT_STICK),
    (2, 0x02, VIEW), // touchpad click
];

/// Parses the common Sony stick, button, and trigger slices at the given
/// offsets within `report`, returning `None` if `report` is too short.
pub(super) fn parse_common(
    report: &[u8],
    sticks: usize,
    triggers: usize,
    buttons: usize,
) -> Option<PadState> {
    if report.len() < sticks + 4 || report.len() < triggers + 2 || report.len() < buttons + 3 {
        return None;
    }
    let bytes = &report[buttons..buttons + 3];
    // 0 to 255 with 128 centred; down is positive on the pad, up here.
    let axis = |v: u8| ((f32::from(v) - 127.5) / 127.5).clamp(-1.0, 1.0);
    Some(PadState {
        buttons: BUTTONS
            .iter()
            .filter(|&&(byte, mask, _)| bytes[byte] & mask != 0)
            .fold(hat(bytes[0]), |all, &(_, _, bit)| all | bit),
        left_trigger: f32::from(report[triggers]) / 255.0,
        right_trigger: f32::from(report[triggers + 1]) / 255.0,
        left_x: axis(report[sticks]),
        left_y: -axis(report[sticks + 1]),
        right_x: axis(report[sticks + 2]),
        right_y: -axis(report[sticks + 3]),
    })
}

/// The Bluetooth address in a pairing feature report (the address at 1..7 on
/// both transports), `None` when it is too short or all zeros.
pub(super) fn mac(pairing: &[u8]) -> Option<[u8; 6]> {
    let mac: [u8; 6] = pairing.get(1..7)?.try_into().ok()?;
    (mac != [0; 6]).then_some(mac)
}

/// XInput does not identify the corresponding physical HID device. Prefer
/// it in automatic mode. If both sources are requested, retain the slot of
/// every connected HID pad unless that slot has been claimed by XInput.
#[cfg(test)]
pub(super) fn slots(
    mode: Mode,
    xinput: [Option<PadState>; PADS],
    assigned: &mut [Option<u64>; PADS],
    hid: impl FnOnce() -> Vec<(u64, PadState)>,
) -> [Option<PadState>; PADS] {
    if mode == Mode::Off || mode == Mode::Auto && xinput.iter().any(Option::is_some) {
        assigned.fill(None);
        return xinput;
    }
    assign_slots(xinput, assigned, &hid())
}

/// Same XInput-first policy across both DualSense and DualShock 4 modes,
/// sharing one slot assignment table so connection ids never collide.
#[cfg(any(windows, test))]
pub(super) fn slots_for(
    dualsense: Mode,
    dualshock: Mode,
    xinput: [Option<PadState>; PADS],
    assigned: &mut [Option<u64>; PADS],
    hid: impl FnOnce() -> Vec<(u64, DeviceKind, PadState)>,
) -> [Option<PadState>; PADS] {
    let any_xinput = xinput.iter().any(Option::is_some);
    let want_dualsense = dualsense == Mode::Both || (dualsense == Mode::Auto && !any_xinput);
    let want_dualshock = dualshock == Mode::Both || (dualshock == Mode::Auto && !any_xinput);
    if !want_dualsense && !want_dualshock {
        assigned.fill(None);
        return xinput;
    }
    let pads: Vec<(u64, PadState)> = hid()
        .into_iter()
        .filter(|(_, kind, _)| match kind {
            DeviceKind::DualSense => want_dualsense,
            DeviceKind::DualShock4 { .. } => want_dualshock,
        })
        .map(|(id, _, state)| (id, state))
        .collect();
    assign_slots(xinput, assigned, &pads)
}

fn assign_slots(
    mut xinput: [Option<PadState>; PADS],
    assigned: &mut [Option<u64>; PADS],
    pads: &[(u64, PadState)],
) -> [Option<PadState>; PADS] {
    for (slot, owner) in xinput.iter_mut().zip(assigned.iter_mut()) {
        if slot.is_none()
            && let Some((_, state)) = pads.iter().find(|(id, _)| Some(*id) == *owner)
        {
            *slot = Some(*state);
        } else {
            *owner = None;
        }
    }
    for &(id, state) in pads {
        if assigned.contains(&Some(id)) {
            continue;
        }
        let Some(slot) = xinput.iter().position(Option::is_none) else {
            break;
        };
        xinput[slot] = Some(state);
        assigned[slot] = Some(id);
    }
    xinput
}

#[cfg(windows)]
pub(super) use host::{pads, rumble};

#[cfg(windows)]
mod host {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{LazyLock, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA,
        SP_DEVICE_INTERFACE_DETAIL_DATA_W, SetupDiDestroyDeviceInfoList,
        SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
    };
    use windows_sys::Win32::Devices::HumanInterfaceDevice::{
        HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS, HidD_FreePreparsedData,
        HidD_GetAttributes, HidD_GetFeature, HidD_GetHidGuid, HidD_GetPreparsedData,
        HidD_SetOutputReport, HidP_GetCaps,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
        INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        ReadFile, WriteFile,
    };
    use windows_sys::Win32::System::IO::{
        CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, SetEvent, WaitForMultipleObjects,
    };

    use super::{DeviceKind, PadState, SONY, mac};
    use crate::modules::gameinput::dualshock;

    /// How often to look for newly connected pads.
    const SCAN: Duration = Duration::from_secs(2);

    /// A pad in full-report mode sends reports all the time (hundreds a
    /// second); this long without one and we ask it whether it is still
    /// there. Over Bluetooth Windows can keep the device after the pad is
    /// switched off or out of range, and a read then waits for ever.
    const QUIET_MS: u32 = 500;

    /// Wait bound for a single overlapped USB output write so a stalling pad
    /// never blocks its reader thread indefinitely.
    const WRITE_TIMEOUT_MS: u32 = 50;

    struct Pad {
        /// This connection's: a pad that reconnects gets a new one.
        id: u64,
        kind: DeviceKind,
        path: Vec<u16>,
        /// The pad's Bluetooth address, the same over USB and Bluetooth:
        /// one pad seen through both is opened once.
        mac: Option<[u8; 6]>,
        /// `None` until the first report, and while the pad is silent.
        state: Option<PadState>,
        /// Last 8-bit `(low, high)` motor speeds requested for deduplication.
        last_rumble: (u8, u8),
        /// Pending rumble speeds for the reader thread to transmit.
        pending_rumble: Option<(u16, u16)>,
        /// Auto-reset event signalled when `pending_rumble` is updated; owned by
        /// the reader thread and closed only after the pad leaves `PADS`.
        wake_event: usize,
    }

    /// The open pads, in the order they were found.
    static PADS: Mutex<Vec<Pad>> = Mutex::new(Vec::new());

    fn lock() -> std::sync::MutexGuard<'static, Vec<Pad>> {
        PADS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Paths found to be a pad already open over its other transport, with
    /// its address: not opened again on every scan (feature reports and a log
    /// line each time) while that pad stays open.
    static TWINS: Mutex<Vec<(Vec<u16>, [u8; 6])>> = Mutex::new(Vec::new());

    /// The open pads' latest states with their connection ids and kinds, oldest
    /// connection first, without the pads that are silent or yet to report;
    /// the first call starts looking for them.
    pub(in super::super) fn pads() -> Vec<(u64, DeviceKind, PadState)> {
        static STARTED: LazyLock<()> = LazyLock::new(|| {
            std::thread::spawn(|| {
                loop {
                    scan();
                    std::thread::sleep(SCAN);
                }
            });
        });
        LazyLock::force(&STARTED);
        lock()
            .iter()
            .filter_map(|pad| Some((pad.id, pad.kind, pad.state?)))
            .collect()
    }

    /// Queues a rumble update for HID pad `id`; never blocks on device I/O.
    pub(in super::super) fn rumble(id: u64, low: u16, high: u16) {
        let low_byte = (low >> 8) as u8;
        let high_byte = (high >> 8) as u8;
        let mut pads = lock();
        let Some(pad) = pads.iter_mut().find(|pad| pad.id == id) else {
            return;
        };
        if !matches!(pad.kind, DeviceKind::DualShock4 { .. }) {
            return;
        }
        if pad.last_rumble == (low_byte, high_byte) {
            return;
        }
        pad.last_rumble = (low_byte, high_byte);
        pad.pending_rumble = Some((low, high));
        if pad.wake_event != 0 {
            // SAFETY: `wake_event` stays valid until `read` removes this `Pad` from `PADS`.
            unsafe { SetEvent(pad.wake_event as HANDLE) };
        }
    }

    /// Windows sizes each report buffer for its top-level HID collection.
    /// The calibration and pairing reports use the same feature buffer.
    struct Reports {
        input: Vec<u8>,
        feature: Vec<u8>,
        output_len: usize,
    }

    impl Reports {
        fn for_device(handle: HANDLE) -> Option<Self> {
            let mut data = 0;
            // SAFETY: the device is open and the output is writable.
            if !unsafe { HidD_GetPreparsedData(handle, &mut data) } {
                return None;
            }
            let mut caps = HIDP_CAPS::default();
            // SAFETY: `data` was obtained above and is released after its last use.
            let status = unsafe { HidP_GetCaps(data, &mut caps) };
            // SAFETY: `data` was obtained above and is no longer used after this call.
            unsafe { HidD_FreePreparsedData(data) };
            if status != HIDP_STATUS_SUCCESS
                || caps.InputReportByteLength == 0
                || caps.FeatureReportByteLength == 0
            {
                return None;
            }
            Some(Self {
                input: vec![0; usize::from(caps.InputReportByteLength)],
                feature: vec![0; usize::from(caps.FeatureReportByteLength)],
                output_len: usize::from(caps.OutputReportByteLength),
            })
        }
    }

    /// Feature report `id` into `buffer` (its first byte), `false` when the
    /// pad did not answer. A round trip to the pad, so over Bluetooth it also
    /// tells whether the pad is still there.
    fn feature(handle: HANDLE, id: u8, buffer: &mut [u8]) -> bool {
        buffer.fill(0);
        buffer[0] = id;
        // SAFETY: the buffer is as long as we say.
        unsafe { HidD_GetFeature(handle, buffer.as_mut_ptr().cast(), buffer.len() as u32) }
    }

    /// Asks for the calibration report: over Bluetooth it switches a pad to
    /// full reports (`0x31` on DualSense, `0x11` on DualShock 4), again after
    /// it reconnected. `false` when the pad did not answer.
    fn full_reports(handle: HANDLE, kind: DeviceKind, bluetooth: bool, buffer: &mut [u8]) -> bool {
        let report_id = match (kind, bluetooth) {
            (DeviceKind::DualShock4 { .. }, false) => 0x02,
            _ => 0x05,
        };
        feature(handle, report_id, buffer)
    }

    /// Queries the pad's Bluetooth address for USB/Bluetooth twin deduplication.
    fn read_mac(handle: HANDLE, kind: DeviceKind, buffer: &mut [u8]) -> Option<[u8; 6]> {
        match kind {
            DeviceKind::DualSense => feature(handle, 0x09, buffer).then(|| mac(buffer)).flatten(),
            DeviceKind::DualShock4 { .. } => {
                if feature(handle, 0x12, buffer)
                    && let Some(addr) = mac(buffer)
                {
                    return Some(addr);
                }
                if feature(handle, 0x81, buffer)
                    && let Some(addr) = mac(buffer)
                {
                    return Some(addr);
                }
                None
            }
        }
    }

    /// Opens the pads not open yet, each with a reader thread.
    fn scan() {
        let paths = hid_paths();
        {
            let pads = lock();
            // A twin whose pad went away is opened again: over USB, say,
            // after the Bluetooth link dropped with the cable still in.
            TWINS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|(path, mac)| {
                    paths.contains(path) && pads.iter().any(|pad| pad.mac == Some(*mac))
                });
        }
        for path in paths {
            // Cheap filter before opening anything: Sony's vendor id is in
            // the path, as `vid_054c` (USB) or `vid&0002054c` (Bluetooth).
            let lower = String::from_utf16_lossy(&path).to_ascii_lowercase();
            if !lower.contains("054c") {
                continue;
            }
            if lock().iter().any(|pad| pad.path == path)
                || TWINS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .iter()
                    .any(|(twin, _)| *twin == path)
            {
                continue;
            }
            let Some((handle, kind, mut reports)) = open(&path) else {
                continue;
            };
            if !kind.enabled() {
                // SAFETY: just opened, nothing else has it.
                unsafe { CloseHandle(handle) };
                continue;
            }
            let bluetooth = lower.contains("{00001124-");
            // A paired pad that is switched off can still be listed over
            // Bluetooth: it does not answer.
            if !full_reports(handle, kind, bluetooth, &mut reports.feature) {
                tracing::debug!(path = %lower, kind = kind.name(), "pad listed but not answering");
                // SAFETY: just opened, nothing else has it.
                unsafe { CloseHandle(handle) };
                continue;
            }
            let mac = read_mac(handle, kind, &mut reports.feature);
            // SAFETY: unnamed auto-reset event with no security attributes.
            let wake_event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
            if wake_event.is_null() {
                // SAFETY: just opened, nothing else has it.
                unsafe { CloseHandle(handle) };
                continue;
            }
            static NEXT_ID: AtomicU64 = AtomicU64::new(0);
            let id = {
                let mut pads = lock();
                let twin = mac.is_some() && pads.iter().any(|pad| pad.mac == mac);
                (!twin).then(|| {
                    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
                    pads.push(Pad {
                        id,
                        kind,
                        path: path.clone(),
                        mac,
                        state: None,
                        last_rumble: (0, 0),
                        pending_rumble: None,
                        wake_event: wake_event as usize,
                    });
                    id
                })
            };
            let Some(id) = id else {
                tracing::info!(
                    path = %lower,
                    bluetooth,
                    kind = kind.name(),
                    "pad already open over the other transport"
                );
                if let Some(mac) = mac {
                    TWINS
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((path, mac));
                }
                // SAFETY: just opened, nothing else has it.
                unsafe {
                    CloseHandle(wake_event);
                    CloseHandle(handle);
                }
                continue;
            };
            tracing::info!(path = %lower, bluetooth, kind = kind.name(), "pad connected");
            let raw = handle as usize;
            let raw_wake = wake_event as usize;
            if let Err(error) = std::thread::Builder::new()
                .name(format!("{} reader", kind.name()))
                .spawn(move || read(raw as HANDLE, raw_wake as HANDLE, id, kind, bluetooth, reports))
            {
                lock().retain(|pad| pad.id != id);
                // SAFETY: removed from `PADS`, and no reader was started.
                unsafe {
                    CloseHandle(wake_event);
                    CloseHandle(handle);
                }
                tracing::warn!(%error, kind = kind.name(), "could not start a pad reader");
            }
        }
    }

    /// Sends a DualShock 4 rumble output report on `handle`.
    fn send_rumble(
        handle: HANDLE,
        write_event: HANDLE,
        bluetooth: bool,
        output_len: usize,
        low: u16,
        high: u16,
    ) {
        if output_len == 0 || write_event.is_null() {
            return;
        }
        if bluetooth {
            let packet = dualshock::rumble_bt(low, high);
            with_output_len(&packet, output_len, |slice| {
                // SAFETY: `handle` is an open HID device and `slice` lives for the call.
                if !unsafe { HidD_SetOutputReport(handle, slice.as_ptr().cast(), slice.len() as u32) }
                {
                    write_overlapped(handle, write_event, slice);
                }
            });
            return;
        }
        let packet = dualshock::rumble_usb(low, high);
        with_output_len(&packet, output_len, |slice| {
            write_overlapped(handle, write_event, slice);
        });
    }

    fn with_output_len(packet: &[u8], output_len: usize, send: impl FnOnce(&[u8])) {
        if output_len > packet.len() {
            let mut buf = vec![0u8; output_len];
            buf[..packet.len()].copy_from_slice(packet);
            send(&buf);
        } else {
            send(packet);
        }
    }

    fn write_overlapped(handle: HANDLE, write_event: HANDLE, data: &[u8]) {
        // SAFETY: plain data; only `hEvent` is populated.
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        overlapped.hEvent = write_event;
        let mut written = 0;
        // SAFETY: `data` and `overlapped` stay alive until `GetOverlappedResultEx`
        // or `CancelIoEx` + `GetOverlappedResult` completes below.
        let ok = unsafe {
            WriteFile(
                handle,
                data.as_ptr(),
                data.len() as u32,
                &mut written,
                &mut overlapped,
            )
        };
        // SAFETY: plain query.
        if ok == 0 && unsafe { GetLastError() } == ERROR_IO_PENDING {
            // SAFETY: `overlapped` belongs to the pending `WriteFile` above.
            let done = unsafe {
                GetOverlappedResultEx(handle, &overlapped, &mut written, WRITE_TIMEOUT_MS, 0)
            };
            // SAFETY: plain query; if timed out, cancel and wait before returning.
            if done == 0 && unsafe { GetLastError() } == WAIT_TIMEOUT {
                // SAFETY: cancels and drains `overlapped` before `data` goes out of scope.
                unsafe {
                    CancelIoEx(handle, &overlapped);
                    GetOverlappedResult(handle, &overlapped, &mut written, 1);
                }
            }
        }
    }

    /// Reads reports until the pad goes away, then forgets it.
    fn read(
        handle: HANDLE,
        wake_event: HANDLE,
        id: u64,
        kind: DeviceKind,
        bluetooth: bool,
        mut reports: Reports,
    ) {
        let set = |state: Option<PadState>| {
            if let Some(pad) = lock().iter_mut().find(|pad| pad.id == id) {
                pad.state = state;
                if state.is_none() {
                    pad.last_rumble = (0, 0);
                }
            }
        };
        // SAFETY: unnamed manual-reset event for overlapped `ReadFile` and `WriteFile`.
        let read_event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        // SAFETY: unnamed manual-reset event for overlapped output writes.
        let write_event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        let mut last_input = Instant::now();
        let why = 'pad: loop {
            if read_event.is_null() {
                break 'pad "no event";
            }
            // SAFETY: plain data; only the event is set.
            let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
            overlapped.hEvent = read_event;
            let mut got = 0;
            // SAFETY: the buffer and `overlapped` outlive the read: every way
            // out below waits for it to end first.
            let started = unsafe {
                ReadFile(
                    handle,
                    reports.input.as_mut_ptr(),
                    reports.input.len() as u32,
                    std::ptr::null_mut(),
                    &mut overlapped,
                )
            };
            // SAFETY: plain query.
            if started == 0 && unsafe { GetLastError() } != ERROR_IO_PENDING {
                break 'pad "read failed";
            }
            let handles = [read_event, wake_event];
            loop {
                let elapsed = last_input.elapsed().as_millis().min(u128::from(QUIET_MS)) as u32;
                let timeout = QUIET_MS.saturating_sub(elapsed);
                // SAFETY: both events are open for the duration of this loop.
                let wait = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout) };
                if wait == WAIT_OBJECT_0 {
                    // SAFETY: `read_event` was signalled for this overlapped read.
                    let done = unsafe { GetOverlappedResult(handle, &overlapped, &mut got, 1) };
                    if done == 0 {
                        break 'pad "read failed";
                    }
                    if got == 0 {
                        break 'pad "read nothing";
                    }
                    last_input = Instant::now();
                    break;
                }
                if wait == WAIT_OBJECT_0 + 1 {
                    let pending = lock()
                        .iter_mut()
                        .find(|pad| pad.id == id)
                        .and_then(|pad| pad.pending_rumble.take());
                    if let Some((low, high)) = pending {
                        send_rumble(handle, write_event, bluetooth, reports.output_len, low, high);
                    }
                    if last_input.elapsed() < Duration::from_millis(u64::from(QUIET_MS)) {
                        continue;
                    }
                } else if wait != WAIT_TIMEOUT {
                    // SAFETY: cancel and wait so `reports.input` is untouched after return.
                    unsafe {
                        CancelIoEx(handle, &overlapped);
                        GetOverlappedResult(handle, &overlapped, &mut got, 1);
                    }
                    break 'pad "wait failed";
                }
                // Silent: whatever was held is not held any more, and the
                // pad may be gone without the read failing.
                set(None);
                last_input = Instant::now();
                if !full_reports(handle, kind, bluetooth, &mut reports.feature) {
                    // SAFETY: cancel the read and wait for it to end, so
                    // nothing writes into the input buffer once we return.
                    unsafe {
                        CancelIoEx(handle, &overlapped);
                        GetOverlappedResult(handle, &overlapped, &mut got, 1);
                    }
                    break 'pad "not answering";
                }
            }
            let packet = &reports.input[..got as usize];
            match kind {
                DeviceKind::DualShock4 { dongle: true }
                    if dualshock::is_dongle_disconnected(packet) =>
                {
                    set(None);
                }
                _ => {
                    if let Some(state) = kind.parse(packet, bluetooth) {
                        set(Some(state));
                    }
                }
            }
        };
        tracing::info!(why, bluetooth, kind = kind.name(), "pad disconnected");
        lock().retain(|pad| pad.id != id);
        // SAFETY: removed from `PADS`, so no other thread can touch `wake_event`;
        // all overlapped I/O on `handle` has completed or been cancelled.
        unsafe {
            if !read_event.is_null() {
                CloseHandle(read_event);
            }
            if !write_event.is_null() {
                CloseHandle(write_event);
            }
            CloseHandle(wake_event);
            CloseHandle(handle);
        }
    }

    /// The pad at `path` opened for reading and writing, `None` when it is
    /// something else or cannot be opened.
    fn open(path: &[u16]) -> Option<(HANDLE, DeviceKind, Reports)> {
        let mut name = path.to_vec();
        name.push(0);
        // SAFETY: a terminated path; no security attributes or template.
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut attributes = HIDD_ATTRIBUTES {
            Size: size_of::<HIDD_ATTRIBUTES>() as u32,
            ..Default::default()
        };
        // SAFETY: an open device and room for its attributes.
        let ok = unsafe { HidD_GetAttributes(handle, &mut attributes) };
        if ok
            && attributes.VendorID == SONY
            && let Some(kind) = DeviceKind::from_product(attributes.ProductID)
            && let Some(reports) = Reports::for_device(handle)
        {
            return Some((handle, kind, reports));
        }
        // SAFETY: just opened.
        unsafe { CloseHandle(handle) };
        None
    }

    /// The device paths of the HID devices present, without terminators.
    fn hid_paths() -> Vec<Vec<u16>> {
        let mut paths = Vec::new();
        // SAFETY: plain queries into buffers we own; the list is destroyed
        // before returning.
        unsafe {
            let mut guid = std::mem::zeroed();
            HidD_GetHidGuid(&mut guid);
            let set = SetupDiGetClassDevsW(
                &guid,
                std::ptr::null(),
                std::ptr::null_mut(),
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            );
            if set == INVALID_HANDLE_VALUE as isize {
                return paths;
            }
            for index in 0.. {
                let mut interface = SP_DEVICE_INTERFACE_DATA {
                    cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                    ..std::mem::zeroed()
                };
                if SetupDiEnumDeviceInterfaces(set, std::ptr::null(), &guid, index, &mut interface)
                    == 0
                {
                    break;
                }
                let mut size = 0;
                SetupDiGetDeviceInterfaceDetailW(
                    set,
                    &interface,
                    std::ptr::null_mut(),
                    0,
                    &mut size,
                    std::ptr::null_mut(),
                );
                if size == 0 {
                    continue;
                }
                // u64s keep the detail's alignment.
                let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
                let detail = buffer
                    .as_mut_ptr()
                    .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
                (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
                if SetupDiGetDeviceInterfaceDetailW(
                    set,
                    &interface,
                    detail,
                    size,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                ) == 0
                {
                    continue;
                }
                let start = std::ptr::addr_of!((*detail).DevicePath).cast::<u16>();
                let room = (size as usize
                    - std::mem::offset_of!(SP_DEVICE_INTERFACE_DETAIL_DATA_W, DevicePath))
                    / 2;
                let wide = std::slice::from_raw_parts(start, room);
                let end = wide.iter().position(|&c| c == 0).unwrap_or(room);
                paths.push(wide[..end].to_vec());
            }
            SetupDiDestroyDeviceInfoList(set);
        }
        paths
    }
}
