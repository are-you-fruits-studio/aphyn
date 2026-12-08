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
const RUMBLE_RESEND: Duration = Duration::from_secs(2);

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
    rumble_sent_at: Option<Instant>,
    light: Option<[u8; 3]>,
    player_leds: Option<u8>,
    triggers: [TriggerEffect; 2],
    sent_rumble: Option<[u8; 2]>,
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
            rumble_sent_at: None,
            light: None,
            player_leds: None,
            triggers: [TriggerEffect::Off; 2],
            sent_rumble: None,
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
        if self.sent_rumble != Some(self.rumble) {
            self.rumble_sent_at = Some(now);
        } else if self.rumble != [0; 2] && self.rumble_sent_at.is_some_and(|at| now.duration_since(at) >= RUMBLE_RESEND) {
            self.sent_rumble = None;
            self.rumble_sent_at = Some(now);
        }
    }

    pub fn pending(&mut self, lights_ready: bool) -> Option<Output> {
        if self.model == Model::DualShock4 {
            return self.pending_ds4();
        }
        let mut output = Output::default();
        if self.sent_rumble != Some(self.rumble) {
            output.rumble = Some(self.rumble);
            self.sent_rumble = Some(self.rumble);
        }
        for side in 0..2 {
            if self.sent_triggers[side] != Some(self.triggers[side]) {
                output.triggers[side] = Some(trigger_effect(self.triggers[side]));
                self.sent_triggers[side] = Some(self.triggers[side]);
            }
        }
        let lights_changed = self.light != self.sent_light || self.player_leds != self.sent_player_leds;
        if lights_changed && lights_ready {
            if !self.lights_reset {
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

    fn pending_ds4(&mut self) -> Option<Output> {
        if self.sent_rumble == Some(self.rumble) && self.sent_light == self.light {
            return None;
        }
        self.sent_rumble = Some(self.rumble);
        self.sent_light = self.light;
        Some(Output {
            rumble: Some(self.rumble),
            light: self.light,
            ..Default::default()
        })
    }

    pub fn release(&mut self) -> Output {
        self.rumble = [0; 2];
        self.rumble_until = None;
        self.triggers = [TriggerEffect::Off; 2];
        self.sent_rumble = Some([0; 2]);
        self.sent_triggers = [Some(TriggerEffect::Off); 2];
        let dualsense = self.model.is_dualsense();
        Output {
            rumble: Some([0; 2]),
            light: if dualsense { None } else { self.sent_light },
            triggers: if dualsense { [Some(off()); 2] } else { [None; 2] },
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

#[cfg(test)]
mod tests {
    use super::*;

    const OFF: [u8; 11] = [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    #[test]
    fn crc32_is_the_zlib_one_with_the_seed_byte_first() {
        assert_eq!(crc32(b'1', b"23456789"), 0xcbf4_3926);
    }

    #[test]
    fn effect_bytes_match_the_reference_generator() {
        use TriggerEffect::*;
        assert_eq!(trigger_effect(Off), OFF);
        assert_eq!(
            trigger_effect(Feedback {
                start_zone: 0,
                strength: 8
            }),
            [0x21, 0xff, 0x03, 0xff, 0xff, 0xff, 0x3f, 0, 0, 0, 0]
        );
        assert_eq!(
            trigger_effect(Feedback {
                start_zone: 0,
                strength: 1
            }),
            [0x21, 0xff, 0x03, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            trigger_effect(Feedback {
                start_zone: 3,
                strength: 5
            }),
            [0x21, 0xf8, 0x03, 0x00, 0x48, 0x92, 0x24, 0, 0, 0, 0]
        );
        assert_eq!(
            trigger_effect(Zones([2; 10])),
            [0x21, 0xff, 0x03, 0x49, 0x92, 0x24, 0x09, 0, 0, 0, 0]
        );
        assert_eq!(
            trigger_effect(Zones([0, 0, 1, 2, 3, 4, 5, 6, 7, 8])),
            [0x21, 0xfc, 0x03, 0x00, 0xa2, 0xb1, 0x3e, 0, 0, 0, 0]
        );
        assert_eq!(
            trigger_effect(Weapon {
                start_zone: 2,
                end_zone: 5,
                strength: 8
            }),
            [0x25, 0x24, 0x00, 0x07, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            trigger_effect(Weapon {
                start_zone: 4,
                end_zone: 7,
                strength: 3
            }),
            [0x25, 0x90, 0x00, 0x02, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            trigger_effect(Vibration {
                start_zone: 0,
                amplitude: 8,
                frequency: 30
            }),
            [0x26, 0xff, 0x03, 0xff, 0xff, 0xff, 0x3f, 0, 0, 0x1e, 0]
        );
        assert_eq!(
            trigger_effect(Vibration {
                start_zone: 5,
                amplitude: 3,
                frequency: 200
            }),
            [0x26, 0xe0, 0x03, 0x00, 0x00, 0x49, 0x12, 0, 0, 0xc8, 0]
        );
    }

    #[test]
    fn slope_rounds_half_to_even_like_the_reference_generator() {
        let slope = |start_zone, end_zone, start_strength, end_strength| {
            trigger_effect(TriggerEffect::Slope {
                start_zone,
                end_zone,
                start_strength,
                end_strength,
            })
        };
        assert_eq!(slope(0, 9, 1, 8), [0x21, 0xff, 0x03, 0x88, 0x34, 0xb6, 0x3e, 0, 0, 0, 0]);
        assert_eq!(
            slope(0, 2, 2, 3),
            [0x21, 0xff, 0x03, 0x89, 0x24, 0x49, 0x12, 0, 0, 0, 0],
            "2.5 rounds to 2"
        );
        assert_eq!(slope(2, 6, 4, 8), [0x21, 0xfc, 0x03, 0xc0, 0x58, 0xff, 0x3f, 0, 0, 0, 0]);
        assert_eq!(slope(0, 9, 0, 0), OFF);
    }

    #[test]
    fn zero_strength_turns_the_effect_off_and_ranges_are_clamped() {
        use TriggerEffect::*;
        assert_eq!(
            trigger_effect(Feedback {
                start_zone: 4,
                strength: 0
            }),
            OFF
        );
        assert_eq!(trigger_effect(Zones([0; 10])), OFF);
        assert_eq!(
            trigger_effect(Weapon {
                start_zone: 2,
                end_zone: 5,
                strength: 0
            }),
            OFF
        );
        assert_eq!(
            trigger_effect(Vibration {
                start_zone: 0,
                amplitude: 8,
                frequency: 0
            }),
            OFF
        );
        assert_eq!(
            trigger_effect(Feedback {
                start_zone: 200,
                strength: 200
            }),
            trigger_effect(Feedback {
                start_zone: 9,
                strength: 8
            })
        );
        assert_eq!(
            trigger_effect(Weapon {
                start_zone: 0,
                end_zone: 0,
                strength: 9
            }),
            trigger_effect(Weapon {
                start_zone: 2,
                end_zone: 3,
                strength: 8
            })
        );
    }

    const DS5_USB: Target = Target {
        model: Model::DualSense,
        link: Link::Usb,
        rumble_v2: false,
    };

    fn everything() -> Output {
        Output {
            rumble: Some([200, 100]),
            light: Some([1, 2, 3]),
            player_leds: Some(0x15),
            triggers: [Some(trigger_effect(TriggerEffect::Off)), Some([0x21; 11])],
            reset_lights: false,
        }
    }

    #[test]
    fn dualsense_usb_report_sets_only_the_flags_it_uses() {
        let r = report(DS5_USB, &Output::default(), 0);
        assert_eq!(r.len(), 63);
        assert_eq!(r[0], 0x02);
        assert!(r[1..].iter().all(|b| *b == 0), "nothing valid, nothing changes");

        let rumble = Output {
            rumble: Some([200, 100]),
            ..Default::default()
        };
        let r = report(DS5_USB, &rumble, 0);
        assert_eq!(
            (r[1], r[2], r[3], r[4], r[1 + 38]),
            (0x03, 0x00, 100, 200, 0x00),
            "weak right, strong left"
        );

        let r = report(DS5_USB, &everything(), 0);
        assert_eq!((r[1], r[2]), (0x0f, 0x14));
        assert_eq!(r[11..22], [0x21; 11], "right trigger");
        assert_eq!(r[22..33], OFF, "left trigger");
        assert_eq!(r[44], 0x15 | 0x20);
        assert_eq!(r[45..48], [1, 2, 3]);

        let reset = Output {
            reset_lights: true,
            ..Default::default()
        };
        assert_eq!(report(DS5_USB, &reset, 0)[2], 0x08);
    }

    #[test]
    fn dualsense_new_firmware_uses_the_second_rumble_flag() {
        let target = Target {
            rumble_v2: true,
            ..DS5_USB
        };
        let rumble = Output {
            rumble: Some([0, 0]),
            ..Default::default()
        };
        let r = report(target, &rumble, 0);
        assert_eq!((r[1], r[1 + 38]), (0x02, 0x04));
    }

    #[test]
    fn dualsense_bluetooth_report_frames_the_same_part_with_sequence_tag_and_crc() {
        let target = Target {
            link: Link::Bluetooth,
            ..DS5_USB
        };
        let r = report(target, &everything(), 0x13);
        assert_eq!(r.len(), 78);
        assert_eq!((r[0], r[1], r[2]), (0x31, 0x30, 0x10), "sequence wraps at 4 bits");
        assert_eq!(r[3..50], report(DS5_USB, &everything(), 0)[1..48]);
        assert_eq!(r[74..], crc32(0xa2, &r[..74]).to_le_bytes());
    }

    #[test]
    fn dualshock4_reports_carry_rumble_and_lightbar() {
        let usb = Target {
            model: Model::DualShock4,
            link: Link::Usb,
            rumble_v2: false,
        };
        let r = report(usb, &everything(), 0);
        assert_eq!(r.len(), 32);
        assert_eq!(r[..9], [0x05, 0x03, 0x00, 0x00, 100, 200, 1, 2, 3]);
        assert!(r[9..].iter().all(|b| *b == 0), "no trigger effects or player LEDs");

        let light = Output {
            light: Some([9, 8, 7]),
            ..Default::default()
        };
        assert_eq!(report(usb, &light, 0)[..9], [0x05, 0x02, 0, 0, 0, 0, 9, 8, 7]);

        let bt = Target {
            link: Link::Bluetooth,
            ..usb
        };
        let r = report(bt, &everything(), 5);
        assert_eq!(r.len(), 78);
        assert_eq!(r[..11], [0x11, 0xc4, 0x00, 0x03, 0x00, 0x00, 100, 200, 1, 2, 3]);
        assert_eq!(r[74..], crc32(0xa2, &r[..74]).to_le_bytes());
    }

    #[test]
    fn output_state_writes_only_on_change() {
        let now = Instant::now();
        let mut state = OutputState::new(Model::DualSense);
        let first = state.pending(true).unwrap();
        assert_eq!(first.triggers, [Some(OFF); 2], "triggers are freed on connect");
        assert_eq!(first.rumble, Some([0, 0]), "rumble is stopped on connect");
        assert_eq!(state.pending(true), None);

        state.apply(GamepadCommand::Light([1, 2, 3]), now);
        assert_eq!(
            state.pending(true).unwrap(),
            Output {
                reset_lights: true,
                ..Default::default()
            }
        );
        assert_eq!(state.pending(true).unwrap().light, Some([1, 2, 3]));
        state.apply(GamepadCommand::Light([1, 2, 3]), now);
        assert_eq!(state.pending(true), None, "same color again");

        let effect = TriggerEffect::Feedback {
            start_zone: 0,
            strength: 8,
        };
        state.apply(
            GamepadCommand::TriggerEffect {
                side: GamepadSide::Right,
                effect,
            },
            now,
        );
        let out = state.pending(true).unwrap();
        assert_eq!(out.triggers, [None, Some(trigger_effect(effect))]);
        assert_eq!((out.rumble, out.light), (None, None));
    }

    #[test]
    fn rumble_stops_after_its_duration() {
        let now = Instant::now();
        let mut state = OutputState::new(Model::DualShock4);
        state.apply(
            GamepadCommand::Rumble {
                strong: 1.0,
                weak: 0.5,
                duration_ms: 100,
            },
            now,
        );
        assert_eq!(state.pending(true).unwrap().rumble, Some([255, 128]));
        state.expire(now + Duration::from_millis(99));
        assert_eq!(state.pending(true), None);
        state.expire(now + Duration::from_millis(100));
        assert_eq!(state.pending(true).unwrap().rumble, Some([0, 0]));

        state.apply(
            GamepadCommand::Rumble {
                strong: 1.0,
                weak: 1.0,
                duration_ms: 0,
            },
            now,
        );
        assert_eq!(state.pending(true), None, "zero duration is a stop");
    }

    #[test]
    fn dualshock4_ignores_dualsense_only_commands() {
        let now = Instant::now();
        let mut state = OutputState::new(Model::DualShock4);
        state.apply(GamepadCommand::PlayerLeds(0x1f), now);
        state.apply(
            GamepadCommand::TriggerEffect {
                side: GamepadSide::Left,
                effect: TriggerEffect::Zones([8; 10]),
            },
            now,
        );
        assert_eq!(
            state.pending(true),
            Some(Output {
                rumble: Some([0, 0]),
                ..Default::default()
            })
        );
        state.apply(GamepadCommand::Light([4, 5, 6]), now);
        assert_eq!(
            state.pending(true).unwrap().light,
            Some([4, 5, 6]),
            "no LED reset on a DualShock 4"
        );
        assert_eq!(state.release().triggers, [None; 2]);
    }

    fn rumble(strong: f32, weak: f32, duration_ms: u32) -> GamepadCommand {
        GamepadCommand::Rumble {
            strong,
            weak,
            duration_ms,
        }
    }

    #[test]
    fn the_first_report_stops_rumble_on_every_model() {
        for model in [Model::DualShock4, Model::DualSense, Model::DualSenseEdge] {
            let mut state = OutputState::new(model);
            assert_eq!(state.pending(false).unwrap().rumble, Some([0, 0]), "{model:?}");
            assert_eq!(state.pending(false), None, "{model:?}");
        }
    }

    #[test]
    fn every_dualshock4_report_carries_rumble_and_the_light() {
        let now = Instant::now();
        let mut state = OutputState::new(Model::DualShock4);
        state.pending(true);
        state.apply(GamepadCommand::Light([9, 8, 7]), now);
        let out = state.pending(true).unwrap();
        assert_eq!((out.rumble, out.light), (Some([0, 0]), Some([9, 8, 7])));

        state.apply(rumble(1.0, 0.0, 1000), now);
        let out = state.pending(true).unwrap();
        assert_eq!(
            (out.rumble, out.light),
            (Some([255, 0]), Some([9, 8, 7])),
            "a rumble does not drop the light"
        );
        let usb = Target {
            model: Model::DualShock4,
            link: Link::Usb,
            rumble_v2: false,
        };
        assert_eq!(report(usb, &out, 0)[..9], [0x05, 0x03, 0, 0, 0, 255, 9, 8, 7]);

        let released = state.release();
        assert_eq!((released.rumble, released.light), (Some([0, 0]), Some([9, 8, 7])));
    }

    #[test]
    fn a_repeated_rumble_extends_its_deadline_without_a_new_report() {
        let start = Instant::now();
        let mut state = OutputState::new(Model::DualShock4);
        state.pending(true);
        for frame in 0..30u64 {
            let now = start + Duration::from_millis(16 * frame);
            state.apply(rumble(0.5, 0.5, 100), now);
            state.expire(now);
            let out = state.pending(true);
            assert_eq!(out.is_some(), frame == 0, "frame {frame}");
        }
        let last = start + Duration::from_millis(16 * 29);
        state.expire(last + Duration::from_millis(99));
        assert_eq!(state.pending(true), None);
        state.expire(last + Duration::from_millis(100));
        assert_eq!(state.pending(true).unwrap().rumble, Some([0, 0]));
    }

    #[test]
    fn an_active_rumble_is_sent_again_every_two_seconds() {
        let start = Instant::now();
        let mut state = OutputState::new(Model::DualSense);
        state.pending(true);
        state.apply(rumble(1.0, 1.0, 10_000), start);
        state.expire(start);
        assert_eq!(state.pending(true).unwrap().rumble, Some([255, 255]));
        state.expire(start + Duration::from_millis(1999));
        assert_eq!(state.pending(true), None);
        state.expire(start + RUMBLE_RESEND);
        assert_eq!(state.pending(true).unwrap().rumble, Some([255, 255]));
        state.expire(start + RUMBLE_RESEND + Duration::from_millis(1999));
        assert_eq!(state.pending(true), None);

        state.apply(rumble(0.0, 0.0, 0), start + RUMBLE_RESEND * 2);
        state.expire(start + RUMBLE_RESEND * 2);
        assert_eq!(state.pending(true).unwrap().rumble, Some([0, 0]));
        state.expire(start + RUMBLE_RESEND * 5);
        assert_eq!(state.pending(true), None, "a stopped rumble is not resent");
    }

    #[test]
    fn lights_wait_until_the_pad_is_ready() {
        let now = Instant::now();
        let mut state = OutputState::new(Model::DualSense);
        state.pending(true);
        state.apply(GamepadCommand::PlayerLeds(0x04), now);
        assert_eq!(state.pending(false), None);
        assert!(state.pending(true).unwrap().reset_lights);
        assert_eq!(state.pending(true).unwrap().player_leds, Some(0x04));
    }

    #[test]
    fn release_frees_triggers_and_stops_rumble() {
        let now = Instant::now();
        let mut state = OutputState::new(Model::DualSense);
        state.apply(
            GamepadCommand::Rumble {
                strong: 1.0,
                weak: 1.0,
                duration_ms: 10_000,
            },
            now,
        );
        state.apply(
            GamepadCommand::TriggerEffect {
                side: GamepadSide::Left,
                effect: TriggerEffect::Zones([8; 10]),
            },
            now,
        );
        let out = state.release();
        assert_eq!(out.rumble, Some([0, 0]));
        assert_eq!(out.triggers, [Some(OFF); 2]);
        assert_eq!(state.pending(true), None);
    }
}
