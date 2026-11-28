//! PlayStation 4 pads (DualShock 4 v1, v2, and USB Wireless Adaptor) read
//! straight from HID over USB or Bluetooth. Uses the same discovery, hotplug,
//! XInput-first slot policy, and axis scaling as `dualsense`.

use super::PadState;
use super::sony::{Mode, mode_from_env, parse_common};

/// DualShock 4 v1 and v2.
#[cfg(windows)]
pub(super) const PRODUCTS: [u16; 2] = [0x05C4, 0x09CC];

/// Official DualShock 4 USB Wireless Adaptor (`CUH-ZWA1`).
#[cfg(windows)]
pub(super) const DONGLE: u16 = 0x0BA0;

/// Bluetooth HID DATA output transaction header byte included in the DS4
/// Bluetooth CRC-32 calculation.
const BT_OUTPUT_SEED: u8 = 0xA2;

/// `VICTORY_DUALSHOCK`: `0` disables DualShock 4 HID, `1` enables DualShock 4
/// alongside XInput; unset defaults to automatic (XInput first, HID fallback).
#[cfg(any(windows, test))]
pub(super) fn mode() -> Mode {
    static MODE: std::sync::LazyLock<Mode> =
        std::sync::LazyLock::new(|| mode_from_env("VICTORY_DUALSHOCK"));
    *MODE
}

/// The pad in one DualShock 4 input report, `None` for any other report id or
/// truncated buffer. Over Bluetooth, `0x11..=0x19` extended reports sit two
/// bytes further in behind the Bluetooth header, while `0x01` is the short
/// pre-calibration report sharing the USB byte layout.
pub(super) fn parse(report: &[u8], bluetooth: bool) -> Option<PadState> {
    let (sticks, buttons, triggers) = match (*report.first()?, bluetooth) {
        (0x01, false) => (1, 5, 8),
        (0x01, true) => (1, 5, 8),
        (0x11..=0x19, true) => (3, 7, 10),
        _ => return None,
    };
    parse_common(report, sticks, triggers, buttons)
}

/// `0x0BA0` keeps its USB HID interface present even when no controller is
/// linked; bit 2 of status byte 1 (offset 31) is set while disconnected.
#[cfg(any(windows, test))]
pub(super) fn is_dongle_disconnected(report: &[u8]) -> bool {
    report.first() == Some(&0x01) && report.len() >= 32 && (report[31] & 0x04) != 0
}

/// Formats a DualShock 4 USB rumble output report (`0x05`, 32 bytes).
#[cfg(any(windows, test))]
pub(super) fn rumble_usb(low: u16, high: u16) -> [u8; 32] {
    let mut report = [0u8; 32];
    report[0] = 0x05;
    // Bit 0 enables motor update without altering the lightbar.
    report[1] = 0x01;
    report[4] = (high >> 8) as u8;
    report[5] = (low >> 8) as u8;
    report
}

/// Computes the IEEE 802.3 CRC-32 over `[0xA2]` followed by `payload`, as
/// required at the end of DualShock 4 Bluetooth output reports.
#[cfg(any(windows, test))]
pub(super) fn bt_crc32(payload: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in std::iter::once(&BT_OUTPUT_SEED).chain(payload) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// Formats a DualShock 4 Bluetooth rumble output report (`0x11`, 78 bytes)
/// with HID + CRC flags and trailing little-endian BT CRC-32.
#[cfg(any(windows, test))]
pub(super) fn rumble_bt(low: u16, high: u16) -> [u8; 78] {
    let mut report = [0u8; 78];
    report[0] = 0x11;
    // 0x80 enables HID payload, 0x40 enables trailing CRC-32 check.
    report[1] = 0xC0;
    // Bit 0 enables motor update without altering the lightbar.
    report[3] = 0x01;
    report[6] = (high >> 8) as u8;
    report[7] = (low >> 8) as u8;
    let crc = bt_crc32(&report[..74]);
    report[74..78].copy_from_slice(&crc.to_le_bytes());
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::gameinput::{
        A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PADS, RIGHT, RIGHT_SHOULDER,
        RIGHT_STICK, UP, VIEW, X, Y,
    };
    use crate::modules::gameinput::sony::{DeviceKind, mac, slots_for};

    #[test]
    fn usb_report_parses_buttons_hat_sticks_and_triggers() {
        let mut report = [0u8; 64];
        report[0] = 0x01;
        report[1..5].copy_from_slice(&[0, 255, 128, 0]); // left: left/down, right: center/up
        report[5] = 0x10 | 0x20 | 0x40 | 0x80 | 3; // square+cross+circle+triangle, d-pad SE
        report[6] = 0x01 | 0x02 | 0x10 | 0x20 | 0x40 | 0x80; // L1+R1+Share+Options+L3+R3
        report[7] = 0x02 | (0x0F << 2); // touchpad click + counter bits
        report[8] = 255; // L2
        report[9] = 128; // R2

        let pad = parse(&report, false).unwrap();
        assert_eq!(
            pad.buttons,
            X | A
                | B
                | Y
                | RIGHT
                | DOWN
                | LEFT_SHOULDER
                | RIGHT_SHOULDER
                | VIEW
                | MENU
                | LEFT_STICK
                | RIGHT_STICK
        );
        assert_eq!((pad.left_x, pad.left_y), (-1.0, -1.0));
        assert!(pad.right_x.abs() < 0.01);
        assert_eq!(pad.right_y, 1.0);
        assert_eq!(pad.left_trigger, 1.0);
        assert!((pad.right_trigger - (128.0 / 255.0)).abs() < 1e-6);
    }

    #[test]
    fn all_eight_dpad_hat_directions_and_neutral_map_accurately() {
        let expected = [
            (0, UP),
            (1, UP | RIGHT),
            (2, RIGHT),
            (3, RIGHT | DOWN),
            (4, DOWN),
            (5, DOWN | LEFT),
            (6, LEFT),
            (7, LEFT | UP),
            (8, 0),
            (9, 0),
            (15, 0),
        ];
        for (hat_val, bits) in expected {
            let mut report = [0u8; 64];
            report[0] = 0x01;
            report[1..5].copy_from_slice(&[128; 4]);
            report[5] = hat_val;
            let pad = parse(&report, false).unwrap();
            assert_eq!(pad.buttons, bits, "hat={hat_val}");
        }
    }

    #[test]
    fn bluetooth_extended_reports_use_plus_two_offset() {
        for report_id in 0x11..=0x19 {
            let mut report = [0u8; 78];
            report[0] = report_id;
            report[1] = 0xC0;
            report[3..7].copy_from_slice(&[128, 0, 255, 255]); // L up, R right/down
            report[7] = 0x80 | 6; // triangle, d-pad left
            report[8] = 0x02 | 0x20; // R1, Options
            report[9] = 0x02; // touchpad click -> VIEW
            report[10] = 64; // L2
            report[11] = 255; // R2

            let pad = parse(&report, true).unwrap();
            assert_eq!(pad.buttons, Y | LEFT | RIGHT_SHOULDER | MENU | VIEW);
            assert!(pad.left_x.abs() < 0.01);
            assert_eq!((pad.left_y, pad.right_x, pad.right_y), (1.0, 1.0, -1.0));
            assert!((pad.left_trigger - (64.0 / 255.0)).abs() < 1e-6);
            assert_eq!(pad.right_trigger, 1.0);
            // Extended BT report ids are rejected when transport is USB.
            assert_eq!(parse(&report, false), None);
        }
    }

    #[test]
    fn bluetooth_short_report_and_truncated_or_unknown_reports() {
        let mut short = [0u8; 10];
        short[0] = 0x01;
        short[1..5].copy_from_slice(&[255, 0, 0, 255]);
        short[5] = 0x40; // circle, d-pad up (0)
        short[6] = 0x10; // share -> VIEW
        short[8] = 255;
        let pad = parse(&short, true).unwrap();
        assert_eq!(pad.buttons, B | UP | VIEW);
        assert_eq!(
            (pad.left_x, pad.left_y, pad.right_x, pad.right_y, pad.left_trigger, pad.right_trigger),
            (1.0, 1.0, -1.0, -1.0, 1.0, 0.0)
        );

        // Truncated reports and unsupported report ids return None.
        assert_eq!(parse(&short[..9], false), None);
        assert_eq!(parse(&[0x11; 11], true), None);
        assert_eq!(parse(&[0x31; 78], true), None);
        assert_eq!(parse(&[], false), None);
    }

    #[test]
    fn neutral_state_and_extreme_stick_values() {
        let mut neutral = [0u8; 64];
        neutral[0] = 0x01;
        neutral[1..5].copy_from_slice(&[128, 128, 128, 128]);
        neutral[5] = 0x08; // neutral hat, no buttons
        let pad = parse(&neutral, false).unwrap();
        assert_eq!(pad.buttons, 0);
        assert_eq!((pad.left_trigger, pad.right_trigger), (0.0, 0.0));
        assert!(pad.left_x.abs() < 0.01 && pad.left_y.abs() < 0.01);
        assert!(pad.right_x.abs() < 0.01 && pad.right_y.abs() < 0.01);

        // Extreme values: 0 -> -1.0/+1.0, 255 -> +1.0/-1.0 (with Y inverted).
        let mut extremes = [0u8; 64];
        extremes[0] = 0x01;
        extremes[1..5].copy_from_slice(&[0, 0, 255, 255]);
        extremes[5] = 0x08;
        let pad = parse(&extremes, false).unwrap();
        assert_eq!((pad.left_x, pad.left_y), (-1.0, 1.0));
        assert_eq!((pad.right_x, pad.right_y), (1.0, -1.0));
    }

    #[test]
    fn dongle_disconnect_flag_and_pairing_mac() {
        let mut report = [0u8; 64];
        report[0] = 0x01;
        assert!(!is_dongle_disconnected(&report));
        report[31] = 0x04;
        assert!(is_dongle_disconnected(&report));
        assert!(!is_dongle_disconnected(&report[..31]));

        let mut pairing = [0u8; 16];
        pairing[0] = 0x12;
        pairing[1..7].copy_from_slice(&[0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
        assert_eq!(mac(&pairing), Some([0x11, 0x22, 0x33, 0x44, 0x55, 0x66]));
    }

    #[test]
    fn usb_and_bluetooth_rumble_packets_and_bt_crc32() {
        let usb = rumble_usb(0xABCD, 0x1234);
        assert_eq!(usb[0], 0x05);
        assert_eq!(usb[1], 0x01);
        assert_eq!(usb[4], 0x12); // high-frequency right/small motor
        assert_eq!(usb[5], 0xAB); // low-frequency left/large motor
        assert!(usb[6..].iter().all(|&b| b == 0));

        let bt = rumble_bt(0xFFFF, 0x8000);
        assert_eq!(bt[0], 0x11);
        assert_eq!(bt[1], 0xC0);
        assert_eq!(bt[3], 0x01);
        assert_eq!(bt[6], 0x80);
        assert_eq!(bt[7], 0xFF);
        assert!(bt[8..74].iter().all(|&b| b == 0));

        // Verify trailing CRC-32 matches standard IEEE 802.3 CRC-32 over [0xA2] + bt[..74].
        let mut expected_crc = !0u32;
        for &b in [0xA2u8].iter().chain(&bt[..74]) {
            expected_crc ^= u32::from(b);
            for _ in 0..8 {
                expected_crc = (expected_crc >> 1) ^ (0xedb8_8320 & (expected_crc & 1).wrapping_neg());
            }
        }
        expected_crc = !expected_crc;
        assert_eq!(bt[74..78], expected_crc.to_le_bytes());
        assert_eq!(bt_crc32(&bt[..74]), expected_crc);
    }

    #[test]
    fn dualshock_deduplicates_with_xinput_like_dualsense() {
        let ds4 = PadState { buttons: A, ..PadState::default() };
        let xinput_pad = PadState { buttons: Y, ..PadState::default() };
        let mut assigned = [None; PADS];

        // Auto mode uses DS4 when XInput is empty.
        assert_eq!(
            slots_for(Mode::Auto, Mode::Auto, [None; PADS], &mut assigned, || vec![(
                10,
                DeviceKind::DualShock4 { dongle: false },
                ds4
            )]),
            [Some(ds4), None, None, None]
        );
        // Auto mode defers to XInput when a remapper/XInput pad is present.
        assert_eq!(
            slots_for(
                Mode::Auto,
                Mode::Auto,
                [Some(xinput_pad), None, None, None],
                &mut assigned,
                || panic!("HID should not be polled when XInput owns auto mode")
            ),
            [Some(xinput_pad), None, None, None]
        );
        // Both mode keeps DS4 in the next free slot.
        assert_eq!(
            slots_for(
                Mode::Auto,
                Mode::Both,
                [Some(xinput_pad), None, None, None],
                &mut assigned,
                || vec![(10, DeviceKind::DualShock4 { dongle: false }, ds4)]
            ),
            [Some(xinput_pad), Some(ds4), None, None]
        );
    }
}
