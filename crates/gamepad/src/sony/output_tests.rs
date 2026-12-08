use std::time::Duration;
use std::time::Instant;

use crate::GamepadCommand;
use crate::GamepadSide;
use crate::TriggerEffect;
use crate::sony::output::*;
use crate::sony::report::Link;
use crate::sony::report::Model;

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
    assert_eq!(first.rumble, None);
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
    assert_eq!(state.pending(true), None, "same colour again");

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
    assert_eq!(state.pending(true), None);
    state.apply(GamepadCommand::Light([4, 5, 6]), now);
    assert_eq!(
        state.pending(true).unwrap().light,
        Some([4, 5, 6]),
        "no LED reset on a DualShock 4"
    );
    assert_eq!(state.release().triggers, [None; 2]);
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
