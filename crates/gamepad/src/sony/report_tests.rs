use std::f32::consts::FRAC_PI_2;

use crate::GamepadAxis;
use crate::GamepadButton;
use crate::GamepadButton::*;
use crate::GamepadInputStorage;
use crate::GamepadMotion;
use crate::sony::output::crc32;
use crate::sony::report::*;
use crate::sony::write_input;

fn mask(buttons: &[GamepadButton]) -> u32 {
    buttons.iter().fold(0, |mask, button| mask | bit(*button))
}

fn put16(data: &mut [u8], at: usize, value: i16) {
    data[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_touch(data: &mut [u8], at: usize, down: bool, id: u8, x: u16, y: u16) {
    data[at] = if down { id & 0x7f } else { 0x80 | id };
    data[at + 1] = (x & 0xff) as u8;
    data[at + 2] = ((x >> 8) as u8 & 0x0f) | (((y & 0x0f) as u8) << 4);
    data[at + 3] = (y >> 4) as u8;
}

fn seal_bt_input(data: &mut [u8; 78]) {
    let crc = crc32(0xa1, &data[..74]);
    data[74..].copy_from_slice(&crc.to_le_bytes());
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

fn ds5_state(data: &mut [u8], o: usize) {
    data[o..o + 4].copy_from_slice(&[0x00, 0x00, 0xff, 0x80]);
    data[o + 4] = 0xff;
    data[o + 5] = 0x40;
    data[o + 7] = 0x22;
    data[o + 8] = 0x31;
    data[o + 9] = 0xf7;
    for (i, v) in [100i16, -200, 300, 8192, -16, 4].into_iter().enumerate() {
        put16(data, o + 15 + 2 * i, v);
    }
    data[o + 27..o + 31].copy_from_slice(&10_200_000u32.to_le_bytes());
    put_touch(data, o + 32, true, 5, 1919, 1079);
    put_touch(data, o + 36, false, 6, 0, 0);
    data[o + 52] = 0x15;
}

#[test]
fn dualsense_usb_report_parses_every_field() {
    let mut data = [0u8; 64];
    data[0] = 0x01;
    ds5_state(&mut data, 1);
    let raw = parse_input(Model::DualSense, Link::Usb, &data).unwrap();
    assert_eq!(raw.sticks, [0x00, 0x00, 0xff, 0x80]);
    assert_eq!(raw.triggers, [0xff, 0x40]);
    assert_eq!(
        raw.buttons,
        mask(&[DPadRight, South, LeftTrigger, Select, Start, Mode, Touchpad, Mute]),
        "paddle bits are ignored on a plain DualSense"
    );
    assert_eq!(raw.imu, Some([100, -200, 300, 8192, -16, 4]));
    assert_eq!(raw.sensor_time, Some(10_200_000));
    let touches = raw.touches.unwrap();
    assert_eq!(
        touches[0],
        RawTouch {
            down: true,
            x: 1919,
            y: 1079
        }
    );
    assert!(!touches[1].down);
    assert_eq!(raw.battery, Some(55), "charging, level 5");
}

#[test]
fn dualsense_edge_reads_paddles_and_function_buttons() {
    let mut data = [0u8; 64];
    data[0] = 0x01;
    ds5_state(&mut data, 1);
    let raw = parse_input(Model::DualSenseEdge, Link::Usb, &data).unwrap();
    let extra = mask(&[LeftFunction, RightFunction, LeftPaddle, RightPaddle]);
    assert_eq!(raw.buttons & extra, extra);
}

#[test]
fn dualsense_bluetooth_report_is_offset_by_two_and_checked_by_crc() {
    let mut data = [0u8; 78];
    data[0] = 0x31;
    ds5_state(&mut data, 2);
    seal_bt_input(&mut data);
    let raw = parse_input(Model::DualSense, Link::Bluetooth, &data).unwrap();
    assert_eq!(raw.triggers, [0xff, 0x40]);
    assert_eq!(raw.imu, Some([100, -200, 300, 8192, -16, 4]));
    assert_eq!(raw.battery, Some(55));
    data[10] ^= 0x01;
    assert_eq!(parse_input(Model::DualSense, Link::Bluetooth, &data), None, "bad CRC");
}

#[test]
fn simple_bluetooth_report_has_sticks_buttons_and_triggers_only() {
    let data = [0x01, 10, 20, 30, 40, 0x84, 0x02, 0xfd, 128, 255];
    for model in [Model::DualSense, Model::DualShock4] {
        let raw = parse_input(model, Link::Bluetooth, &data).unwrap();
        assert_eq!(raw.sticks, [10, 20, 30, 40]);
        assert_eq!(raw.triggers, [128, 255]);
        assert_eq!(
            raw.buttons,
            mask(&[DPadDown, North, RightTrigger, Mode]),
            "counter bits ignored"
        );
        assert_eq!((raw.imu, raw.touches, raw.battery), (None, None, None));
    }
    let mut padded = [0u8; 78];
    padded[..10].copy_from_slice(&data);
    assert_eq!(
        parse_input(Model::DualSense, Link::Bluetooth, &padded).unwrap().sticks,
        [10, 20, 30, 40],
        "a padded simple report"
    );
}

fn ds4_state(data: &mut [u8], o: usize) {
    data[o..o + 4].copy_from_slice(&[0x80, 0xff, 0x00, 0x7f]);
    data[o + 4] = 0x17;
    data[o + 5] = 0xc2;
    data[o + 6] = 0xfe;
    data[o + 7] = 0x00;
    data[o + 8] = 0xc0;
    data[o + 9..o + 11].copy_from_slice(&0x1234u16.to_le_bytes());
    for (i, v) in [1i16, 2, 3, -4, -5, -6].into_iter().enumerate() {
        put16(data, o + 12 + 2 * i, v);
    }
    data[o + 29] = 0x07;
    put_touch(data, o + 34, false, 1, 10, 10);
    put_touch(data, o + 38, true, 2, 960, 471);
}

#[test]
fn dualshock4_usb_report_parses_every_field() {
    let mut data = [0u8; 64];
    data[0] = 0x01;
    ds4_state(&mut data, 1);
    let raw = parse_input(Model::DualShock4, Link::Usb, &data).unwrap();
    assert_eq!(raw.sticks, [0x80, 0xff, 0x00, 0x7f]);
    assert_eq!(raw.triggers, [0x00, 0xc0]);
    assert_eq!(
        raw.buttons,
        mask(&[DPadUp, DPadLeft, West, RightTrigger, LeftThumb, RightThumb, Touchpad]),
        "hat 7 is up-left; the counter bits and mute are not buttons on a DualShock 4"
    );
    assert_eq!(raw.imu, Some([1, 2, 3, -4, -5, -6]));
    assert_eq!(raw.sensor_time, Some(0x1234));
    assert_eq!(raw.battery, Some(75), "on battery, level 7");
    let touches = raw.touches.unwrap();
    assert!(!touches[0].down);
    assert_eq!(
        touches[1],
        RawTouch {
            down: true,
            x: 960,
            y: 471
        }
    );
}

#[test]
fn dualshock4_bluetooth_report_is_offset_by_three_and_checked_by_crc() {
    let mut data = [0u8; 78];
    data[0] = 0x11;
    data[1] = 0xc0;
    ds4_state(&mut data, 3);
    seal_bt_input(&mut data);
    let raw = parse_input(Model::DualShock4, Link::Bluetooth, &data).unwrap();
    assert_eq!(raw.triggers, [0x00, 0xc0]);
    assert_eq!(raw.imu, Some([1, 2, 3, -4, -5, -6]));
    data[20] ^= 0x80;
    assert_eq!(parse_input(Model::DualShock4, Link::Bluetooth, &data), None);
    assert_eq!(
        parse_input(Model::DualSense, Link::Bluetooth, &data),
        None,
        "0x11 is not a DualSense report"
    );
}

#[test]
fn unknown_and_short_reports_are_ignored() {
    assert_eq!(parse_input(Model::DualSense, Link::Usb, &[]), None);
    assert_eq!(parse_input(Model::DualSense, Link::Usb, &[0x01, 1, 2]), None);
    assert_eq!(parse_input(Model::DualShock4, Link::Usb, &[0x05; 64]), None);
    assert_eq!(parse_input(Model::DualShock4, Link::Bluetooth, &[0x31; 78]), None);
}

#[test]
fn hat_values_map_to_dpad_buttons() {
    let expected: [&[GamepadButton]; 9] = [
        &[DPadUp],
        &[DPadUp, DPadRight],
        &[DPadRight],
        &[DPadRight, DPadDown],
        &[DPadDown],
        &[DPadDown, DPadLeft],
        &[DPadLeft],
        &[DPadLeft, DPadUp],
        &[],
    ];
    for (hat, buttons) in expected.iter().enumerate() {
        let data = [0x01, 0, 0, 0, 0, hat as u8, 0, 0, 0, 0];
        let raw = parse_input(Model::DualSense, Link::Bluetooth, &data).unwrap();
        assert_eq!(raw.buttons, mask(buttons), "hat {hat}");
    }
}

#[test]
fn battery_status_decodes_like_the_kernel_driver() {
    let ds5 = |status: u8| {
        let mut data = [0u8; 64];
        data[0] = 0x01;
        data[53] = status;
        parse_input(Model::DualSense, Link::Usb, &data).unwrap().battery
    };
    assert_eq!(ds5(0x00), Some(5));
    assert_eq!(ds5(0x0a), Some(100));
    assert_eq!(ds5(0x23), Some(100), "full");
    assert_eq!(ds5(0xf3), None, "charging error");
    let ds4 = |status: u8| {
        let mut data = [0u8; 64];
        data[0] = 0x01;
        data[30] = status;
        parse_input(Model::DualShock4, Link::Usb, &data).unwrap().battery
    };
    assert_eq!(ds4(0x09), Some(95));
    assert_eq!(ds4(0x13), Some(35), "charging");
    assert_eq!(ds4(0x1b), Some(100), "charged");
    assert_eq!(ds4(0x1e), None);
}

#[test]
fn sticks_map_to_minus_one_one_with_y_up_positive() {
    assert_eq!(stick(0), -1.0);
    assert_eq!(stick(128), 0.0);
    assert_eq!(stick(255), 1.0);
    let raw = RawState {
        sticks: [0, 0, 255, 255],
        ..Default::default()
    };
    let input = convert(Model::DualSense, &raw, &Calibration::default(), 0);
    assert_eq!(
        input.sticks,
        [-1.0, 1.0, 1.0, -1.0],
        "left pushed up-left, right pushed down-right"
    );
}

#[test]
fn analog_triggers_press_with_hysteresis() {
    assert_eq!(trigger(0), 0.0);
    assert_eq!(trigger(255), 1.0);
    let mut buttons = 0;
    let mut pressed = vec![];
    for value in [0u8, 180, 192, 200, 170, 166, 165, 190, 192] {
        let raw = RawState {
            triggers: [value, 0],
            ..Default::default()
        };
        buttons = convert(Model::DualSense, &raw, &Calibration::default(), buttons).buttons;
        pressed.push(buttons & bit(LeftTrigger2) != 0);
    }
    assert_eq!(pressed, [false, false, true, true, true, true, false, false, true]);
    assert!(trigger_pressed(false, TRIGGER_PRESS));
    assert!(!trigger_pressed(true, TRIGGER_RELEASE));
}

fn calibration_report(interleaved: bool) -> [u8; 41] {
    let mut data = [0u8; 41];
    data[0] = 0x05;
    for (i, bias) in [2i16, -3, 1].into_iter().enumerate() {
        put16(&mut data, 1 + 2 * i, bias);
    }
    let gyro = [(8640i16, -8640i16), (8000, -9280), (8640, -8640)];
    for (axis, (plus, minus)) in gyro.into_iter().enumerate() {
        let (p, m) = if interleaved {
            (7 + 2 * axis, 13 + 2 * axis)
        } else {
            (7 + 4 * axis, 9 + 4 * axis)
        };
        put16(&mut data, p, plus);
        put16(&mut data, m, minus);
    }
    put16(&mut data, 19, 540);
    put16(&mut data, 21, 540);
    for (axis, (plus, minus)) in [(8192i16, -8192i16), (8292, -8092), (8192, -8192)].into_iter().enumerate() {
        put16(&mut data, 23 + 4 * axis, plus);
        put16(&mut data, 25 + 4 * axis, minus);
    }
    data
}

#[test]
fn calibration_converts_to_radians_and_metres_per_second_squared() {
    let calibration = Calibration::parse(&calibration_report(false), false).unwrap();
    assert_eq!(calibration.bias, [2, -3, 1, 0, 100, 0]);
    let motion = calibration.apply([1440 + 2, -3, 1, 0, 8192 + 100, -8192]);
    assert!(close(motion.gyro[0], FRAC_PI_2), "90 deg/s: {:?}", motion.gyro);
    assert!(close(motion.gyro[1], 0.0) && close(motion.gyro[2], 0.0));
    assert!(close(motion.accel[0], 0.0));
    assert!(close(motion.accel[1], 9.80665), "1 g up: {:?}", motion.accel);
    assert!(close(motion.accel[2], -9.80665));
}

#[test]
fn dualshock4_bluetooth_calibration_interleaves_the_gyro_ranges() {
    let sequential = Calibration::parse(&calibration_report(false), false).unwrap();
    let interleaved = Calibration::parse(&calibration_report(true), true).unwrap();
    assert_eq!(sequential, interleaved);
    assert!(interleaved_gyro(Model::DualShock4, Link::Bluetooth, 0x09cc));
    assert!(interleaved_gyro(Model::DualShock4, Link::Usb, DS4_DONGLE));
    assert!(!interleaved_gyro(Model::DualShock4, Link::Usb, 0x09cc));
    assert!(!interleaved_gyro(Model::DualSense, Link::Bluetooth, 0x0ce6));
}

#[test]
fn bad_or_short_calibration_falls_back() {
    assert_eq!(Calibration::parse(&[0x05; 20], false), None);
    assert_eq!(Calibration::parse(&[0u8; 41], false), None, "zero ranges");
    let mut far = calibration_report(false);
    put16(&mut far, 1, 3000);
    assert_eq!(Calibration::parse(&far, false), None, "bias too large");
    let motion = Calibration::default().apply([16, 0, 0, 8192, 0, 0]);
    assert!(
        close(motion.gyro[0], 1.0f32.to_radians()),
        "uncalibrated gyro is 1/16 deg/s per unit"
    );
    assert!(close(motion.accel[0], 9.80665));
}

#[test]
fn touches_are_normalised_per_model() {
    let raw = RawState {
        touches: Some([
            RawTouch {
                down: true,
                x: 1919,
                y: 1079,
            },
            RawTouch { down: false, x: 0, y: 0 },
        ]),
        ..Default::default()
    };
    let ds5 = convert(Model::DualSense, &raw, &Calibration::default(), 0).touches.unwrap();
    assert_eq!((ds5[0].finger, ds5[0].down, ds5[0].position), (0, true, [1.0, 1.0]));
    assert_eq!((ds5[1].finger, ds5[1].down), (1, false));
    let ds4 = convert(Model::DualShock4, &raw, &Calibration::default(), 0).touches.unwrap();
    assert_eq!(ds4[0].position, [1.0, 1.0], "clamped to the smaller DualShock 4 pad");
}

#[test]
fn storage_gets_buttons_taps_values_axes_and_motion_only_when_enabled() {
    let mut pad = GamepadInputStorage::new();
    let input = Input {
        buttons: mask(&[South, RightTrigger2]),
        sticks: [0.5, 1.0, -1.0, 0.0],
        triggers: [0.1, 0.9],
        motion: Some(GamepadMotion {
            gyro: [1.0, 2.0, 3.0],
            accel: [0.0, 9.8, 0.0],
        }),
        touches: None,
        battery: Some(55),
    };
    write_input(&mut pad, &input, mask(&[South, East, RightTrigger2]), false);
    assert!(pad.is_pressed(South) && pad.is_just_pressed(South));
    assert!(pad.is_pressed(RightTrigger2));
    assert!(!pad.is_pressed(East), "a tap between frames");
    assert!(pad.is_just_pressed(East) && pad.is_just_released(East));
    assert_eq!(pad.read_button_value(RightTrigger2), 0.9);
    assert_eq!(pad.read_button_value(LeftTrigger2), 0.1);
    assert_eq!(pad.read_axis(GamepadAxis::LeftStickY), 1.0);
    assert_eq!(pad.read_axis(GamepadAxis::RightStickX), -1.0);
    assert_eq!(pad.motion(), None, "motion is off by default");
    assert_eq!(pad.info().battery_percent, aphyn_ffi::FfiOption::Some(55));
    pad.clear_frame();
    write_input(&mut pad, &Input::default(), 0, true);
    assert!(pad.is_just_released(South));
    assert_eq!(pad.motion(), None, "no motion in a simple report");
    write_input(&mut pad, &input, 0, true);
    assert_eq!(pad.motion(), input.motion.as_ref());
}
