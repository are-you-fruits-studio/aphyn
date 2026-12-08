use std::f32::consts::PI;

use crate::GamepadButton;
use crate::GamepadMotion;
use crate::GamepadTouch;

pub(crate) const SONY: u16 = 0x054c;
pub(crate) const PRODUCTS: [u16; 5] = [0x05c4, 0x09cc, 0x0ba0, 0x0ce6, 0x0df2];
pub(crate) const DS4_DONGLE: u16 = 0x0ba0;

pub(crate) const TRIGGER_PRESS: f32 = 0.75;
pub(crate) const TRIGGER_RELEASE: f32 = 0.65;

const GYRO_RES_PER_DEG: f32 = 1024.0;
const ACCEL_RES_PER_G: f32 = 8192.0;
const STANDARD_GRAVITY: f32 = 9.80665;
const BT_INPUT_LEN: usize = 78;
const BT_INPUT_CRC_SEED: u8 = 0xa1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Model {
    DualShock4,
    DualSense,
    DualSenseEdge,
}

impl Model {
    pub fn from_ids(vendor_id: u16, product_id: u16) -> Option<Self> {
        match (vendor_id, product_id) {
            (SONY, 0x05c4 | 0x09cc | DS4_DONGLE) => Some(Self::DualShock4),
            (SONY, 0x0ce6) => Some(Self::DualSense),
            (SONY, 0x0df2) => Some(Self::DualSenseEdge),
            _ => None,
        }
    }

    pub fn is_dualsense(self) -> bool {
        matches!(self, Self::DualSense | Self::DualSenseEdge)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::DualShock4 => "DualShock 4 Wireless Controller",
            Self::DualSense => "DualSense Wireless Controller",
            Self::DualSenseEdge => "DualSense Edge Wireless Controller",
        }
    }

    fn touchpad_max(self) -> [f32; 2] {
        match self {
            Self::DualShock4 => [1919.0, 941.0],
            _ => [1919.0, 1079.0],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    Usb,
    Bluetooth,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RawTouch {
    pub is_down: bool,
    pub x: u16,
    pub y: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RawState {
    pub sticks: [u8; 4],
    pub triggers: [u8; 2],
    pub buttons: u32,
    pub imu: Option<[i16; 6]>,
    pub touches: Option<[RawTouch; 2]>,
    pub battery: Option<u8>,
    pub sensor_time: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Input {
    pub buttons: u32,
    pub sticks: [f32; 4],
    pub triggers: [f32; 2],
    pub motion: Option<GamepadMotion>,
    pub touches: Option<[GamepadTouch; 2]>,
    pub battery: Option<u8>,
}

pub(crate) const MAPPED_BUTTONS: [GamepadButton; 23] = [
    GamepadButton::South,
    GamepadButton::East,
    GamepadButton::North,
    GamepadButton::West,
    GamepadButton::LeftTrigger,
    GamepadButton::LeftTrigger2,
    GamepadButton::RightTrigger,
    GamepadButton::RightTrigger2,
    GamepadButton::Select,
    GamepadButton::Start,
    GamepadButton::Mode,
    GamepadButton::LeftThumb,
    GamepadButton::RightThumb,
    GamepadButton::DPadUp,
    GamepadButton::DPadDown,
    GamepadButton::DPadLeft,
    GamepadButton::DPadRight,
    GamepadButton::Touchpad,
    GamepadButton::Mute,
    GamepadButton::LeftPaddle,
    GamepadButton::RightPaddle,
    GamepadButton::LeftFunction,
    GamepadButton::RightFunction,
];

pub(crate) fn bit(button: GamepadButton) -> u32 {
    1 << button as u16
}

fn flag(byte: u8, mask: u8, button: GamepadButton) -> u32 {
    if byte & mask != 0 { bit(button) } else { 0 }
}

fn hat(value: u8) -> u32 {
    let (up, right, down, left) = match value & 0x0f {
        0 => (true, false, false, false),
        1 => (true, true, false, false),
        2 => (false, true, false, false),
        3 => (false, true, true, false),
        4 => (false, false, true, false),
        5 => (false, false, true, true),
        6 => (false, false, false, true),
        7 => (true, false, false, true),
        _ => (false, false, false, false),
    };
    [
        (up, GamepadButton::DPadUp),
        (right, GamepadButton::DPadRight),
        (down, GamepadButton::DPadDown),
        (left, GamepadButton::DPadLeft),
    ]
    .iter()
    .filter(|(on, _)| *on)
    .fold(0, |mask, (_, button)| mask | bit(*button))
}

fn buttons(model: Model, b: [u8; 3], extended: bool) -> u32 {
    use GamepadButton::*;
    let mut mask = hat(b[0])
        | flag(b[0], 0x10, West)
        | flag(b[0], 0x20, South)
        | flag(b[0], 0x40, East)
        | flag(b[0], 0x80, North)
        | flag(b[1], 0x01, LeftTrigger)
        | flag(b[1], 0x02, RightTrigger)
        | flag(b[1], 0x10, Select)
        | flag(b[1], 0x20, Start)
        | flag(b[1], 0x40, LeftThumb)
        | flag(b[1], 0x80, RightThumb)
        | flag(b[2], 0x01, Mode)
        | flag(b[2], 0x02, Touchpad);
    // the upper bits of the third byte are a frame counter on the DualShock 4 and in simple reports
    if extended && model.is_dualsense() {
        mask |= flag(b[2], 0x04, Mute);
    }
    if extended && model == Model::DualSenseEdge {
        mask |= flag(b[2], 0x10, LeftFunction)
            | flag(b[2], 0x20, RightFunction)
            | flag(b[2], 0x40, LeftPaddle)
            | flag(b[2], 0x80, RightPaddle);
    }
    mask
}

fn le16(data: &[u8], at: usize) -> i16 {
    i16::from_le_bytes([data[at], data[at + 1]])
}

fn le32(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

fn imu(data: &[u8], at: usize) -> [i16; 6] {
    std::array::from_fn(|i| le16(data, at + 2 * i))
}

fn touch(data: &[u8], at: usize) -> RawTouch {
    RawTouch {
        is_down: data[at] & 0x80 == 0,
        x: u16::from(data[at + 1]) | (u16::from(data[at + 2] & 0x0f) << 8),
        y: u16::from(data[at + 2] >> 4) | (u16::from(data[at + 3]) << 4),
    }
}

fn ds4_battery(status: u8) -> Option<u8> {
    let level = status & 0x0f;
    let cable = status & 0x10 != 0;
    match (cable, level) {
        (false, _) => Some((level * 10 + 5).min(100)),
        (true, 0..=9) => Some(level * 10 + 5),
        (true, 10 | 11) => Some(100),
        _ => None,
    }
}

fn ds5_battery(status: u8) -> Option<u8> {
    let level = status & 0x0f;
    match status >> 4 {
        0 | 1 => Some((level * 10 + 5).min(100)),
        2 => Some(100),
        _ => None,
    }
}

fn simple(model: Model, data: &[u8]) -> RawState {
    RawState {
        sticks: [data[1], data[2], data[3], data[4]],
        buttons: buttons(model, [data[5], data[6], data[7]], false),
        triggers: [data[8], data[9]],
        ..Default::default()
    }
}

fn ds4_full(data: &[u8], o: usize) -> RawState {
    RawState {
        sticks: [data[o], data[o + 1], data[o + 2], data[o + 3]],
        buttons: buttons(Model::DualShock4, [data[o + 4], data[o + 5], data[o + 6]], true),
        triggers: [data[o + 7], data[o + 8]],
        imu: Some(imu(data, o + 12)),
        touches: Some([touch(data, o + 34), touch(data, o + 38)]),
        battery: ds4_battery(data[o + 29]),
        sensor_time: Some(u32::from(u16::from_le_bytes([data[o + 9], data[o + 10]]))),
    }
}

fn ds5_full(model: Model, data: &[u8], o: usize) -> RawState {
    RawState {
        sticks: [data[o], data[o + 1], data[o + 2], data[o + 3]],
        triggers: [data[o + 4], data[o + 5]],
        buttons: buttons(model, [data[o + 7], data[o + 8], data[o + 9]], true),
        imu: Some(imu(data, o + 15)),
        touches: Some([touch(data, o + 32), touch(data, o + 36)]),
        battery: ds5_battery(data[o + 52]),
        sensor_time: Some(le32(data, o + 27)),
    }
}

pub(crate) fn bt_crc_ok(data: &[u8]) -> bool {
    if data.len() != BT_INPUT_LEN {
        return true;
    }
    let crc = crate::sony::output::crc32(BT_INPUT_CRC_SEED, &data[..BT_INPUT_LEN - 4]);
    crc == le32(data, BT_INPUT_LEN - 4)
}

pub(crate) fn dongle_status(data: &[u8]) -> Option<bool> {
    (data.first() == Some(&0x01) && data.len() >= 64).then(|| data[31] & 0x04 == 0)
}

pub(crate) fn parse_input(model: Model, link: Link, data: &[u8]) -> Option<RawState> {
    match (data.first()?, model) {
        (0x01, _) if link == Link::Usb && data.len() >= 64 => Some(match model {
            Model::DualShock4 => ds4_full(data, 1),
            _ => ds5_full(model, data, 1),
        }),
        (0x01, _) if data.len() >= 10 => Some(simple(model, data)),
        (0x11, Model::DualShock4) if data.len() >= BT_INPUT_LEN - 4 && bt_crc_ok(data) => Some(ds4_full(data, 3)),
        (0x31, Model::DualSense | Model::DualSenseEdge) if data.len() >= BT_INPUT_LEN - 4 && bt_crc_ok(data) => {
            Some(ds5_full(model, data, 2))
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Calibration {
    pub bias: [i16; 6],
    pub scale: [f32; 6],
}

const GYRO_TO_RAD: f32 = PI / 180.0 / GYRO_RES_PER_DEG;
const ACCEL_TO_MS2: f32 = STANDARD_GRAVITY / ACCEL_RES_PER_G;

impl Default for Calibration {
    fn default() -> Self {
        Self {
            bias: [0; 6],
            scale: [
                64.0 * GYRO_TO_RAD,
                64.0 * GYRO_TO_RAD,
                64.0 * GYRO_TO_RAD,
                ACCEL_TO_MS2,
                ACCEL_TO_MS2,
                ACCEL_TO_MS2,
            ],
        }
    }
}

impl Calibration {
    pub fn parse(data: &[u8], interleaved_gyro: bool) -> Option<Self> {
        if data.len() < 35 {
            return None;
        }
        let v = |at: usize| f32::from(le16(data, at));
        let (plus, minus) = if interleaved_gyro {
            ([7, 9, 11], [13, 15, 17])
        } else {
            ([7, 11, 15], [9, 13, 17])
        };
        let speed = (v(19) + v(21)) * GYRO_RES_PER_DEG;
        let mut bias = [0i16; 6];
        let mut sensitivity = [0f32; 6];
        for axis in 0..3 {
            bias[axis] = le16(data, 1 + 2 * axis);
            sensitivity[axis] = speed / (v(plus[axis]) - v(minus[axis]));
            let (acc_plus, acc_minus) = (le16(data, 23 + 4 * axis), le16(data, 25 + 4 * axis));
            let range = i32::from(acc_plus) - i32::from(acc_minus);
            bias[3 + axis] = (i32::from(acc_plus) - range / 2) as i16;
            sensitivity[3 + axis] = 2.0 * ACCEL_RES_PER_G / range as f32;
        }
        for axis in 0..6 {
            let nominal = if axis < 3 { 64.0 } else { 1.0 };
            let ratio = sensitivity[axis] / nominal;
            if bias[axis].unsigned_abs() > 1024 || !ratio.is_finite() || (1.0 - ratio).abs() > 0.5 {
                return None;
            }
        }
        let scale = std::array::from_fn(|axis| sensitivity[axis] * if axis < 3 { GYRO_TO_RAD } else { ACCEL_TO_MS2 });
        Some(Self { bias, scale })
    }

    pub fn apply(&self, raw: [i16; 6]) -> GamepadMotion {
        let value = |axis: usize| (f32::from(raw[axis]) - f32::from(self.bias[axis])) * self.scale[axis];
        GamepadMotion {
            gyro: [value(0), value(1), value(2)],
            accel: [value(3), value(4), value(5)],
        }
    }
}

pub(crate) fn interleaved_gyro(model: Model, link: Link, product_id: u16) -> bool {
    model == Model::DualShock4 && (link == Link::Bluetooth || product_id == DS4_DONGLE)
}

pub(crate) fn stick(value: u8) -> f32 {
    let centered = f32::from(value) - 128.0;
    if centered >= 0.0 { centered / 127.0 } else { centered / 128.0 }
}

pub(crate) fn trigger(value: u8) -> f32 {
    f32::from(value) / 255.0
}

pub(crate) fn trigger_pressed(was_pressed: bool, value: f32) -> bool {
    if was_pressed {
        value > TRIGGER_RELEASE
    } else {
        value >= TRIGGER_PRESS
    }
}

pub(crate) fn convert(model: Model, raw: &RawState, calibration: &Calibration, previous_buttons: u32) -> Input {
    let triggers = raw.triggers.map(trigger);
    let mut buttons = raw.buttons;
    for (value, button) in triggers
        .iter()
        .zip([GamepadButton::LeftTrigger2, GamepadButton::RightTrigger2])
    {
        if trigger_pressed(previous_buttons & bit(button) != 0, *value) {
            buttons |= bit(button);
        }
    }
    let [lx, ly, rx, ry] = raw.sticks.map(stick);
    let max = model.touchpad_max();
    let touches = raw.touches.map(|touches| {
        std::array::from_fn(|finger| GamepadTouch {
            finger: finger as u8,
            is_down: touches[finger].is_down,
            position: [
                (f32::from(touches[finger].x) / max[0]).clamp(0.0, 1.0),
                (f32::from(touches[finger].y) / max[1]).clamp(0.0, 1.0),
            ],
        })
    });
    Input {
        buttons,
        sticks: [lx, -ly, rx, -ry],
        triggers,
        motion: raw.imu.map(|imu| calibration.apply(imu)),
        touches,
        battery: raw.battery,
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use super::*;
    use crate::GamepadAxis;
    use crate::GamepadButton::*;
    use crate::GamepadInputStorage;
    use crate::sony::output::crc32;
    use crate::sony::write_input;

    #[test]
    fn the_ds4_adapter_reports_a_pad_only_while_one_is_paired() {
        let mut data = [0u8; 64];
        data[0] = 0x01;
        assert_eq!(dongle_status(&data), Some(true));
        data[31] = 0x04;
        assert_eq!(dongle_status(&data), Some(false));
        data[31] = 0xfb;
        assert_eq!(dongle_status(&data), Some(true), "only bit 2 counts");
        assert_eq!(dongle_status(&data[..10]), None, "simple report");
        data[0] = 0x11;
        assert_eq!(dongle_status(&data), None);
        assert_eq!(dongle_status(&[]), None);
    }

    fn mask(buttons: &[GamepadButton]) -> u32 {
        buttons.iter().fold(0, |mask, button| mask | bit(*button))
    }

    fn put16(data: &mut [u8], at: usize, value: i16) {
        data[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn put_touch(data: &mut [u8], at: usize, is_down: bool, id: u8, x: u16, y: u16) {
        data[at] = if is_down { id & 0x7f } else { 0x80 | id };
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
                is_down: true,
                x: 1919,
                y: 1079
            }
        );
        assert!(!touches[1].is_down);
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
        assert!(!touches[0].is_down);
        assert_eq!(
            touches[1],
            RawTouch {
                is_down: true,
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
                    is_down: true,
                    x: 1919,
                    y: 1079,
                },
                RawTouch {
                    is_down: false,
                    x: 0,
                    y: 0,
                },
            ]),
            ..Default::default()
        };
        let ds5 = convert(Model::DualSense, &raw, &Calibration::default(), 0).touches.unwrap();
        assert_eq!((ds5[0].finger, ds5[0].is_down, ds5[0].position), (0, true, [1.0, 1.0]));
        assert_eq!((ds5[1].finger, ds5[1].is_down), (1, false));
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
}
