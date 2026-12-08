use aphyn_ffi::FfiOption;
use aphyn_ffi::FfiString;

pub const DEFAULT_LIGHT: [u8; 3] = [0x78, 0x70, 0xc4];

#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GamepadButton {
    South,
    East,
    North,
    West,
    C,
    Z,
    LeftTrigger,
    LeftTrigger2,
    RightTrigger,
    RightTrigger2,
    Select,
    Start,
    Mode,
    LeftThumb,
    RightThumb,
    DPadUp,
    DPadDown,
    DPadLeft,
    DPadRight,
    Touchpad,
    Mute,
    LeftPaddle,
    RightPaddle,
    LeftFunction,
    RightFunction,
    Unknown,
}

impl GamepadButton {
    pub const ALL: [GamepadButton; 26] = [
        Self::South,
        Self::East,
        Self::North,
        Self::West,
        Self::C,
        Self::Z,
        Self::LeftTrigger,
        Self::LeftTrigger2,
        Self::RightTrigger,
        Self::RightTrigger2,
        Self::Select,
        Self::Start,
        Self::Mode,
        Self::LeftThumb,
        Self::RightThumb,
        Self::DPadUp,
        Self::DPadDown,
        Self::DPadLeft,
        Self::DPadRight,
        Self::Touchpad,
        Self::Mute,
        Self::LeftPaddle,
        Self::RightPaddle,
        Self::LeftFunction,
        Self::RightFunction,
        Self::Unknown,
    ];

    pub fn is_analog_trigger(self) -> bool {
        matches!(self, Self::LeftTrigger2 | Self::RightTrigger2)
    }
}

#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GamepadAxis {
    LeftStickX,
    LeftStickY,
    LeftZ,
    RightStickX,
    RightStickY,
    RightZ,
    DPadX,
    DPadY,
    Unknown,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GamepadSide {
    #[default]
    Left,
    Right,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GamepadFamily {
    #[default]
    Generic,
    Xbox,
    DualShock4,
    DualSense,
    DualSenseEdge,
    SwitchPro,
}

impl GamepadFamily {
    pub fn from_ids(vendor_id: u16, product_id: u16) -> Self {
        match (vendor_id, product_id) {
            (0x054c, 0x05c4 | 0x09cc | 0x0ba0) => Self::DualShock4,
            (0x054c, 0x0ce6) => Self::DualSense,
            (0x054c, 0x0df2) => Self::DualSenseEdge,
            (0x057e, 0x2009) => Self::SwitchPro,
            (0x045e, _) => Self::Xbox,
            _ => Self::Generic,
        }
    }

    pub fn is_playstation(self) -> bool {
        matches!(self, Self::DualShock4 | Self::DualSense | Self::DualSenseEdge)
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GamepadConnection {
    #[default]
    Unknown,
    Wired,
    Wireless,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GamepadFeatures {
    pub has_analog_triggers: bool,
    pub has_rumble: bool,
    pub has_trigger_rumble: bool,
    pub has_light: bool,
    pub has_player_leds: bool,
    pub has_trigger_effects: bool,
    pub has_motion: bool,
    pub has_touchpad: bool,
}

#[repr(C)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GamepadInfo {
    pub name: FfiString,
    pub vendor_id: u16,
    pub product_id: u16,
    pub family: GamepadFamily,
    pub connection: GamepadConnection,
    pub battery_percent: FfiOption<u8>,
    pub features: GamepadFeatures,
}

impl GamepadInfo {
    pub fn battery(&self) -> Option<u8> {
        match self.battery_percent {
            FfiOption::Some(percent) => Some(percent),
            FfiOption::None => None,
        }
    }

    pub fn is_limited(&self) -> bool {
        self.family.is_playstation() && !self.features.has_light
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GamepadMotion {
    pub gyro: [f32; 3],
    pub accel: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GamepadTouch {
    pub finger: u8,
    pub is_down: bool,
    pub position: [f32; 2],
}

#[repr(C, u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TriggerEffect {
    #[default]
    Off,
    Feedback {
        start_zone: u8,
        strength: u8,
    },
    Zones([u8; 10]),
    Slope {
        start_zone: u8,
        end_zone: u8,
        start_strength: u8,
        end_strength: u8,
    },
    Weapon {
        start_zone: u8,
        end_zone: u8,
        strength: u8,
    },
    Vibration {
        start_zone: u8,
        amplitude: u8,
        frequency: u8,
    },
}

#[repr(C, u8)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GamepadCommand {
    Rumble { strong: f32, weak: f32, duration_ms: u32 },
    TriggerRumble { left: f32, right: f32, duration_ms: u32 },
    Light([u8; 3]),
    PlayerLeds(u8),
    TriggerEffect { side: GamepadSide, effect: TriggerEffect },
    Motion(bool),
}
