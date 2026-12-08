use std::collections::HashMap;

use gilrs::Axis;
use gilrs::Button;
use gilrs::EventType;
use gilrs::GamepadId;
use gilrs::Gilrs;
use gilrs::GilrsBuilder;
use gilrs::PowerInfo;
use gilrs::ff::BaseEffect;
use gilrs::ff::BaseEffectType;
use gilrs::ff::Effect;
use gilrs::ff::EffectBuilder;
use gilrs::ff::Replay;
use gilrs::ff::Ticks;

use crate::GamepadAxis;
use crate::GamepadButton;
use crate::GamepadConnection;
use crate::GamepadFamily;
use crate::GamepadFeatures;
use crate::GamepadInfo;
use crate::GamepadInputStorage;
use crate::host::Ids;
use crate::host::Pads;

pub(crate) struct GilrsBackend {
    gilrs: Gilrs,
    pads: HashMap<GamepadId, usize>,
    rumbles: HashMap<usize, Effect>,
}

impl GilrsBackend {
    pub fn new() -> Result<Self, String> {
        let gilrs = GilrsBuilder::new()
            .with_force_feedback(!cfg!(windows))
            .build()
            .map_err(|err| err.to_string())?;
        Ok(Self {
            gilrs,
            pads: HashMap::new(),
            rumbles: HashMap::new(),
        })
    }

    pub fn update(&mut self, pads: &mut Pads, ids: &mut Ids, claimed: &dyn Fn(u16, u16) -> bool) {
        let connected: Vec<GamepadId> = self.gilrs.gamepads().map(|(id, _)| id).collect();
        for gamepad_id in connected {
            self.track(gamepad_id, pads, ids, claimed);
        }

        while let Some(event) = self.gilrs.next_event() {
            if let EventType::Connected = event.event {
                self.track(event.id, pads, ids, claimed);
                continue;
            }
            if let EventType::Disconnected = event.event {
                self.untrack(event.id, pads);
                continue;
            }
            let Some(pad) = self.pads.get(&event.id).and_then(|id| pads.get_mut(id)) else {
                continue;
            };
            match event.event {
                EventType::ButtonPressed(button, _) => pad.press(button_from_gilrs(button)),
                EventType::ButtonReleased(button, _) => pad.release(button_from_gilrs(button)),
                EventType::ButtonChanged(button, value, _) => {
                    let button = button_from_gilrs(button);
                    if button.is_analog_trigger() {
                        GamepadInputStorage::info_mut(pad).features.has_analog_triggers = true;
                    }
                    GamepadInputStorage::write_button_value(pad, button, value)
                }
                EventType::AxisChanged(axis, value, _) => pad.write_axis(axis_from_gilrs(axis), value),
                _ => (),
            }
        }
    }

    pub fn owned(&self) -> Vec<usize> {
        self.pads.values().copied().collect()
    }

    pub fn rumble(&mut self, id: usize, strong: f32, weak: f32, duration_ms: u32) {
        let Some(gamepad_id) = self.pads.iter().find(|(_, pad)| **pad == id).map(|(g, _)| *g) else {
            return;
        };
        self.play_rumble(gamepad_id, id, strong, weak, duration_ms);
    }

    pub fn release(&mut self) {
        self.rumbles.clear();
    }

    fn track(&mut self, gamepad_id: GamepadId, pads: &mut Pads, ids: &mut Ids, claimed: &dyn Fn(u16, u16) -> bool) {
        let gamepad = self.gilrs.gamepad(gamepad_id);
        let vendor_id = gamepad.vendor_id().unwrap_or_default();
        let product_id = gamepad.product_id().unwrap_or_default();

        if claimed(vendor_id, product_id) {
            self.untrack(gamepad_id, pads);
            return;
        }
        if self.pads.contains_key(&gamepad_id) {
            return;
        }

        let (connection, battery_percent) = power(gamepad.power_info());
        let info = GamepadInfo {
            name: gamepad.name().into(),
            vendor_id,
            product_id,
            family: GamepadFamily::from_ids(vendor_id, product_id),
            connection,
            battery_percent: battery_percent.into(),
            features: GamepadFeatures {
                has_rumble: !cfg!(windows) && gamepad.is_ff_supported(),
                ..Default::default()
            },
        };

        let id = ids.next();
        self.pads.insert(gamepad_id, id);
        pads.insert(id, GamepadInputStorage::with_info(info));
    }

    fn untrack(&mut self, gamepad_id: GamepadId, pads: &mut Pads) {
        if let Some(id) = self.pads.remove(&gamepad_id) {
            self.rumbles.remove(&id);
            pads.remove_swap(&id);
        }
    }

    fn play_rumble(&mut self, gamepad_id: GamepadId, id: usize, strong: f32, weak: f32, duration_ms: u32) {
        self.rumbles.remove(&id);
        if duration_ms == 0 || (strong <= 0.0 && weak <= 0.0) {
            return;
        }

        let scheduling = Replay {
            play_for: Ticks::from_ms(duration_ms),
            ..Default::default()
        };
        let effect = EffectBuilder::new()
            .add_effect(BaseEffect {
                kind: BaseEffectType::Strong {
                    magnitude: magnitude(strong),
                },
                scheduling,
                ..Default::default()
            })
            .add_effect(BaseEffect {
                kind: BaseEffectType::Weak {
                    magnitude: magnitude(weak),
                },
                scheduling,
                ..Default::default()
            })
            .gamepads(&[gamepad_id])
            .repeat(gilrs::ff::Repeat::For(Ticks::from_ms(duration_ms)))
            .finish(&mut self.gilrs);

        if let Ok(effect) = effect
            && effect.play().is_ok()
        {
            self.rumbles.insert(id, effect);
        }
    }
}

fn magnitude(value: f32) -> u16 {
    (value.clamp(0.0, 1.0) * u16::MAX as f32) as u16
}

fn power(info: PowerInfo) -> (GamepadConnection, Option<u8>) {
    match info {
        PowerInfo::Wired => (GamepadConnection::Wired, None),
        PowerInfo::Discharging(percent) => (GamepadConnection::Wireless, Some(percent)),
        PowerInfo::Charging(percent) => (GamepadConnection::Wired, Some(percent)),
        PowerInfo::Charged => (GamepadConnection::Wired, Some(100)),
        PowerInfo::Unknown => (GamepadConnection::Unknown, None),
    }
}

pub(crate) fn button_from_gilrs(button: Button) -> GamepadButton {
    match button {
        Button::South => GamepadButton::South,
        Button::East => GamepadButton::East,
        Button::North => GamepadButton::North,
        Button::West => GamepadButton::West,
        Button::C => GamepadButton::C,
        Button::Z => GamepadButton::Z,
        Button::LeftTrigger => GamepadButton::LeftTrigger,
        Button::LeftTrigger2 => GamepadButton::LeftTrigger2,
        Button::RightTrigger => GamepadButton::RightTrigger,
        Button::RightTrigger2 => GamepadButton::RightTrigger2,
        Button::Select => GamepadButton::Select,
        Button::Start => GamepadButton::Start,
        Button::Mode => GamepadButton::Mode,
        Button::LeftThumb => GamepadButton::LeftThumb,
        Button::RightThumb => GamepadButton::RightThumb,
        Button::DPadUp => GamepadButton::DPadUp,
        Button::DPadDown => GamepadButton::DPadDown,
        Button::DPadLeft => GamepadButton::DPadLeft,
        Button::DPadRight => GamepadButton::DPadRight,
        Button::Unknown => GamepadButton::Unknown,
    }
}

pub(crate) fn axis_from_gilrs(axis: Axis) -> GamepadAxis {
    match axis {
        Axis::LeftStickX => GamepadAxis::LeftStickX,
        Axis::LeftStickY => GamepadAxis::LeftStickY,
        Axis::LeftZ => GamepadAxis::LeftZ,
        Axis::RightStickX => GamepadAxis::RightStickX,
        Axis::RightStickY => GamepadAxis::RightStickY,
        Axis::RightZ => GamepadAxis::RightZ,
        Axis::DPadX => GamepadAxis::DPadX,
        Axis::DPadY => GamepadAxis::DPadY,
        Axis::Unknown => GamepadAxis::Unknown,
    }
}
