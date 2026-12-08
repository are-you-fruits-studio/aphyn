use std::collections::HashMap;
use std::ffi::CString;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::mpsc::Sender;
use std::sync::mpsc::TryRecvError;
use std::thread::JoinHandle;
use std::time::Duration;
use std::time::Instant;

use hidapi::BusType;
use hidapi::HidApi;
use hidapi::HidDevice;

use crate::GamepadCommand;
use crate::sony::output;
use crate::sony::output::OutputState;
use crate::sony::output::Target;
use crate::sony::report;
use crate::sony::report::Calibration;
use crate::sony::report::Input;
use crate::sony::report::Link;
use crate::sony::report::Model;

const DISCOVERY_PERIOD: Duration = Duration::from_secs(2);
const READ_TIMEOUT_MS: i32 = 8;
const DS5_BT_LIGHTS_READY_TICKS: u32 = 10_200_000;
const FEATURE_BUFFER_LEN: usize = 64;
const LIGHTS_READY_FALLBACK: Duration = Duration::from_secs(4);
const DONGLE_TIMEOUT: Duration = Duration::from_millis(500);
const REOPEN_DELAY: Duration = Duration::from_secs(2);
const REOPEN_DELAY_MAX: Duration = Duration::from_secs(32);
const STABLE_LIFETIME: Duration = Duration::from_secs(10);
const JOIN_POLL: Duration = Duration::from_millis(5);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) enum Out {
    Command(GamepadCommand),
    Release,
}

#[derive(Default)]
struct Published {
    input: Input,
    latched: u32,
}

pub(crate) struct PadLink {
    path: CString,
    pub vendor_id: u16,
    pub product_id: u16,
    pub model: Model,
    pub link: Link,
    opened: Instant,
    alive: AtomicBool,
    ready: AtomicBool,
    connected: AtomicBool,
    published: Mutex<Published>,
    commands: Mutex<Sender<Out>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl PadLink {
    fn new(path: CString, vendor_id: u16, product_id: u16, model: Model, link: Link, commands: Sender<Out>) -> Self {
        Self {
            path,
            vendor_id,
            product_id,
            model,
            link,
            opened: Instant::now(),
            alive: AtomicBool::new(true),
            ready: AtomicBool::new(false),
            connected: AtomicBool::new(product_id != report::DS4_DONGLE),
            published: Mutex::new(Published::default()),
            commands: Mutex::new(commands),
            thread: Mutex::new(None),
        }
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    pub fn send(&self, out: Out) {
        lock(&self.commands).send(out).ok();
    }

    pub fn take_input(&self) -> (Input, u32) {
        let mut published = lock(&self.published);
        let latched = std::mem::take(&mut published.latched);
        (published.input, latched)
    }

    fn publish(&self, input: Input) {
        let mut published = lock(&self.published);
        published.latched |= input.buttons;
        published.input = input;
    }

    fn set_connected(&self, connected: bool) {
        if !connected {
            *lock(&self.published) = Published::default();
        }
        self.connected.store(connected, Ordering::SeqCst);
    }

    fn join_until(&self, deadline: Instant) {
        let thread = lock(&self.thread).take();
        if let Some(thread) = thread {
            join_until(thread, deadline);
        }
    }
}

struct AliveGuard<'a>(&'a PadLink);

impl Drop for AliveGuard<'_> {
    fn drop(&mut self) {
        self.0.connected.store(false, Ordering::SeqCst);
        self.0.alive.store(false, Ordering::SeqCst);
    }
}

fn join_until(thread: JoinHandle<()>, deadline: Instant) {
    while !thread.is_finished() && Instant::now() < deadline {
        std::thread::sleep(JOIN_POLL);
    }
    if thread.is_finished() {
        thread.join().ok();
    }
}

#[derive(Default)]
pub(crate) struct Registry {
    pads: Mutex<Vec<Arc<PadLink>>>,
    stopped: AtomicBool,
}

impl Registry {
    pub fn pads(&self) -> Vec<Arc<PadLink>> {
        lock(&self.pads).clone()
    }

    pub fn prune(&self) {
        lock(&self.pads).retain(|pad| pad.is_alive());
    }

    fn is_open(&self, path: &CString) -> bool {
        lock(&self.pads).iter().any(|pad| pad.is_alive() && pad.path == *path)
    }

    fn add(&self, pad: Arc<PadLink>) {
        let mut pads = lock(&self.pads);
        if self.stopped.load(Ordering::SeqCst) {
            pad.send(Out::Release);
            return;
        }
        pads.push(pad);
    }

    pub fn stop_all(&self, deadline: Instant) {
        self.stopped.store(true, Ordering::SeqCst);
        let pads = std::mem::take(&mut *lock(&self.pads));
        for pad in &pads {
            pad.send(Out::Release);
        }
        for pad in &pads {
            pad.join_until(deadline);
        }
    }
}

pub(crate) struct Discovery {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Discovery {
    pub fn start(registry: Arc<Registry>) -> Option<Self> {
        let (stop, stopped) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("aphyn_gamepad_sony".into())
            .spawn(move || discover(&registry, &stopped))
            .ok()?;
        Some(Self {
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    pub fn stop(&mut self, deadline: Instant) {
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            join_until(thread, deadline);
        }
    }
}

#[derive(Default)]
pub(crate) struct Backoff {
    paths: HashMap<CString, (u32, Instant)>,
}

impl Backoff {
    pub fn may_open(&self, path: &CString, now: Instant) -> bool {
        self.paths.get(path).is_none_or(|(_, retry_at)| now >= *retry_at)
    }

    pub fn failed(&mut self, path: &CString, now: Instant) {
        let failures = self.paths.get(path).map_or(1, |(failures, _)| failures.saturating_add(1));
        self.paths.insert(path.clone(), (failures, now + reopen_delay(failures)));
    }

    pub fn closed(&mut self, path: &CString, lifetime: Duration, now: Instant) {
        if lifetime >= STABLE_LIFETIME {
            self.paths.remove(path);
        } else {
            self.failed(path, now);
        }
    }
}

pub(crate) fn reopen_delay(failures: u32) -> Duration {
    REOPEN_DELAY
        .saturating_mul(1 << failures.saturating_sub(1).min(16))
        .min(REOPEN_DELAY_MAX)
}

fn discover(registry: &Registry, stopped: &Receiver<()>) {
    let mut api = match HidApi::new() {
        Ok(api) => api,
        Err(err) => {
            eprintln!("ayf: Sony gamepads: no HID access. {}", err);
            return;
        }
    };
    let mut backoff = Backoff::default();
    let mut started: Vec<Arc<PadLink>> = Vec::new();
    loop {
        let now = Instant::now();
        started.retain(|pad| {
            if pad.is_alive() {
                return true;
            }
            backoff.closed(&pad.path, now.duration_since(pad.opened), now);
            false
        });
        scan(&mut api, registry, &mut backoff, &mut started);
        match stopped.recv_timeout(DISCOVERY_PERIOD) {
            Err(RecvTimeoutError::Timeout) => (),
            _ => return,
        }
    }
}

fn scan(api: &mut HidApi, registry: &Registry, backoff: &mut Backoff, started: &mut Vec<Arc<PadLink>>) {
    if api.reset_devices().is_err() {
        return;
    }
    for product_id in report::PRODUCTS {
        api.add_devices(report::SONY, product_id).ok();
    }
    for info in api.device_list() {
        if registry.stopped.load(Ordering::SeqCst) {
            return;
        }
        let path = info.path().to_owned();
        let Some(model) = Model::from_ids(info.vendor_id(), info.product_id()) else {
            continue;
        };
        let now = Instant::now();
        if registry.is_open(&path) || !backoff.may_open(&path, now) {
            continue;
        }
        let Ok(device) = api.open_path(&path) else {
            backoff.failed(&path, now);
            continue;
        };
        let link = if matches!(info.bus_type(), BusType::Bluetooth) {
            Link::Bluetooth
        } else {
            Link::Usb
        };
        match start_pad(device, path.clone(), info.vendor_id(), info.product_id(), model, link) {
            Some(pad) => {
                started.push(pad.clone());
                registry.add(pad);
            }
            None => backoff.failed(&path, now),
        }
    }
}

fn start_pad(device: HidDevice, path: CString, vendor_id: u16, product_id: u16, model: Model, link: Link) -> Option<Arc<PadLink>> {
    let (commands, receiver) = mpsc::channel();
    let pad = Arc::new(PadLink::new(path, vendor_id, product_id, model, link, commands));
    let worker = pad.clone();
    let thread = std::thread::Builder::new()
        .name("aphyn_gamepad_sony_pad".into())
        .spawn(move || {
            let _alive = AliveGuard(&worker);
            run_pad(&device, &worker, &receiver);
        })
        .ok()?;
    *lock(&pad.thread) = Some(thread);
    Some(pad)
}

fn feature(device: &HidDevice, id: u8) -> Option<Vec<u8>> {
    let mut buf = vec![0; FEATURE_BUFFER_LEN];
    buf[0] = id;
    let read = device.get_feature_report(&mut buf).ok()?;
    buf.truncate(read);
    Some(buf)
}

fn calibration(device: &HidDevice, pad: &PadLink) -> Calibration {
    let id = match (pad.model, pad.link) {
        (Model::DualShock4, Link::Usb) => 0x02,
        _ => 0x05,
    };
    let interleaved = report::interleaved_gyro(pad.model, pad.link, pad.product_id);
    feature(device, id)
        .and_then(|data| Calibration::parse(&data, interleaved))
        .unwrap_or_default()
}

fn rumble_v2(device: &HidDevice, model: Model) -> bool {
    if !model.is_dualsense() {
        return false;
    }
    feature(device, 0x20)
        .filter(|data| data.len() >= 46)
        .is_some_and(|data| u16::from_le_bytes([data[44], data[45]]) >= output::DS5_RUMBLE_V2_FIRMWARE)
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DonglePresence {
    last_seen: Option<Instant>,
}

impl DonglePresence {
    pub fn report(&mut self, status: Option<bool>, now: Instant) {
        match status {
            Some(true) => self.last_seen = Some(now),
            Some(false) => self.last_seen = None,
            None => (),
        }
    }

    pub fn is_connected(&self, now: Instant) -> bool {
        self.last_seen.is_some_and(|seen| now.duration_since(seen) < DONGLE_TIMEOUT)
    }
}

fn run_pad(device: &HidDevice, pad: &PadLink, commands: &Receiver<Out>) {
    let dongle = pad.product_id == report::DS4_DONGLE;
    let mut calibration = calibration(device, pad);
    let target = Target {
        model: pad.model,
        link: pad.link,
        rumble_v2: rumble_v2(device, pad.model),
    };
    pad.ready.store(true, Ordering::SeqCst);
    let opened = Instant::now();
    let mut state = OutputState::new(pad.model);
    let mut lights_ready = !(pad.model.is_dualsense() && pad.link == Link::Bluetooth);
    let mut presence = DonglePresence::default();
    let mut seq = 0u8;
    let mut buttons = 0u32;
    let mut buf = [0u8; 128];
    let mut write = |output: &output::Output| {
        seq = seq.wrapping_add(1) & 0x0f;
        device.write(&output::report(target, output, seq)).is_ok()
    };
    loop {
        let now = Instant::now();
        loop {
            match commands.try_recv() {
                Ok(Out::Command(command)) => state.apply(command, now),
                Ok(Out::Release) | Err(TryRecvError::Disconnected) => {
                    write(&state.release());
                    return;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        state.expire(now);
        lights_ready |= opened.elapsed() >= LIGHTS_READY_FALLBACK;
        if let Some(output) = state.pending(lights_ready)
            && !write(&output)
        {
            return;
        }
        let read = match device.read_timeout(&mut buf, READ_TIMEOUT_MS) {
            Ok(read) => read,
            Err(_) => return,
        };
        let data = &buf[..read];
        if dongle {
            presence.report(report::dongle_status(data), Instant::now());
            let connected = presence.is_connected(Instant::now());
            if connected != pad.is_connected() {
                if connected {
                    calibration = self::calibration(device, pad);
                    state = OutputState::new(pad.model);
                    buttons = 0;
                }
                pad.set_connected(connected);
            }
            if !connected {
                continue;
            }
        }
        let Some(raw) = report::parse_input(pad.model, pad.link, data) else {
            continue;
        };
        if raw.sensor_time.is_some_and(|ticks| ticks >= DS5_BT_LIGHTS_READY_TICKS) {
            lights_ready = true;
        }
        let input = report::convert(pad.model, &raw, &calibration, buttons);
        buttons = input.buttons;
        pad.publish(input);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(product_id: u16) -> Arc<PadLink> {
        let (commands, _) = mpsc::channel();
        let model = Model::from_ids(report::SONY, product_id).unwrap_or(Model::DualShock4);
        Arc::new(PadLink::new(
            c"pad".into(),
            report::SONY,
            product_id,
            model,
            Link::Usb,
            commands,
        ))
    }

    #[test]
    fn a_panicking_pad_thread_is_no_longer_alive() {
        let link = pad(0x09cc);
        let worker = link.clone();
        let thread = std::thread::spawn(move || {
            let _alive = AliveGuard(&worker);
            panic!("pad thread failed");
        });
        assert!(thread.join().is_err());
        assert!(!link.is_alive());
        assert!(!link.is_connected());
    }

    #[test]
    fn only_the_adapter_starts_without_a_pad() {
        assert!(pad(0x09cc).is_connected());
        assert!(pad(0x0ce6).is_connected());
        assert!(!pad(report::DS4_DONGLE).is_connected());
    }

    #[test]
    fn the_adapter_pad_disconnects_on_status_or_silence() {
        let now = Instant::now();
        let mut presence = DonglePresence::default();
        assert!(!presence.is_connected(now));
        presence.report(Some(true), now);
        presence.report(None, now + Duration::from_millis(100));
        assert!(presence.is_connected(now + DONGLE_TIMEOUT - Duration::from_millis(1)));
        assert!(!presence.is_connected(now + DONGLE_TIMEOUT), "no status for 500 ms");
        presence.report(Some(true), now);
        presence.report(Some(false), now);
        assert!(!presence.is_connected(now));
    }

    #[test]
    fn reopen_delay_grows_and_is_capped() {
        let delays: Vec<u64> = (1..=8).map(|failures| reopen_delay(failures).as_secs()).collect();
        assert_eq!(delays, [2, 4, 8, 16, 32, 32, 32, 32]);
        assert_eq!(reopen_delay(u32::MAX), REOPEN_DELAY_MAX);
    }

    #[test]
    fn a_failing_path_backs_off_and_a_stable_one_does_not() {
        let now = Instant::now();
        let path = c"/dev/hidraw4".to_owned();
        let mut backoff = Backoff::default();
        assert!(backoff.may_open(&path, now));
        backoff.closed(&path, Duration::from_millis(50), now);
        assert!(!backoff.may_open(&path, now + Duration::from_secs(1)));
        assert!(backoff.may_open(&path, now + REOPEN_DELAY));
        backoff.failed(&path, now);
        assert!(!backoff.may_open(&path, now + Duration::from_secs(3)));
        assert!(backoff.may_open(&path, now + Duration::from_secs(4)));
        backoff.closed(&path, STABLE_LIFETIME, now);
        assert!(backoff.may_open(&path, now), "a pad that ran for a while reopens at once");
    }

    #[test]
    fn a_join_gives_up_at_the_deadline() {
        let (stop, stopped) = mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            stopped.recv().ok();
        });
        let start = Instant::now();
        join_until(thread, start + Duration::from_millis(30));
        assert!(start.elapsed() < Duration::from_secs(1));
        drop(stop);
    }
}
