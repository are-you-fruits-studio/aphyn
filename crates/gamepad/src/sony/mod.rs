mod device;
mod output;
mod report;

#[cfg(test)]
mod output_tests;
#[cfg(test)]
mod report_tests;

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
            for command in pad.take_commands() {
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
            analog_triggers: true,
            rumble: true,
            trigger_rumble: false,
            light: true,
            player_leds: dualsense,
            trigger_effects: dualsense,
            motion: true,
            touchpad: true,
        },
    }
}

fn write_input(pad: &mut GamepadInputStorage, input: &Input, latched: u32, motion: bool) {
    for button in MAPPED_BUTTONS {
        let down = input.buttons & bit(button) != 0;
        if !down && latched & bit(button) != 0 && !pad.is_pressed(button) {
            pad.press(button);
        }
        pad.set_pressed(button, down);
    }
    pad.write_button_value(GamepadButton::LeftTrigger2, input.triggers[0]);
    pad.write_button_value(GamepadButton::RightTrigger2, input.triggers[1]);
    let axes = [
        GamepadAxis::LeftStickX,
        GamepadAxis::LeftStickY,
        GamepadAxis::RightStickX,
        GamepadAxis::RightStickY,
    ];
    for (axis, value) in axes.into_iter().zip(input.sticks) {
        pad.write_axis(axis, value);
    }
    pad.write_motion(if motion { input.motion } else { None });
    match &input.touches {
        Some(touches) => pad.write_touches(touches),
        None => pad.write_touches(&[]),
    }
    pad.info_mut().battery_percent = input.battery.into();
}
