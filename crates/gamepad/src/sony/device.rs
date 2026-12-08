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
    alive: AtomicBool,
    published: Mutex<Published>,
    commands: Mutex<Sender<Out>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl PadLink {
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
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

    fn join(&self) {
        let thread = lock(&self.thread).take();
        if let Some(thread) = thread {
            thread.join().ok();
        }
    }

    fn stop(&self) {
        self.send(Out::Release);
        self.join();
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
            drop(pads);
            pad.stop();
            return;
        }
        pads.push(pad);
    }

    pub fn stop_all(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        let pads = std::mem::take(&mut *lock(&self.pads));
        for pad in &pads {
            pad.send(Out::Release);
        }
        for pad in &pads {
            pad.join();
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

    pub fn stop(&mut self) {
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

fn discover(registry: &Registry, stopped: &Receiver<()>) {
    let mut api = match HidApi::new() {
        Ok(api) => api,
        Err(err) => {
            eprintln!("ayf: Sony gamepads: no HID access. {}", err);
            return;
        }
    };
    loop {
        scan(&mut api, registry);
        match stopped.recv_timeout(DISCOVERY_PERIOD) {
            Err(RecvTimeoutError::Timeout) => (),
            _ => return,
        }
    }
}

fn scan(api: &mut HidApi, registry: &Registry) {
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
        if registry.is_open(&path) {
            continue;
        }
        let Ok(device) = api.open_path(&path) else {
            continue;
        };
        let link = if matches!(info.bus_type(), BusType::Bluetooth) {
            Link::Bluetooth
        } else {
            Link::Usb
        };
        if let Some(pad) = start_pad(device, path, info.vendor_id(), info.product_id(), model, link) {
            registry.add(pad);
        }
    }
}

fn start_pad(device: HidDevice, path: CString, vendor_id: u16, product_id: u16, model: Model, link: Link) -> Option<Arc<PadLink>> {
    let (commands, receiver) = mpsc::channel();
    let pad = Arc::new(PadLink {
        path,
        vendor_id,
        product_id,
        model,
        link,
        alive: AtomicBool::new(true),
        published: Mutex::new(Published::default()),
        commands: Mutex::new(commands),
        thread: Mutex::new(None),
    });
    let worker = pad.clone();
    let thread = std::thread::Builder::new()
        .name("aphyn_gamepad_sony_pad".into())
        .spawn(move || {
            run_pad(&device, &worker, &receiver);
            worker.alive.store(false, Ordering::SeqCst);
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

fn run_pad(device: &HidDevice, pad: &PadLink, commands: &Receiver<Out>) {
    let calibration = calibration(device, pad);
    let target = Target {
        model: pad.model,
        link: pad.link,
        rumble_v2: rumble_v2(device, pad.model),
    };
    let opened = Instant::now();
    let mut state = OutputState::new(pad.model);
    let mut lights_ready = !(pad.model.is_dualsense() && pad.link == Link::Bluetooth);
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
        let Some(raw) = report::parse_input(pad.model, pad.link, &buf[..read]) else {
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
