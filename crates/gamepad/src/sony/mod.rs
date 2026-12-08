mod device;
mod output;
mod report;

use std::sync::Arc;

use crate::GamepadAxis;
use crate::GamepadButton;
use crate::GamepadCommand;
use crate::GamepadConnection;
use crate::GamepadFamily;
use crate::GamepadFeatures;
use crate::GamepadInfo;
use crate::GamepadInputStorage;
use crate::host::Ids;
use crate::host::Pads;
use crate::sony::device::Discovery;
use crate::sony::device::Out;
use crate::sony::device::PadLink;
use crate::sony::device::Registry;
use crate::sony::report::Input;
use crate::sony::report::Link;
use crate::sony::report::MAPPED_BUTTONS;
use crate::sony::report::bit;

struct Tracked {
    link: Arc<PadLink>,
    id: usize,
    motion: bool,
}

pub(crate) struct SonyBackend {
    registry: Arc<Registry>,
    discovery: Option<Discovery>,
    tracked: Vec<Tracked>,
    claimed: Vec<(u16, u16)>,
    released: bool,
}

impl SonyBackend {
    pub fn new() -> Self {
        let registry = Arc::new(Registry::default());
        Self {
            discovery: Discovery::start(registry.clone()),
            registry,
            tracked: Vec::new(),
            claimed: Vec::new(),
            released: false,
        }
    }

    pub fn update(&mut self, pads: &mut Pads, ids: &mut Ids) {
        if self.released {
            return;
        }
        self.tracked.retain(|tracked| {
            let alive = tracked.link.is_alive();
            if !alive {
                pads.remove_swap(&tracked.id);
            }
            alive
        });
        self.registry.prune();
        for link in self.registry.pads() {
            if self.tracked.iter().any(|tracked| Arc::ptr_eq(&tracked.link, &link)) {
                continue;
            }
            let id = ids.next();
            pads.insert(id, GamepadInputStorage::with_info(info(&link)));
            self.tracked.push(Tracked { link, id, motion: false });
        }
        for tracked in &mut self.tracked {
            let Some(pad) = pads.get_mut(&tracked.id) else {
                continue;
            };
            for command in GamepadInputStorage::take_commands(pad) {
                match command {
                    GamepadCommand::Motion(enabled) => tracked.motion = enabled,
                    GamepadCommand::TriggerRumble { .. } => (),
                    command => tracked.link.send(Out::Command(command)),
                }
            }
            let (input, latched) = tracked.link.take_input();
            write_input(pad, &input, latched, tracked.motion);
        }
        self.claimed = self
            .tracked
            .iter()
            .map(|tracked| (tracked.link.vendor_id, tracked.link.product_id))
            .collect();
    }

    pub fn claims(&self, vendor_id: u16, product_id: u16) -> bool {
        self.claimed.contains(&(vendor_id, product_id))
    }

    pub fn release(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        if let Some(discovery) = &mut self.discovery {
            discovery.stop();
        }
        self.registry.stop_all();
        self.tracked.clear();
        self.claimed.clear();
    }
}

fn info(link: &PadLink) -> GamepadInfo {
    let dualsense = link.model.is_dualsense();
    let wireless = link.link == Link::Bluetooth || link.product_id == report::DS4_DONGLE;
    GamepadInfo {
        name: link.model.name().into(),
        vendor_id: link.vendor_id,
        product_id: link.product_id,
        family: GamepadFamily::from_ids(link.vendor_id, link.product_id),
        connection: if wireless {
            GamepadConnection::Wireless
        } else {
            GamepadConnection::Wired
        },
        battery_percent: None.into(),
        features: GamepadFeatures {
            has_analog_triggers: true,
            has_rumble: true,
            has_trigger_rumble: false,
            has_light: true,
            has_player_leds: dualsense,
            has_trigger_effects: dualsense,
            has_motion: true,
            has_touchpad: true,
        },
    }
}

fn write_input(pad: &mut GamepadInputStorage, input: &Input, latched: u32, motion: bool) {
    for button in MAPPED_BUTTONS {
        let is_down = input.buttons & bit(button) != 0;
        if !is_down && latched & bit(button) != 0 && !pad.is_pressed(button) {
            pad.press(button);
        }
        GamepadInputStorage::write_pressed(pad, button, is_down);
    }
    GamepadInputStorage::write_button_value(pad, GamepadButton::LeftTrigger2, input.triggers[0]);
    GamepadInputStorage::write_button_value(pad, GamepadButton::RightTrigger2, input.triggers[1]);
    let axes = [
        GamepadAxis::LeftStickX,
        GamepadAxis::LeftStickY,
        GamepadAxis::RightStickX,
        GamepadAxis::RightStickY,
    ];
    for (axis, value) in axes.into_iter().zip(input.sticks) {
        pad.write_axis(axis, value);
    }
    GamepadInputStorage::write_motion(pad, if motion { input.motion } else { None });
    GamepadInputStorage::write_touches(pad, input.touches.as_ref().map_or(&[], |touches| touches.as_slice()));
    GamepadInputStorage::info_mut(pad).battery_percent = input.battery.into();
}
