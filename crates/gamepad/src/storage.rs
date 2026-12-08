use aphyn_ffi::FfiIndexMap;
use aphyn_ffi::FfiIndexSet;
use aphyn_ffi::FfiOption;
use aphyn_ffi::FfiVec;

use crate::GamepadAxis;
use crate::GamepadButton;
use crate::GamepadCommand;
use crate::GamepadInfo;
use crate::GamepadMotion;
use crate::GamepadSide;
use crate::GamepadTouch;
use crate::TriggerEffect;

#[repr(C)]
#[derive(Clone, Default)]
pub struct GamepadInputStorage {
    pressed: FfiIndexSet<GamepadButton>,
    frame_pressed: FfiIndexSet<GamepadButton>,
    frame_released: FfiIndexSet<GamepadButton>,
    values: FfiIndexMap<GamepadButton, f32>,
    axes: FfiIndexMap<GamepadAxis, f32>,
    info: GamepadInfo,
    motion: FfiOption<GamepadMotion>,
    touches: FfiVec<GamepadTouch>,
    commands: FfiVec<GamepadCommand>,
}

impl GamepadInputStorage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_info(info: GamepadInfo) -> Self {
        Self { info, ..Self::default() }
    }

    pub fn is_pressed(&self, k: GamepadButton) -> bool {
        self.pressed.contains(&k)
    }

    pub fn is_just_pressed(&self, k: GamepadButton) -> bool {
        self.frame_pressed.contains(&k)
    }

    pub fn is_just_released(&self, k: GamepadButton) -> bool {
        self.frame_released.contains(&k)
    }

    pub fn read_button_value(&self, k: GamepadButton) -> f32 {
        match self.values.get(&k) {
            Some(v) => *v,
            None if self.is_pressed(k) => 1.0,
            None => 0.0,
        }
    }

    pub fn read_axis(&self, a: GamepadAxis) -> f32 {
        self.axes.get(&a).copied().unwrap_or_default()
    }

    pub fn info(&self) -> &GamepadInfo {
        &self.info
    }

    pub fn motion(&self) -> Option<&GamepadMotion> {
        match &self.motion {
            FfiOption::Some(m) => Some(m),
            FfiOption::None => None,
        }
    }

    pub fn touches(&self) -> &[GamepadTouch] {
        &self.touches
    }

    pub fn set_rumble(&mut self, strong: f32, weak: f32, duration_ms: u32) {
        self.commands.push(GamepadCommand::Rumble {
            strong,
            weak,
            duration_ms,
        });
    }

    pub fn set_trigger_rumble(&mut self, left: f32, right: f32, duration_ms: u32) {
        self.commands.push(GamepadCommand::TriggerRumble {
            left,
            right,
            duration_ms,
        });
    }

    pub fn set_light(&mut self, rgb: [u8; 3]) {
        self.commands.push(GamepadCommand::Light(rgb));
    }

    pub fn set_player_leds(&mut self, mask: u8) {
        self.commands.push(GamepadCommand::PlayerLeds(mask));
    }

    pub fn set_trigger_effect(&mut self, side: GamepadSide, effect: TriggerEffect) {
        self.commands.push(GamepadCommand::TriggerEffect { side, effect });
    }

    pub fn set_motion_enabled(&mut self, enabled: bool) {
        self.commands.push(GamepadCommand::Motion(enabled));
    }

    pub fn take_commands(this: &mut Self) -> Vec<GamepadCommand> {
        std::mem::take(&mut this.commands).into_iter().collect()
    }

    pub fn write_axis(&mut self, a: GamepadAxis, v: f32) {
        self.axes.insert(a, v);
    }

    pub fn write_button_value(this: &mut Self, k: GamepadButton, v: f32) {
        this.values.insert(k, v);
    }

    pub fn press(&mut self, k: GamepadButton) {
        if !self.pressed.contains(&k) {
            self.pressed.insert(k);
            self.frame_pressed.insert(k);
        }
    }

    pub fn release(&mut self, k: GamepadButton) {
        if self.pressed.contains(&k) {
            self.pressed.remove_swap(&k);
            self.frame_released.insert(k);
        }
    }

    pub fn write_pressed(this: &mut Self, k: GamepadButton, is_down: bool) {
        if is_down {
            this.press(k);
        } else {
            this.release(k);
        }
    }

    pub fn info_mut(this: &mut Self) -> &mut GamepadInfo {
        &mut this.info
    }

    pub fn write_motion(this: &mut Self, motion: Option<GamepadMotion>) {
        this.motion = motion.into();
    }

    pub fn write_touches(this: &mut Self, touches: &[GamepadTouch]) {
        this.touches.clear();
        this.touches.extend_from_slice(touches);
    }

    pub fn clear(&mut self) {
        self.pressed.clear();
        self.values.clear();
        self.axes.clear();
        self.frame_pressed.clear();
        self.frame_released.clear();
        self.touches.clear();
        self.motion = FfiOption::None;
    }

    pub fn clear_frame(&mut self) {
        self.frame_pressed.clear();
        self.frame_released.clear();
    }
}
