use std::time::Duration;
use std::time::Instant;

use crate::GamepadCommand;
use crate::GamepadSide;
use crate::TriggerEffect;
use crate::sony::report::Link;
use crate::sony::report::Model;

pub(crate) const DS5_USB_LEN: usize = 63;
pub(crate) const DS4_USB_LEN: usize = 32;
pub(crate) const BT_LEN: usize = 78;
const DS5_COMMON_LEN: usize = 47;
const DS4_COMMON_LEN: usize = 10;
const BT_OUTPUT_CRC_SEED: u8 = 0xa2;
const DS5_BT_TAG: u8 = 0x10;
const DS4_BT_HW_CONTROL: u8 = 0xc4;

const DS5_FLAG0_RUMBLE: u8 = 0x01;
const DS5_FLAG0_HAPTICS_SELECT: u8 = 0x02;
const DS5_FLAG0_RIGHT_TRIGGER: u8 = 0x04;
const DS5_FLAG0_LEFT_TRIGGER: u8 = 0x08;
const DS5_FLAG1_LIGHTBAR: u8 = 0x04;
const DS5_FLAG1_RESET_LIGHTS: u8 = 0x08;
const DS5_FLAG1_PLAYER_LEDS: u8 = 0x10;
const DS5_FLAG2_RUMBLE_V2: u8 = 0x04;
const DS5_PLAYER_LEDS_INSTANT: u8 = 0x20;
pub(crate) const DS5_RUMBLE_V2_FIRMWARE: u16 = 0x0224;

const DS4_FLAG_RUMBLE: u8 = 0x01;
const DS4_FLAG_LIGHTBAR: u8 = 0x02;

const EFFECT_OFF: u8 = 0x05;
const EFFECT_FEEDBACK: u8 = 0x21;
const EFFECT_WEAPON: u8 = 0x25;
const EFFECT_VIBRATION: u8 = 0x26;
const ZONES: usize = 10;
const MAX_STRENGTH: u8 = 8;

pub(crate) fn crc32(seed: u8, data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in std::iter::once(&seed).chain(data) {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn off() -> [u8; 11] {
    let mut out = [0; 11];
    out[0] = EFFECT_OFF;
    out
}

fn zone_bits(strengths: &[u8; ZONES]) -> (u16, u32) {
    let (mut active, mut forces) = (0u16, 0u32);
    for (zone, &strength) in strengths.iter().enumerate() {
        if strength > 0 {
            active |= 1 << zone;
            forces |= u32::from(strength.min(MAX_STRENGTH) - 1) << (3 * zone);
        }
    }
    (active, forces)
}

fn zoned(mode: u8, strengths: &[u8; ZONES]) -> [u8; 11] {
    let (active, forces) = zone_bits(strengths);
    if active == 0 {
        return off();
    }
    let mut out = [0; 11];
    out[0] = mode;
    out[1..3].copy_from_slice(&active.to_le_bytes());
    out[3..7].copy_from_slice(&forces.to_le_bytes());
    out
}

fn from_zone(start_zone: u8, strength: u8) -> [u8; ZONES] {
    let start = usize::from(start_zone.min(ZONES as u8 - 1));
    std::array::from_fn(|zone| if zone >= start { strength.min(MAX_STRENGTH) } else { 0 })
}

pub(crate) fn trigger_effect(effect: TriggerEffect) -> [u8; 11] {
    match effect {
        TriggerEffect::Off => off(),
        TriggerEffect::Feedback { start_zone, strength } => zoned(EFFECT_FEEDBACK, &from_zone(start_zone, strength)),
        TriggerEffect::Zones(strengths) => zoned(EFFECT_FEEDBACK, &strengths),
        TriggerEffect::Slope {
            start_zone,
            end_zone,
            start_strength,
            end_strength,
        } => {
            if start_strength == 0 && end_strength == 0 {
                return off();
            }
            let start = start_zone.min(8);
            let end = end_zone.clamp(start + 1, 9);
            let from = start_strength.clamp(1, MAX_STRENGTH);
            let to = end_strength.clamp(1, MAX_STRENGTH);
            let slope = (f32::from(to) - f32::from(from)) / f32::from(end - start);
            let strengths = std::array::from_fn(|zone| match zone as u8 {
                z if z < start => 0,
                z if z <= end => (f32::from(from) + slope * f32::from(z - start)).round_ties_even() as u8,
                _ => to,
            });
            zoned(EFFECT_FEEDBACK, &strengths)
        }
        TriggerEffect::Weapon {
            start_zone,
            end_zone,
            strength,
        } => {
            if strength == 0 {
                return off();
            }
            let start = start_zone.clamp(2, 7);
            let end = end_zone.clamp(start + 1, 8);
            let zones: u16 = (1 << start) | (1 << end);
            let mut out = [0; 11];
            out[0] = EFFECT_WEAPON;
            out[1..3].copy_from_slice(&zones.to_le_bytes());
            out[3] = strength.min(MAX_STRENGTH) - 1;
            out
        }
        TriggerEffect::Vibration {
            start_zone,
            amplitude,
            frequency,
        } => {
            if amplitude == 0 || frequency == 0 {
                return off();
            }
            let mut out = zoned(EFFECT_VIBRATION, &from_zone(start_zone, amplitude));
            out[9] = frequency;
            out
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Output {
    pub rumble: Option<[u8; 2]>,
    pub light: Option<[u8; 3]>,
    pub player_leds: Option<u8>,
    pub triggers: [Option<[u8; 11]>; 2],
    pub reset_lights: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub model: Model,
    pub link: Link,
    pub rumble_v2: bool,
}

pub(crate) fn ds5_common(output: &Output, rumble_v2: bool) -> [u8; DS5_COMMON_LEN] {
    let mut c = [0; DS5_COMMON_LEN];
    if let Some([strong, weak]) = output.rumble {
        c[0] |= DS5_FLAG0_HAPTICS_SELECT;
        if rumble_v2 {
            c[38] |= DS5_FLAG2_RUMBLE_V2;
        } else {
            c[0] |= DS5_FLAG0_RUMBLE;
        }
        c[2] = weak;
        c[3] = strong;
    }
    if let Some(right) = output.triggers[1] {
        c[0] |= DS5_FLAG0_RIGHT_TRIGGER;
        c[10..21].copy_from_slice(&right);
    }
    if let Some(left) = output.triggers[0] {
        c[0] |= DS5_FLAG0_LEFT_TRIGGER;
        c[21..32].copy_from_slice(&left);
    }
    if output.reset_lights {
        c[1] |= DS5_FLAG1_RESET_LIGHTS;
    }
    if let Some(mask) = output.player_leds {
        c[1] |= DS5_FLAG1_PLAYER_LEDS;
        c[43] = (mask & 0x1f) | DS5_PLAYER_LEDS_INSTANT;
    }
    if let Some(rgb) = output.light {
        c[1] |= DS5_FLAG1_LIGHTBAR;
        c[44..47].copy_from_slice(&rgb);
    }
    c
}

pub(crate) fn ds4_common(output: &Output) -> [u8; DS4_COMMON_LEN] {
    let mut c = [0; DS4_COMMON_LEN];
    if let Some([strong, weak]) = output.rumble {
        c[0] |= DS4_FLAG_RUMBLE;
        c[3] = weak;
        c[4] = strong;
    }
    if let Some(rgb) = output.light {
        c[0] |= DS4_FLAG_LIGHTBAR;
        c[5..8].copy_from_slice(&rgb);
    }
    c
}

fn seal_bt(report: &mut [u8; BT_LEN]) {
    let crc = crc32(BT_OUTPUT_CRC_SEED, &report[..BT_LEN - 4]);
    report[BT_LEN - 4..].copy_from_slice(&crc.to_le_bytes());
}

pub(crate) fn report(target: Target, output: &Output, seq: u8) -> Vec<u8> {
    match (target.model, target.link) {
        (Model::DualShock4, Link::Usb) => {
            let mut r = [0; DS4_USB_LEN];
            r[0] = 0x05;
            r[1..1 + DS4_COMMON_LEN].copy_from_slice(&ds4_common(output));
            r.to_vec()
        }
        (Model::DualShock4, Link::Bluetooth) => {
            let mut r = [0; BT_LEN];
            r[0] = 0x11;
            r[1] = DS4_BT_HW_CONTROL;
            r[3..3 + DS4_COMMON_LEN].copy_from_slice(&ds4_common(output));
            seal_bt(&mut r);
            r.to_vec()
        }
        (_, Link::Usb) => {
            let mut r = [0; DS5_USB_LEN];
            r[0] = 0x02;
            r[1..1 + DS5_COMMON_LEN].copy_from_slice(&ds5_common(output, target.rumble_v2));
            r.to_vec()
        }
        (_, Link::Bluetooth) => {
            let mut r = [0; BT_LEN];
            r[0] = 0x31;
            r[1] = (seq & 0x0f) << 4;
            r[2] = DS5_BT_TAG;
            r[3..3 + DS5_COMMON_LEN].copy_from_slice(&ds5_common(output, target.rumble_v2));
            seal_bt(&mut r);
            r.to_vec()
        }
    }
}

fn motor(value: f32) -> u8 {
    if value.is_finite() {
        (value.clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        0
    }
}

#[derive(Clone, Debug)]
pub(crate) struct OutputState {
    model: Model,
    rumble: [u8; 2],
    rumble_until: Option<Instant>,
    light: Option<[u8; 3]>,
    player_leds: Option<u8>,
    triggers: [TriggerEffect; 2],
    sent_rumble: [u8; 2],
    sent_light: Option<[u8; 3]>,
    sent_player_leds: Option<u8>,
    sent_triggers: [Option<TriggerEffect>; 2],
    lights_reset: bool,
}

impl OutputState {
    pub fn new(model: Model) -> Self {
        Self {
            model,
            rumble: [0; 2],
            rumble_until: None,
            light: None,
            player_leds: None,
            triggers: [TriggerEffect::Off; 2],
            sent_rumble: [0; 2],
            sent_light: None,
            sent_player_leds: None,
            sent_triggers: [None; 2],
            lights_reset: false,
        }
    }

    pub fn apply(&mut self, command: GamepadCommand, now: Instant) {
        match command {
            GamepadCommand::Rumble {
                strong,
                weak,
                duration_ms,
            } => {
                self.rumble = [motor(strong), motor(weak)];
                if duration_ms == 0 || self.rumble == [0; 2] {
                    self.rumble = [0; 2];
                    self.rumble_until = None;
                } else {
                    self.rumble_until = Some(now + Duration::from_millis(u64::from(duration_ms)));
                }
            }
            GamepadCommand::Light(rgb) => self.light = Some(rgb),
            GamepadCommand::PlayerLeds(mask) if self.model.is_dualsense() => self.player_leds = Some(mask & 0x1f),
            GamepadCommand::TriggerEffect { side, effect } if self.model.is_dualsense() => {
                self.triggers[side_index(side)] = effect;
            }
            _ => (),
        }
    }

    pub fn expire(&mut self, now: Instant) {
        if self.rumble_until.is_some_and(|until| now >= until) {
            self.rumble = [0; 2];
            self.rumble_until = None;
        }
    }

    pub fn pending(&mut self, lights_ready: bool) -> Option<Output> {
        let mut output = Output::default();
        if self.rumble != self.sent_rumble {
            output.rumble = Some(self.rumble);
            self.sent_rumble = self.rumble;
        }
        if self.model.is_dualsense() {
            for side in 0..2 {
                if self.sent_triggers[side] != Some(self.triggers[side]) {
                    output.triggers[side] = Some(trigger_effect(self.triggers[side]));
                    self.sent_triggers[side] = Some(self.triggers[side]);
                }
            }
        }
        let lights_changed = self.light != self.sent_light || self.player_leds != self.sent_player_leds;
        if lights_changed && lights_ready {
            if self.model.is_dualsense() && !self.lights_reset {
                self.lights_reset = true;
                output.reset_lights = true;
                return Some(output);
            }
            if self.light != self.sent_light {
                output.light = self.light;
                self.sent_light = self.light;
            }
            if self.player_leds != self.sent_player_leds {
                output.player_leds = self.player_leds;
                self.sent_player_leds = self.player_leds;
            }
        }
        (output != Output::default()).then_some(output)
    }

    pub fn release(&mut self) -> Output {
        self.rumble = [0; 2];
        self.rumble_until = None;
        self.triggers = [TriggerEffect::Off; 2];
        self.sent_rumble = [0; 2];
        self.sent_triggers = [Some(TriggerEffect::Off); 2];
        let triggers = if self.model.is_dualsense() {
            [Some(off()); 2]
        } else {
            [None; 2]
        };
        Output {
            rumble: Some([0; 2]),
            triggers,
            ..Default::default()
        }
    }
}

fn side_index(side: GamepadSide) -> usize {
    match side {
        GamepadSide::Left => 0,
        GamepadSide::Right => 1,
    }
}
