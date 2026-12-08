use std::time::Instant;

use windows::Gaming::Input::Gamepad;
use windows::Gaming::Input::GamepadVibration;
use windows::Gaming::Input::RawGameController;

use super::vibration::Device;
use super::vibration::Key;
use super::vibration::Vibration;
use super::vibration::Vibrations;
use crate::GamepadCommand;

#[derive(PartialEq)]
pub(crate) struct WgiGamepad(Gamepad);

impl Device for WgiGamepad {
    fn send(&self, vibration: Vibration) {
        let _ = self.0.SetVibration(GamepadVibration {
            LeftMotor: vibration.left_motor,
            RightMotor: vibration.right_motor,
            LeftTrigger: vibration.left_trigger,
            RightTrigger: vibration.right_trigger,
        });
    }
}

fn gamepads() -> Vec<(Key, WgiGamepad)> {
    let Ok(gamepads) = Gamepad::Gamepads() else {
        return Vec::new();
    };
    let count = gamepads.Size().unwrap_or(0);
    (0..count)
        .filter_map(|index| {
            let gamepad = gamepads.GetAt(index).ok()?;
            let raw = RawGameController::FromGameController(&gamepad).ok()?;
            let key = (raw.HardwareVendorId().ok()?, raw.HardwareProductId().ok()?);
            Some((key, WgiGamepad(gamepad)))
        })
        .collect()
}

pub(crate) struct XboxBackend {
    vibrations: Vibrations<WgiGamepad>,
}

impl XboxBackend {
    pub fn new() -> Self {
        Self {
            vibrations: Vibrations::new(),
        }
    }

    pub fn update(&mut self, pads: &[(usize, u16, u16)]) {
        self.vibrations.update(pads, Instant::now(), gamepads);
    }

    pub fn apply(&mut self, id: usize, command: GamepadCommand) -> bool {
        self.vibrations.apply(id, command, Instant::now())
    }

    pub fn drives(&self, id: usize) -> bool {
        self.vibrations.drives(id)
    }

    pub fn release(&mut self) {
        self.vibrations.release();
    }
}
