use std::collections::HashSet;

use aphyn_ffi::FfiIndexMap;

use crate::DEFAULT_LIGHT;
use crate::GamepadCommand;
use crate::GamepadInputStorage;
use crate::gilrs_backend::GilrsBackend;
use crate::sony::SonyBackend;
use crate::xbox::XboxBackend;

pub(crate) type Pads = FfiIndexMap<usize, GamepadInputStorage>;

#[derive(Default)]
pub(crate) struct Ids(usize);

impl Ids {
    pub fn next(&mut self) -> usize {
        let id = self.0;
        self.0 += 1;
        id
    }
}

pub struct GamepadHost {
    ids: Ids,
    seen: HashSet<usize>,
    gilrs: Option<GilrsBackend>,
    sony: SonyBackend,
    xbox: XboxBackend,
}

impl GamepadHost {
    pub fn new() -> Self {
        let gilrs = match GilrsBackend::new() {
            Ok(gilrs) => Some(gilrs),
            Err(err) => {
                eprintln!("ayf: Failed to init Gilrs(gamepad). {}", err);
                None
            }
        };
        Self {
            ids: Ids::default(),
            seen: HashSet::new(),
            gilrs,
            sony: SonyBackend::new(),
            xbox: XboxBackend::new(),
        }
    }

    pub fn update(&mut self, pads: &mut FfiIndexMap<usize, GamepadInputStorage>) {
        self.update_backends(pads);
        self.light_first_pad(pads);
    }

    fn light_first_pad(&mut self, pads: &mut Pads) {
        let ids: Vec<usize> = pads.keys().copied().collect();
        let count = ids.len();
        for id in ids {
            if !self.seen.insert(id) {
                continue;
            }
            if let Some(pad) = pads.get_mut(&id)
                && lights_by_default(count, pad.info().features.light)
            {
                pad.set_light(DEFAULT_LIGHT);
            }
        }
    }

    fn update_backends(&mut self, pads: &mut Pads) {
        self.sony.update(pads, &mut self.ids);

        let Some(gilrs) = &mut self.gilrs else {
            self.xbox.update(&[]);
            return;
        };
        let sony = &self.sony;
        gilrs.update(pads, &mut self.ids, &|vendor_id, product_id| {
            sony.claims(vendor_id, product_id)
        });

        let mut owned: Vec<(usize, u16, u16)> = gilrs
            .owned()
            .into_iter()
            .filter_map(|id| pads.get(&id).map(|pad| (id, pad.info().vendor_id, pad.info().product_id)))
            .collect();
        owned.sort_unstable();
        self.xbox.update(&owned);

        for (id, ..) in owned {
            let Some(pad) = pads.get_mut(&id) else {
                continue;
            };
            if self.xbox.drives(id) {
                let features = &mut pad.info_mut().features;
                features.rumble = true;
                features.trigger_rumble = true;
            }
            for command in pad.take_commands() {
                if self.xbox.apply(id, command) {
                    continue;
                }
                if let GamepadCommand::Rumble {
                    strong,
                    weak,
                    duration_ms,
                } = command
                {
                    gilrs.rumble(id, strong, weak, duration_ms);
                }
            }
        }
    }

    pub fn release(&mut self) {
        self.sony.release();
        self.xbox.release();
        if let Some(gilrs) = &mut self.gilrs {
            gilrs.release();
        }
    }
}

fn lights_by_default(connected: usize, has_light: bool) -> bool {
    connected == 1 && has_light
}

impl Default for GamepadHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for GamepadHost {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::lights_by_default;

    #[test]
    fn only_a_lone_pad_with_a_light_gets_the_default_colour() {
        assert!(lights_by_default(1, true));
        assert!(!lights_by_default(1, false));
        assert!(!lights_by_default(2, true));
    }
}
