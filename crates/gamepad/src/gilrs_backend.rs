use std::collections::HashMap;

use gilrs::Axis;
use gilrs::Button;
use gilrs::EventType;
use gilrs::GamepadId;
use gilrs::Gilrs;
use gilrs::GilrsBuilder;
use gilrs::PowerInfo;

use crate::GamepadAxis;
use crate::GamepadButton;
use crate::GamepadConnection;
use crate::GamepadFamily;
use crate::GamepadFeatures;
use crate::GamepadInfo;
use crate::GamepadInputStorage;
use crate::host::Ids;
use crate::host::Pads;

pub(crate) type Key = (u16, u16);

pub(crate) struct GilrsBackend {
    gilrs: Gilrs,
    pads: HashMap<GamepadId, usize>,
}

impl GilrsBackend {
    pub fn new() -> Result<Self, String> {
        let gilrs = GilrsBuilder::new()
            .with_force_feedback(false)
            .build()
            .map_err(|err| err.to_string())?;
        Ok(Self {
            gilrs,
            pads: HashMap::new(),
        })
    }

    pub fn update(&mut self, pads: &mut Pads, ids: &mut Ids, claimed: &dyn Fn(Key) -> usize) -> Vec<Key> {
        let mut disconnected = Vec::new();
        self.reconcile(pads, ids, claimed);
        while let Some(event) = self.gilrs.next_event() {
            match event.event {
                EventType::Connected => {
                    self.reconcile(pads, ids, claimed);
                    continue;
                }
                EventType::Disconnected => {
                    disconnected.push(self.key(event.id));
                    self.untrack(event.id, pads);
                    continue;
                }
                _ => (),
            }
            let Some(pad) = self.pads.get(&event.id).and_then(|id| pads.get_mut(id)) else {
                continue;
            };
            match event.event {
                EventType::ButtonPressed(button, _) => pad.press(button_from_gilrs(button)),
                EventType::ButtonReleased(button, _) => pad.release(button_from_gilrs(button)),
                EventType::ButtonChanged(button, value, _) => {
                    let button = button_from_gilrs(button);
                    if shows_analog_trigger(button, value) {
                        GamepadInputStorage::info_mut(pad).features.has_analog_triggers = true;
                    }
                    GamepadInputStorage::write_button_value(pad, button, value)
                }
                EventType::AxisChanged(axis, value, _) => pad.write_axis(axis_from_gilrs(axis), value),
                _ => (),
            }
        }
        disconnected
    }

    pub fn owned(&self) -> Vec<usize> {
        self.pads.values().copied().collect()
    }

    fn key(&self, gamepad_id: GamepadId) -> Key {
        let gamepad = self.gilrs.gamepad(gamepad_id);
        (
            gamepad.vendor_id().unwrap_or_default(),
            gamepad.product_id().unwrap_or_default(),
        )
    }

    fn reconcile(&mut self, pads: &mut Pads, ids: &mut Ids, claimed: &dyn Fn(Key) -> usize) {
        let connected: Vec<(usize, Key)> = self
            .gilrs
            .gamepads()
            .map(|(gamepad_id, _)| (usize::from(gamepad_id), self.key(gamepad_id)))
            .collect();
        let skipped = skipped_by_claims(&connected, claimed);
        let gamepad_ids: Vec<GamepadId> = self.gilrs.gamepads().map(|(gamepad_id, _)| gamepad_id).collect();
        for gamepad_id in gamepad_ids {
            if skipped.contains(&usize::from(gamepad_id)) {
                self.untrack(gamepad_id, pads);
            } else {
                self.track(gamepad_id, pads, ids);
            }
        }
    }

    fn track(&mut self, gamepad_id: GamepadId, pads: &mut Pads, ids: &mut Ids) {
        if self.pads.contains_key(&gamepad_id) {
            return;
        }
        let gamepad = self.gilrs.gamepad(gamepad_id);
        let (vendor_id, product_id) = self.key(gamepad_id);
        let (connection, battery_percent) = power(gamepad.power_info());
        let info = GamepadInfo {
            name: gamepad.name().into(),
            vendor_id,
            product_id,
            family: GamepadFamily::from_ids(vendor_id, product_id),
            connection,
            battery_percent: battery_percent.into(),
            features: GamepadFeatures::default(),
        };

        let id = ids.next();
        self.pads.insert(gamepad_id, id);
        pads.insert(id, GamepadInputStorage::with_info(info));
    }

    fn untrack(&mut self, gamepad_id: GamepadId, pads: &mut Pads) {
        if let Some(id) = self.pads.remove(&gamepad_id) {
            pads.remove_swap(&id);
        }
    }
}

pub(crate) fn skipped_by_claims(pads: &[(usize, Key)], claimed: &dyn Fn(Key) -> usize) -> Vec<usize> {
    let mut ordered = pads.to_vec();
    ordered.sort_unstable();
    let mut skipped_per_key: HashMap<Key, usize> = HashMap::new();
    let mut skipped = Vec::new();
    for (order, key) in ordered {
        let count = skipped_per_key.entry(key).or_default();
        if *count < claimed(key) {
            *count += 1;
            skipped.push(order);
        }
    }
    skipped
}

pub(crate) fn shows_analog_trigger(button: GamepadButton, value: f32) -> bool {
    button.is_analog_trigger() && value > 0.0 && value < 1.0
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

#[cfg(test)]
mod tests {
    use super::*;

    const DS4: Key = (0x054c, 0x09cc);
    const XBOX: Key = (0x045e, 0x0b12);

    #[test]
    fn claims_skip_as_many_pads_per_ids_as_are_claimed_in_gilrs_order() {
        let pads = [(3, DS4), (0, XBOX), (1, DS4), (2, DS4)];
        let claims = |key: Key| if key == DS4 { 2 } else { 0 };
        assert_eq!(skipped_by_claims(&pads, &claims), vec![1, 2]);
        assert_eq!(skipped_by_claims(&pads, &|_| 0), Vec::<usize>::new());
        assert_eq!(skipped_by_claims(&pads, &|_| 9), vec![0, 1, 2, 3]);
    }

    #[test]
    fn an_identical_pad_hid_could_not_open_stays_on_gilrs() {
        let pads = [(0, DS4), (1, DS4)];
        assert_eq!(skipped_by_claims(&pads, &|_| 1), vec![0]);
    }

    #[test]
    fn only_a_partly_pulled_trigger_shows_it_is_analog() {
        assert!(shows_analog_trigger(GamepadButton::RightTrigger2, 0.4));
        assert!(!shows_analog_trigger(GamepadButton::RightTrigger2, 1.0), "digital press");
        assert!(!shows_analog_trigger(GamepadButton::LeftTrigger2, 0.0), "digital release");
        assert!(!shows_analog_trigger(GamepadButton::South, 0.4));
    }
}
