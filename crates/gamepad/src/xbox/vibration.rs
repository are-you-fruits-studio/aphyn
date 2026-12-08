use std::collections::BTreeMap;
use std::time::Duration;
use std::time::Instant;

use crate::GamepadCommand;

const REFRESH_INTERVAL: Duration = Duration::from_millis(250);

pub(crate) type Key = (u16, u16);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Vibration {
    pub left_motor: f64,
    pub right_motor: f64,
    pub left_trigger: f64,
    pub right_trigger: f64,
}

pub(crate) trait Device: PartialEq {
    fn send(&self, vibration: Vibration);
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
    first: f64,
    second: f64,
    until: Instant,
}

impl Part {
    fn new(first: f32, second: f32, duration_ms: u32, now: Instant) -> Option<Self> {
        let (first, second) = (level(first), level(second));
        if duration_ms == 0 || (first == 0.0 && second == 0.0) {
            return None;
        }
        Some(Self {
            first,
            second,
            until: now + Duration::from_millis(duration_ms.into()),
        })
    }

    fn levels(part: Option<Self>) -> (f64, f64) {
        part.map_or((0.0, 0.0), |part| (part.first, part.second))
    }
}

fn level(value: f32) -> f64 {
    if value > 0.0 { f64::from(value.min(1.0)) } else { 0.0 }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PadVibration {
    rumble: Option<Part>,
    triggers: Option<Part>,
}

impl PadVibration {
    pub fn apply(&mut self, command: GamepadCommand, now: Instant) -> bool {
        match command {
            GamepadCommand::Rumble {
                strong,
                weak,
                duration_ms,
            } => self.rumble = Part::new(strong, weak, duration_ms, now),
            GamepadCommand::TriggerRumble {
                left,
                right,
                duration_ms,
            } => self.triggers = Part::new(left, right, duration_ms, now),
            _ => return false,
        }
        true
    }

    pub fn expire(&mut self, now: Instant) {
        for part in [&mut self.rumble, &mut self.triggers] {
            if part.is_some_and(|part| part.until <= now) {
                *part = None;
            }
        }
    }

    pub fn vibration(&self) -> Vibration {
        let (left_motor, right_motor) = Part::levels(self.rumble);
        let (left_trigger, right_trigger) = Part::levels(self.triggers);
        Vibration {
            left_motor,
            right_motor,
            left_trigger,
            right_trigger,
        }
    }
}

struct Pad {
    key: Key,
    vibration: PadVibration,
}

struct Slot<D> {
    key: Key,
    device: D,
    sent: Vibration,
}

pub(crate) struct Vibrations<D> {
    pads: BTreeMap<usize, Pad>,
    slots: Vec<Slot<D>>,
    last_refresh: Option<Instant>,
}

impl<D: Device> Vibrations<D> {
    pub fn new() -> Self {
        Self {
            pads: BTreeMap::new(),
            slots: Vec::new(),
            last_refresh: None,
        }
    }

    pub fn update(&mut self, pads: &[(usize, u16, u16)], now: Instant, devices: impl FnOnce() -> Vec<(Key, D)>) {
        let changed = self.sync(pads);
        for pad in self.pads.values_mut() {
            pad.vibration.expire(now);
        }
        let due = self
            .last_refresh
            .is_none_or(|last| now.duration_since(last) >= REFRESH_INTERVAL);
        if changed || (due && !self.consistent()) {
            self.refresh(devices(), now);
        }
        self.flush();
    }

    pub fn apply(&mut self, id: usize, command: GamepadCommand, now: Instant) -> bool {
        if !matches!(command, GamepadCommand::Rumble { .. } | GamepadCommand::TriggerRumble { .. }) {
            return false;
        }
        let Some(pad) = self.slot_of(id).and(self.pads.get_mut(&id)) else {
            return false;
        };
        pad.vibration.apply(command, now);
        self.flush();
        true
    }

    pub fn drives(&self, id: usize) -> bool {
        self.slot_of(id).is_some()
    }

    pub fn release(&mut self) {
        self.pads.clear();
        self.flush();
    }

    fn sync(&mut self, pads: &[(usize, u16, u16)]) -> bool {
        let before = self.pads.len();
        self.pads.retain(|id, pad| pads.contains(&(*id, pad.key.0, pad.key.1)));
        let mut changed = self.pads.len() != before;
        for &(id, vendor_id, product_id) in pads {
            if let std::collections::btree_map::Entry::Vacant(entry) = self.pads.entry(id) {
                entry.insert(Pad {
                    key: (vendor_id, product_id),
                    vibration: PadVibration::default(),
                });
                changed = true;
            }
        }
        changed
    }

    fn consistent(&self) -> bool {
        self.pads.values().all(|pad| {
            let pads = self.pads.values().filter(|other| other.key == pad.key).count();
            pads == self.slots.iter().filter(|slot| slot.key == pad.key).count()
        })
    }

    fn slot_of(&self, id: usize) -> Option<usize> {
        let key = self.pads.get(&id)?.key;
        let order = self.pads.range(..id).filter(|(_, pad)| pad.key == key).count();
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.key == key)
            .nth(order)
            .map(|(index, _)| index)
    }

    fn refresh(&mut self, devices: Vec<(Key, D)>, now: Instant) {
        self.last_refresh = Some(now);
        self.slots
            .retain(|slot| devices.iter().any(|(_, device)| *device == slot.device));
        for (key, device) in devices {
            if !self.slots.iter().any(|slot| slot.device == device) {
                self.slots.push(Slot {
                    key,
                    device,
                    sent: Vibration::default(),
                });
            }
        }
    }

    fn flush(&mut self) {
        let mut wanted = vec![Vibration::default(); self.slots.len()];
        for (id, pad) in &self.pads {
            if let Some(index) = self.slot_of(*id) {
                wanted[index] = pad.vibration.vibration();
            }
        }
        for (slot, vibration) in self.slots.iter_mut().zip(wanted) {
            if vibration != slot.sent {
                slot.device.send(vibration);
                slot.sent = vibration;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    const XBOX: Key = (0x045e, 0x0b12);
    const OTHER: Key = (0x045e, 0x02ea);

    type Log = Rc<RefCell<Vec<(u32, Vibration)>>>;

    #[derive(Clone)]
    struct FakeDevice {
        serial: u32,
        log: Log,
    }

    impl PartialEq for FakeDevice {
        fn eq(&self, other: &Self) -> bool {
            self.serial == other.serial
        }
    }

    impl Device for FakeDevice {
        fn send(&self, vibration: Vibration) {
            self.log.borrow_mut().push((self.serial, vibration));
        }
    }

    fn devices(log: &Log, list: &[(Key, u32)]) -> Vec<(Key, FakeDevice)> {
        list.iter()
            .map(|&(key, serial)| {
                (
                    key,
                    FakeDevice {
                        serial,
                        log: log.clone(),
                    },
                )
            })
            .collect()
    }

    fn pads(list: &[(usize, Key)]) -> Vec<(usize, u16, u16)> {
        list.iter()
            .map(|&(id, (vendor_id, product_id))| (id, vendor_id, product_id))
            .collect()
    }

    fn last_sent(log: &Log, serial: u32) -> Option<Vibration> {
        log.borrow()
            .iter()
            .rev()
            .find(|(s, _)| *s == serial)
            .map(|(_, vibration)| *vibration)
    }

    fn left_motor(log: &Log, serial: u32) -> Option<f64> {
        last_sent(log, serial).map(|vibration| vibration.left_motor)
    }

    fn rumble(strong: f32, weak: f32, duration_ms: u32) -> GamepadCommand {
        GamepadCommand::Rumble {
            strong,
            weak,
            duration_ms,
        }
    }

    fn triggers(left: f32, right: f32, duration_ms: u32) -> GamepadCommand {
        GamepadCommand::TriggerRumble {
            left,
            right,
            duration_ms,
        }
    }

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn rumble_and_trigger_rumble_merge_into_one_vibration() {
        let now = Instant::now();
        let mut pad = PadVibration::default();
        assert!(pad.apply(rumble(0.8, 0.3, 1000), now));
        assert!(pad.apply(triggers(0.5, 1.0, 1000), now));
        let vibration = pad.vibration();
        assert_eq!(vibration.left_motor, f64::from(0.8f32));
        assert_eq!(vibration.right_motor, f64::from(0.3f32));
        assert_eq!(vibration.left_trigger, 0.5);
        assert_eq!(vibration.right_trigger, 1.0);
    }

    #[test]
    fn each_part_expires_after_its_own_duration() {
        let now = Instant::now();
        let mut pad = PadVibration::default();
        pad.apply(rumble(1.0, 1.0, 100), now);
        pad.apply(triggers(1.0, 1.0, 300), now);
        pad.expire(now + ms(99));
        assert_eq!(pad.vibration().left_motor, 1.0);
        pad.expire(now + ms(100));
        assert_eq!(pad.vibration().left_motor, 0.0);
        assert_eq!(pad.vibration().left_trigger, 1.0);
        pad.expire(now + ms(300));
        assert_eq!(pad.vibration(), Vibration::default());
    }

    #[test]
    fn zero_duration_or_zero_levels_stop_a_part() {
        let now = Instant::now();
        let mut pad = PadVibration::default();
        pad.apply(rumble(1.0, 1.0, 1000), now);
        pad.apply(triggers(1.0, 1.0, 1000), now);
        pad.apply(rumble(1.0, 1.0, 0), now);
        pad.apply(triggers(0.0, 0.0, 1000), now);
        assert_eq!(pad.vibration(), Vibration::default());
    }

    #[test]
    fn levels_are_clamped_and_nan_is_zero() {
        let now = Instant::now();
        let mut pad = PadVibration::default();
        pad.apply(rumble(2.0, f32::NAN, 1000), now);
        pad.apply(triggers(-1.0, f32::INFINITY, 1000), now);
        let vibration = pad.vibration();
        assert_eq!((vibration.left_motor, vibration.right_motor), (1.0, 0.0));
        assert_eq!((vibration.left_trigger, vibration.right_trigger), (0.0, 1.0));
    }

    #[test]
    fn other_commands_are_not_handled() {
        let now = Instant::now();
        let log = Log::default();
        let mut vibrations = Vibrations::new();
        vibrations.update(&pads(&[(0, XBOX)]), now, || devices(&log, &[(XBOX, 1)]));
        assert!(vibrations.drives(0));
        assert!(!vibrations.apply(0, GamepadCommand::Light([1, 2, 3]), now));
        assert!(log.borrow().is_empty());
    }

    #[test]
    fn pad_without_wgi_gamepad_is_left_to_gilrs() {
        let now = Instant::now();
        let log = Log::default();
        let mut vibrations = Vibrations::new();
        vibrations.update(&pads(&[(0, OTHER)]), now, || devices(&log, &[(XBOX, 1)]));
        assert!(!vibrations.drives(0));
        assert!(!vibrations.apply(0, rumble(1.0, 1.0, 100), now));
        assert!(!vibrations.apply(5, rumble(1.0, 1.0, 100), now));
        assert!(log.borrow().is_empty());
    }

    #[test]
    fn rumble_and_triggers_are_sent_together_and_stop_after_duration() {
        let now = Instant::now();
        let log = Log::default();
        let list = pads(&[(0, XBOX)]);
        let mut vibrations = Vibrations::new();
        vibrations.update(&list, now, || devices(&log, &[(XBOX, 1)]));
        assert!(vibrations.apply(0, rumble(1.0, 0.5, 100), now));
        assert!(vibrations.apply(0, triggers(0.25, 0.75, 200), now));
        assert_eq!(
            last_sent(&log, 1),
            Some(Vibration {
                left_motor: 1.0,
                right_motor: 0.5,
                left_trigger: 0.25,
                right_trigger: 0.75,
            })
        );
        vibrations.update(&list, now + ms(100), || unreachable!());
        assert_eq!(
            last_sent(&log, 1),
            Some(Vibration {
                left_trigger: 0.25,
                right_trigger: 0.75,
                ..Default::default()
            })
        );
        vibrations.update(&list, now + ms(200), || unreachable!());
        assert_eq!(last_sent(&log, 1), Some(Vibration::default()));
    }

    #[test]
    fn unchanged_vibration_is_sent_once() {
        let now = Instant::now();
        let log = Log::default();
        let list = pads(&[(0, XBOX)]);
        let mut vibrations = Vibrations::new();
        vibrations.update(&list, now, || devices(&log, &[(XBOX, 1)]));
        vibrations.apply(0, triggers(1.0, 1.0, 1000), now);
        vibrations.apply(0, triggers(1.0, 1.0, 1000), now);
        vibrations.update(&list, now + ms(16), || unreachable!());
        vibrations.update(&list, now + ms(32), || unreachable!());
        assert_eq!(log.borrow().len(), 1);
    }

    #[test]
    fn identical_pads_match_wgi_gamepads_by_id_order() {
        let now = Instant::now();
        let log = Log::default();
        let mut vibrations = Vibrations::new();
        let list = pads(&[(4, XBOX), (5, OTHER), (7, XBOX)]);
        vibrations.update(&list, now, || devices(&log, &[(XBOX, 1), (OTHER, 2), (XBOX, 3)]));
        vibrations.apply(7, rumble(0.25, 0.0, 1000), now);
        vibrations.apply(5, rumble(0.5, 0.0, 1000), now);
        vibrations.apply(4, rumble(0.75, 0.0, 1000), now);
        assert_eq!(left_motor(&log, 1), Some(0.75));
        assert_eq!(left_motor(&log, 2), Some(0.5));
        assert_eq!(left_motor(&log, 3), Some(0.25));
    }

    #[test]
    fn disconnect_and_reconnect_refresh_the_mapping() {
        let now = Instant::now();
        let log = Log::default();
        let mut vibrations = Vibrations::new();
        vibrations.update(&pads(&[(0, XBOX), (1, XBOX)]), now, || devices(&log, &[(XBOX, 1), (XBOX, 2)]));
        vibrations.apply(1, rumble(0.5, 0.0, 10_000), now);
        assert_eq!(left_motor(&log, 2), Some(0.5));

        vibrations.update(&pads(&[(1, XBOX)]), now + ms(10), || devices(&log, &[(XBOX, 2)]));
        assert!(vibrations.drives(1));
        assert!(!vibrations.drives(0));

        vibrations.update(&pads(&[(1, XBOX), (2, XBOX)]), now + ms(20), || {
            devices(&log, &[(XBOX, 2), (XBOX, 3)])
        });
        vibrations.apply(2, rumble(0.25, 0.0, 10_000), now + ms(20));
        assert_eq!(left_motor(&log, 2), Some(0.5));
        assert_eq!(left_motor(&log, 3), Some(0.25));
    }

    #[test]
    fn lagging_wgi_list_is_refreshed_with_a_throttle() {
        let now = Instant::now();
        let log = Log::default();
        let list = pads(&[(0, XBOX)]);
        let mut vibrations = Vibrations::new();
        vibrations.update(&list, now, Vec::new);
        assert!(!vibrations.drives(0));
        vibrations.update(&list, now + ms(10), || unreachable!());
        vibrations.update(&list, now + REFRESH_INTERVAL, || devices(&log, &[(XBOX, 1)]));
        assert!(vibrations.drives(0));
        vibrations.update(&list, now + REFRESH_INTERVAL * 4, || unreachable!());
    }

    #[test]
    fn removed_pad_stops_its_gamepad_vibrating() {
        let now = Instant::now();
        let log = Log::default();
        let mut vibrations = Vibrations::new();
        vibrations.update(&pads(&[(0, XBOX)]), now, || devices(&log, &[(XBOX, 1)]));
        vibrations.apply(0, rumble(1.0, 1.0, 10_000), now);
        vibrations.update(&[], now + ms(10), || devices(&log, &[(XBOX, 1)]));
        assert_eq!(last_sent(&log, 1), Some(Vibration::default()));
    }

    #[test]
    fn release_stops_every_vibrating_gamepad() {
        let now = Instant::now();
        let log = Log::default();
        let mut vibrations = Vibrations::new();
        vibrations.update(&pads(&[(0, XBOX), (1, XBOX)]), now, || devices(&log, &[(XBOX, 1), (XBOX, 2)]));
        vibrations.apply(0, rumble(1.0, 1.0, 10_000), now);
        vibrations.apply(1, triggers(1.0, 1.0, 10_000), now);
        vibrations.release();
        assert_eq!(last_sent(&log, 1), Some(Vibration::default()));
        assert_eq!(last_sent(&log, 2), Some(Vibration::default()));
    }
}
