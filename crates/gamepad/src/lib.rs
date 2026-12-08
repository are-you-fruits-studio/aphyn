//! # aphyn_gamepad
//!
//! Gamepads for the engine: their state as games read it ([`GamepadInputStorage`]), the commands games send them
//! (rumble, light, trigger effects, motion) and [`GamepadHost`](host::GamepadHost), which `aphyn_app` runs on the
//! event-loop thread to talk to the devices.
//!
//! # How to use
//!
//! #### Reading a pad
//!
//! `aphyn_app::InputResource::gamepads` maps a pad id to its [`GamepadInputStorage`]. Ids are assigned on connection and
//! never reused while the app runs. Buttons have a held state and one-frame edges; analog triggers
//! ([`GamepadButton::LeftTrigger2`], [`GamepadButton::RightTrigger2`]) also have a value 0..1, and sticks are axes -1..1
//! with Y up positive:
//!
//! ```
//! use aphyn_gamepad::*;
//!
//! let mut pad = GamepadInputStorage::new();
//! pad.press(GamepadButton::South);
//! GamepadInputStorage::write_button_value(&mut pad, GamepadButton::RightTrigger2, 0.4);
//! pad.write_axis(GamepadAxis::LeftStickY, 1.0);
//!
//! assert!(pad.is_just_pressed(GamepadButton::South));
//! assert_eq!(pad.read_button_value(GamepadButton::RightTrigger2), 0.4);
//! assert_eq!(pad.read_button_value(GamepadButton::South), 1.0);
//! assert_eq!(pad.read_axis(GamepadAxis::LeftStickY), 1.0);
//!
//! pad.clear_frame();
//! assert!(pad.is_pressed(GamepadButton::South) && !pad.is_just_pressed(GamepadButton::South));
//! ```
//!
//! [`GamepadInputStorage::info`] tells what the pad is and can do ([`GamepadInfo`]: name, vendor and product id,
//! [`GamepadFamily`], [`GamepadConnection`], battery, [`GamepadFeatures`]). [`GamepadInputStorage::motion`] (gyro in
//! rad/s, accelerometer in m/s²) is present only while motion is enabled on a pad that has it, and
//! [`GamepadInputStorage::touches`] lists the touchpad fingers with positions 0..1.
//!
//! #### Sending commands
//!
//! Commands are queued on the pad and sent by the host at the start of the next frame. A pad that lacks a feature
//! ignores the command, so a game checks [`GamepadFeatures`] only to show the player what is available:
//!
//! ```
//! use aphyn_gamepad::*;
//!
//! let mut pad = GamepadInputStorage::new();
//! pad.set_rumble(1.0, 0.3, 250);
//! pad.set_light([255, 80, 0]);
//! pad.set_trigger_effect(GamepadSide::Right, TriggerEffect::Feedback { start_zone: 2, strength: 6 });
//! pad.set_motion_enabled(true);
//!
//! assert_eq!(GamepadInputStorage::take_commands(&mut pad).len(), 4);
//! assert!(GamepadInputStorage::take_commands(&mut pad).is_empty());
//! ```
//!
//! [`set_rumble(strong, weak, duration_ms)`](GamepadInputStorage::set_rumble) drives the low and high frequency motors
//! (0..1) for the given time; a zero duration or zero levels stop them. Sending the same levels again before the time
//! runs out extends it, so a game can repeat a short rumble every frame to hold it.
//! [`set_trigger_rumble(left, right, duration_ms)`](GamepadInputStorage::set_trigger_rumble) drives the trigger motors
//! of pads that have them (Xbox One and Series on Windows). [`set_light`](GamepadInputStorage::set_light) sets the light
//! bar color until the next command or the end of the app (the light is not restored on exit); a pad keeps the color
//! the OS gave it until then, and `set_light(DEFAULT_LIGHT)` uses Aphyn's berry color, [`DEFAULT_LIGHT`].
//! [`set_player_leds`](GamepadInputStorage::set_player_leds) takes a mask of the DualSense's five player LEDs (bit 2 is
//! the middle one). Motion is off until [`set_motion_enabled(true)`](GamepadInputStorage::set_motion_enabled).
//!
//! [`TriggerEffect`] sets a DualSense adaptive trigger. The travel is ten zones, 0 at the top; strengths and amplitudes
//! are 1..8 (0 turns the effect off) and the vibration frequency is in Hz. `Feedback` resists from `start_zone` to the
//! bottom, [`TriggerEffect::Zones`] gives every zone its own strength (0 is free), `Slope` ramps between two zones,
//! `Weapon` resists between two zones and gives way like a trigger, and `Vibration` buzzes from `start_zone`. Values
//! outside these ranges are clamped.
//!
//! #### Units and conventions
//!
//! - Sticks are -1..1 with X right and Y up positive; analog triggers are 0..1 and count as pressed from 0.75 until they
//!   drop to 0.65.
//! - [`GamepadMotion`] uses SDL's convention, in the pad's own frame: gyro in rad/s and accelerometer in m/s², +X right,
//!   +Y up (a pad lying flat reads about +9.81 on Y), +Z towards the player, counter-clockwise rotation positive.
//! - Touchpad positions are 0..1 from the top-left corner of the pad's touchpad.
//! - Ids are assigned on connection and never reused while the app runs; a pad that reconnects gets a new id, and so does
//!   a PlayStation pad that HID takes over from `gilrs` a moment after it appeared. A DualShock 4 on Sony's wireless
//!   adapter appears only while a pad is paired with the adapter, and gets a new id each time one pairs.
//! - [`GamepadFeatures`] are known on connection, except `has_analog_triggers` on pads driven by `gilrs`, which turns
//!   true on the first analog trigger movement.
//!
//! #### Which pads get what
//!
//! Every pad the OS exposes works through `gilrs`: buttons, analog triggers, sticks, name, ids and battery, but no
//! rumble. PlayStation pads (DualShock 4, DualSense, DualSense Edge) are driven directly over HID when the process can
//! open them, which adds rumble, motion, touchpad, light bar, player LEDs and DualSense trigger effects. On Windows,
//! Xbox and compatible pads (those Windows.Gaming.Input lists as a `Gamepad`) get rumble, and Xbox One and Series pads
//! also trigger rumble. Other pads have no rumble yet; on Linux it comes with the planned evdev backend that replaces
//! `gilrs`. On exit the host stops rumble and turns trigger effects off.
//!
//! #### Device access on Linux
//!
//! HID goes through `/dev/hidraw*`, which only root can open unless a udev rule grants it to the logged-in user. Steam's
//! `steam-devices` package ships such rules for USB and Bluetooth, so most players have them. Without access a
//! PlayStation pad still works through `gilrs` with buttons, sticks and analog triggers, and
//! [`GamepadInfo::is_limited`] is true, so a game can tell the player why rumble, the light bar, motion and trigger
//! effects are missing. A game shipped outside Steam can install a rule like this one, for example as
//! `/etc/udev/rules.d/70-sony-gamepads.rules`:
//!
//! ```text
//! KERNEL=="hidraw*", ATTRS{idVendor}=="054c", MODE="0660", TAG+="uaccess"
//! KERNEL=="hidraw*", KERNELS=="*054C:*", MODE="0660", TAG+="uaccess"
//! ```
//!
//! The first line covers USB, the second Bluetooth. Windows needs nothing.
//!
//! # How to maintain
//!
//! #### The host
//!
//! [`GamepadHost`](host::GamepadHost) is created only by `aphyn_app`, on the event-loop thread, and updated once per
//! frame, before the world runs. It lives in the public `host` module and is not re-exported at the crate root, so the
//! facade's glob import does not hand it to games (the `host` module name itself does come along). Each frame it runs
//! the Sony backend first, then `gilrs`, then the Xbox layer with the `gilrs` pads in id order, and finally hands the
//! commands of the `gilrs` pads to the Xbox layer (other commands on them are dropped). Backends never block the frame:
//! HID I/O runs on threads. `GamepadHost::release` (also run by `Drop`, when the event-loop handler is dropped after the
//! loop returns or during a panic) stops rumble and trigger effects and waits at most 500 ms for the HID threads, then
//! leaves the rest running, so exit never hangs on a pad that stopped answering; a killed process cannot do this, so the
//! Sony driver also stops rumble and turns a DualSense's triggers off in its first report to a pad.
//!
//! The two backends see the same PlayStation pad, so `gilrs` skips the ones the Sony backend claims. Claims are counts
//! per vendor and product id: `gilrs` skips, in its own id order, as many pads with those ids as the Sony backend has
//! open, so a pad HID could not open stays on `gilrs`. HID and `gilrs` give no common serial, so with identical pads
//! which physical pad `gilrs` skips is not guaranteed: when only some of them open over HID, one may show up twice and
//! another not at all. When a HID pad's thread ends, its claim stays for 2 s or until `gilrs` reports a disconnect of a
//! pad with the same ids, so an unplugged pad does not flash up as a `gilrs` pad for a frame.
//! Every public type that crosses into a game is `#[repr(C)]` and uses `aphyn_ffi` containers, because games are
//! dynamic libraries; `GamepadButton` and `GamepadAxis` keep the variant names of the `gilrs` enums they replaced.
//!
//! #### Host-only writes
//!
//! [`GamepadInputStorage`] follows `aphyn_window::WindowResource`: what games call is a method (the readers, the `set_*`
//! commands, and `press`, `release`, `write_axis`, `clear`, `clear_frame` and `new`, which mirror
//! `aphyn_app::KeyboardInputStorage` so tests and tools can fake input the same way), and what only the host does is an
//! associated function taking `this: &mut Self` ([`take_commands`](GamepadInputStorage::take_commands),
//! [`info_mut`](GamepadInputStorage::info_mut), [`write_pressed`](GamepadInputStorage::write_pressed),
//! [`write_button_value`](GamepadInputStorage::write_button_value), [`write_motion`](GamepadInputStorage::write_motion),
//! [`write_touches`](GamepadInputStorage::write_touches)), so it does not show up as a method on a game's pad. A new
//! host-side mutator follows the same rule. Unlike the keyboard's, `press` adds an edge only when the button was not
//! held, because backends write the full button state every frame.
//!
//! #### gilrs
//!
//! `gilrs` gives every pad its buttons, axes, `ButtonChanged` trigger values, name, ids and power state. A trigger value
//! strictly between 0 and 1 sets `has_analog_triggers`; digital triggers send exactly 0 and 1. It is built with force
//! feedback off on every platform, because its force feedback thread writes every pad that supports it every 50 ms,
//! with zero when nothing plays, including the pads it skips: on Windows that rewrites every Windows.Gaming.Input pad's
//! vibration with the trigger motors at 0, and on Linux the kernel's `hid-playstation` driver turns each write into an
//! output report with the motors and its own light bar color, which stops our rumble and resets a DualShock 4's light.
//!
//! #### Sony pads (`sony/`)
//!
//! `SonyBackend` talks to DualShock 4 (054C:05C4, 09CC, dongle 0BA0), DualSense (0CE6) and DualSense Edge (0DF2) over
//! HID (`hidapi`), on USB and Bluetooth. A discovery thread lists these ids every 2 s and opens new paths; a path that
//! fails to open, or whose pad thread ends within 10 s, waits before the next try (2 s, doubling up to 32 s). Each open
//! pad gets its own thread that owns the `HidDevice`, reads the calibration feature report (DS4 USB 0x02, otherwise
//! 0x05; on Bluetooth this also switches the pad from the simple 0x01 report to the full one) and, on a DualSense, the
//! firmware report 0x20, marks the pad ready, then loops: apply queued commands, expire rumble, write an output report
//! if anything changed, `read_timeout` 8 ms, parse, publish. `update()` only copies published state and forwards
//! commands; it publishes and claims a pad only once it is ready, so a pad stuck in a feature report (hidapi's Windows
//! backend can wait forever there) stays on `gilrs` and blocks neither discovery nor the frame. A drop guard clears the
//! pad's alive flag when its thread ends, also by a panic; a pad whose thread ended is removed.
//!
//! The wireless adapter (0BA0) is open even with no pad paired. Like SDL, its pad counts as connected while the 64-byte
//! 0x01 report has bit 2 of byte 31 clear, and as gone after such a report has it set or after 500 ms without a report
//! saying it is connected. Only then is it published (calibration is read again and the output state starts over); the
//! adapter itself stays claimed, so `gilrs` does not show it as an empty pad either.
//!
//! Input reports: DS4 USB 0x01 (state at byte 1), DS4 Bluetooth 0x11 (byte 3), DualSense USB 0x01 (byte 1), DualSense
//! Bluetooth 0x31 (byte 2), and the 10-byte simple 0x01 report on Bluetooth (sticks, buttons, triggers only). 78-byte
//! Bluetooth reports are checked with CRC-32 seeded with 0xA1. Motion calibration (bias and sensitivity from the feature
//! report, rejected like SDL when implausible) is the only conversion, since the raw axis order already matches SDL's.
//! Button taps between frames are latched by the pad thread and reported as a press and a release in the same frame.
//!
//! Output: DualSense USB 0x02 / Bluetooth 0x31 (sequence nibble, tag 0x10, CRC-32 seeded 0xA2) share a 47-byte part;
//! DS4 USB 0x05 / Bluetooth 0x11 (byte 1 0xC4, CRC as above). On a DualSense only the valid flags of the fields that
//! changed are set, so the OS keeps control of the rest. A DualShock 4 report always carries the motors and, once a
//! game set one, the light (flags 0x01 and 0x02), because setting one may cancel the other, as SDL and `hid-playstation`
//! note. The first report to a pad stops its rumble. A rumble refreshed with the same levels only moves its deadline;
//! one that stays on is written again every 2 s, since a DualShock 4 stops rumbling after about 5 s (SDL does the same).
//! From DualSense firmware 0x0224 rumble uses the second rumble flag, as SDL does.
//! Trigger effects follow Nielk1's MIT trigger effect generator (Off 0x05, Feedback and Slope as multi-zone 0x21, Weapon
//! 0x25, Vibration 0x26). DualSense lights wait for the Bluetooth connection animation and start with an LED reset.
//! `release()` stops discovery, sends rumble 0 and triggers Off to every pad, and joins the threads within 500 ms; it is
//! idempotent.
//! Do not call `HidApi::disable_device_discovery()`: it panics if another part of the process created a `HidApi` first.
//! Protocol facts come from SDL's HIDAPI drivers (zlib) and public descriptions of the Linux `hid-playstation` driver;
//! no code is copied from either.
//!
//! #### Xbox pads (`xbox/`)
//!
//! On Windows `xbox/` owns all vibration of every pad that Windows.Gaming.Input exposes as a `Gamepad`. Every frame the
//! host passes the `gilrs` pads, as `(id, vendor_id, product_id)` in id order, to `XboxBackend::update`; the k-th pad
//! with a given vendor and product id is driven through the k-th WGI gamepad with the same ids (read through
//! `RawGameController::FromGameController`), so identical pads rely on `gilrs` and WGI listing them in the same order.
//! The WGI list is refreshed when the pad set changes, and at most every 250 ms while the counts differ. `apply` merges
//! `Rumble` (strong to the left motor, weak to the right) and `TriggerRumble` per pad into one `GamepadVibration`,
//! sent only on change; each part expires after its own duration, and the same levels again only move the deadline.
//! The host marks every pad it drives with `has_rumble`, and with `has_trigger_rumble` only a Microsoft pad (vendor
//! 045E) whose product id is not a known Xbox 360 one (028E, 028F, 0291, 02A0, 02A1, 02A9, 0719), since the Xbox 360
//! and third-party pads have no trigger motors. The logic lives in `xbox/vibration.rs`, generic over a `Device` trait and
//! tested on any OS; only `xbox/wgi.rs` touches WGI. Off Windows the layer does nothing.
//!
//! #### Dependencies
//!
//! `gilrs`, `hidapi` and `windows` use caret ranges like the rest of the engine. `windows` stays on the 0.62 line that
//! `gilrs-core` uses, so Windows compiles one copy. On Linux the newest compatible releases compile two `nix` versions
//! (`hidapi` 2.6 uses 0.30, `gilrs-core` 0.6.8 uses 0.31); a lock file with `gilrs` 0.11.1 shares 0.30, and no caret
//! range can avoid it, so it lasts until `hidapi` moves to `nix` 0.31 or the evdev backend replaces `gilrs`.

mod gilrs_backend;
pub mod host;
mod sony;
mod storage;
mod types;
mod xbox;

pub use storage::*;
pub use types::*;
