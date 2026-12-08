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
    pub down: bool,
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
        down: data[at] & 0x80 == 0,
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
            down: touches[finger].down,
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
