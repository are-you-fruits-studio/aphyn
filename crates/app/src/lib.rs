//! # aphyn_app
//!
//! The runtime entry point of aphyn: it opens a window, drives the per-frame
//! loop, and feeds keyboard, mouse, and gamepad input into the ECS world.
//!
//! # How to use
//!
//! #### Creating and running an app
//!
//! [`App`] holds the engine's world as sibling parts: the world data builder
//! ([`data_mut`](App::data_mut), built into the world data when the app runs), the systems builder ([`behavior_mut`](App::behavior_mut)), and the
//! render feature registry ([`render_mut`](App::render_mut)). Seed entities and register systems on them,
//! then call [`run`](App::run) to open the window and start the frame loop. `run` blocks until the
//! window closes. When several parts are needed at once (module registration functions take all
//! three), borrow them together through [`init_ctx_mut`](App::init_ctx_mut).
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn main() {
//!     let mut app = App::new();
//!
//!     // Pull in the engine's default subsystems (collision, transform, rendering, ...).
//!     add_default_modules_to(app.init_ctx_mut().feature_ctx());
//!
//!     app.behavior_mut()
//!         .as_mut()
//!         .get_mut(Schedule::Update)
//!         .insert_system(move_player);
//!
//!     app.run();
//! }
//!
//! fn move_player(input: Res<InputResource>) {
//!     if input.keyboard.is_pressed(KeyCode::KeyW) {
//!         // advance the player
//!     }
//! }
//! ```
//!
//! #### Configuring the window before it opens
//!
//! [`App`] holds the initial [`WindowState`](aphyn_window::WindowState) (its `Default`: windowed
//! 800x600, titled "aphyn app"). [`init_ctx_mut`](App::init_ctx_mut) returns an
//! [`AppInitCtx`] borrowing the world data, the systems builder, the render feature registry and that
//! state; whatever the state holds when
//! [`run`](App::run) creates the window is used as the window's creation attributes. The same ctx
//! is what `launch_app_statically` and a game library's `aphyn_entry_point!` setup receive.
//!
//! ```ignore
//! use aphyn::*;
//!
//! let mut app = App::new();
//! let ctx = app.init_ctx_mut();
//! ctx.window.title = "My game".into();
//! ctx.window.fullscreen = FullscreenState::WindowedMaximized;
//! app.run();
//! ```
//!
//! #### Choosing whether systems run on a thread pool
//!
//! [`AppInitCtx::threading`] picks how the app's schedules run. With the default
//! [`ThreadingMode::ThreadPool`], [`run`](App::run) creates a [`ThreadPool`](aphyn_ecs::ThreadPool)
//! (default thread counts), runs independent systems in parallel and hands systems a
//! [`ThreadPoolAccess`](aphyn_ecs::ThreadPoolAccess) backed by it. With
//! [`ThreadingMode::SingleThreaded`] no pool or worker thread is created: every pass runs on the
//! event-loop thread, and the access systems receive executes parallel calls and background jobs
//! inline, blocking the caller.
//!
//! ```ignore
//! use aphyn::*;
//!
//! let mut app = App::new();
//! *app.init_ctx_mut().threading = ThreadingMode::SingleThreaded;
//! app.run();
//! ```
//!
//! #### Registering render features
//!
//! [`App`] owns the `RenderFeatureRegistry` (from `aphyn_render_features`) that renders every frame.
//! Add render features to it through [`render_mut`](App::render_mut), or through
//! [`AppInitCtx::render`] in `launch_app_statically` and an `aphyn_entry_point!` setup. Materials are
//! data (shader and material template assets), drawn by the engine's material feature:
//!
//! ```ignore
//! use aphyn::*;
//!
//! let mut app = App::new();
//! add_default_modules_to(app.init_ctx_mut().feature_ctx());
//! app.render_mut().add_feature("vignette", VignetteFeature::default());
//! app.run();
//!
//! fn setup(ctx: AppInitCtx) {
//!     ctx.render.add_feature("vignette", VignetteFeature::default());
//! }
//! ```
//!
//! #### Registering serializers and reflectors
//!
//! Serializers and reflectors are registered only during init, in the `SerializersResourceBuilder` and
//! `ReflectionRegistryResourceBuilder` that [`App::new`] inserts into the immutable resources of the
//! world data builder ([`AppInitCtx::data`]). Every registration passes [`AppInitCtx::types`], the
//! world's types cache, so ids are resolved right away. When [`run`](App::run) starts, it builds the
//! world data, which builds both into the immutable `SerializersResource` and `ReflectionRegistryResource`
//! that systems (`ImmRes`) and render features read. A [`FeatureInitCtx`] (from
//! [`AppInitCtx::feature_ctx`]) bundles the world data builder, its types cache, the systems builder
//! and the render feature registry for feature registration functions such as `add_default_modules_to`:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn setup(mut ctx: AppInitCtx) {
//!     add_health_feature(ctx.feature_ctx());
//! }
//!
//! fn add_health_feature(mut ctx: FeatureInitCtx) {
//!     let mut imm = ctx.data.immutable_resources();
//!     let serializers = imm.get_mut::<SerializersResourceBuilder>().unwrap();
//!     serializers.register(ctx.types, "my_game::Health", StandardSerializer::<Health>::default());
//!     imm.get_mut::<ReflectionRegistryResourceBuilder>().unwrap().register::<Health>(ctx.types);
//! }
//! ```
//!
//! #### Reading keyboard, mouse, and gamepad input
//!
//! [`InputResource`] is inserted into the world before the [`Start`](aphyn_ecs::Schedule::Start) pass and
//! refreshed every frame. Read it in a system with `Res<InputResource>`. Each device
//! distinguishes a held state (`is_pressed`) from edge states that are true for a single frame
//! (`is_just_pressed`, `is_just_released`). A gamepad's `press` records an edge only when the button
//! was not held, unlike the keyboard's, which records one on every call:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn fire(input: Res<InputResource>) {
//!     // Held this frame.
//!     let strafing = input.keyboard.is_pressed(KeyCode::KeyA);
//!
//!     // True only on the frame the button went down.
//!     if input.mouse.is_just_pressed(MouseButton::Left) {
//!         // shoot once
//!     }
//!
//!     // Cursor position in render-resolution pixels (physical window pixels with the native
//!     // resolution); see `WindowState::resolution`.
//!     let [x, y] = input.mouse.position;
//!
//!     // Raw mouse motion accumulated since the last frame, without OS acceleration, in device units
//!     // (roughly pixels). Unlike `position` it keeps changing while the cursor is locked, confined or
//!     // at the screen edge, so use it for mouse-look and `position` for pointing.
//!     let [look_x, look_y] = input.mouse.motion_delta;
//!
//!     // Wheel scroll accumulated since the last frame; positive `y` scrolls up / away from the user.
//!     // Notched wheels report lines, touchpads report physical pixels, so read both.
//!     let [_, wheel_lines] = input.mouse.scroll_delta_lines;
//!     let [_, wheel_pixels] = input.mouse.scroll_delta_pixels;
//!
//!     // Gamepads are keyed by id; an analog stick reads back as an axis value and an analog trigger as a
//!     // button value 0..1 (`aphyn_gamepad` describes the rest: info, motion, touchpad, rumble, light).
//!     if let Some(pad) = input.gamepads.values().next() {
//!         let throttle = pad.read_axis(GamepadAxis::LeftStickY);
//!         let jumping = pad.is_just_pressed(GamepadButton::South);
//!         let brake = pad.read_button_value(GamepadButton::LeftTrigger2);
//!         let _ = (throttle, jumping, brake);
//!     }
//!
//!     let _ = (strafing, x, y, look_x, look_y, wheel_lines, wheel_pixels);
//! }
//! ```
//!
//! #### Time and fixed updates
//!
//! The frame clock is [`TimeResource`](aphyn_time::TimeResource) from `aphyn_time`; its crate docs describe the fields,
//! `time_scale`, fixed steps and `fixed_step_alpha`. The app inserts it before the `Start` pass and advances it outside
//! the ECS once per frame.
//!
//! [`run_frame_schedules`] performs one frame (advance time, the due `FixedUpdate` passes, then
//! `Update`); the app and the editor's simulated world both use it so their order stays identical.
//! It takes the [`ThreadPoolAccess`](aphyn_ecs::ThreadPoolAccess) the passes run on: [`App`] passes
//! the one its [`ThreadingMode`] selected. The editor itself runs single-threaded; its simulated
//! world runs on a separate pool the editor creates on first need and keeps across world rebuilds,
//! used only when the game library's setup leaves `ctx.threading` at
//! [`ThreadingMode::ThreadPool`]. Its last argument, an optional
//! [`ProfileRecorder`](aphyn_ecs::ProfileRecorder), is forwarded to every pass: [`App`] always passes
//! `None`, the editor passes its Profiler window's recorder while playing.
//!
//! #### Reacting to typed text
//!
//! The text a key press produces (as resolved by the platform's keyboard layout) is emitted as
//! a [`TextInputEvent`]. Read it with `Evt<TextInputEvent>` — useful for text fields, where raw
//! key codes are not enough. Key repeats (the OS auto-repeat of a held key) are delivered too;
//! IME composition is not:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn type_into_field(text_input: Evt<TextInputEvent>) {
//!     for TextInputEvent(text) in text_input.iter() {
//!         // `text` is the typed string; "\u{8}" is backspace.
//!         let _ = text;
//!     }
//! }
//! ```
//!
//! Text editing usually also needs keys that produce no text (arrows, Home, End) and needs them
//! to repeat while held. Every key press and every repeat emits a [`KeyPressedEvent`] carrying the
//! physical key (`None` if the platform could not identify it), the text it produced (empty if
//! none) and whether it is a repeat. These events keep their arrival order, so a field editor can
//! handle typing and navigation from this single stream:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn edit_field(key_pressed: Evt<KeyPressedEvent>) {
//!     for evt in key_pressed.iter() {
//!         match evt.key.as_ref() {
//!             Some(KeyCode::ArrowLeft) => { /* move the caret, also on repeats */ }
//!             _ => { /* insert `evt.text` */ }
//!         }
//!     }
//! }
//! ```
//!
//! #### Reacting to window focus
//!
//! When the window gains or loses focus, a [`WindowFocusChangedEvent`] is emitted, holding
//! whether the window is now focused. It is delivered in the next frame:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn on_focus_changed(focus_changed: Evt<WindowFocusChangedEvent>) {
//!     if focus_changed.iter().any(|WindowFocusChangedEvent(is_focused)| *is_focused) {
//!         // the window has just regained focus
//!     }
//! }
//! ```
//!
//! #### Switching fullscreen mode
//!
//! [`WindowResource`](aphyn_window::WindowResource) (from `aphyn_window`) holds the window's
//! state and pending change requests. Request a change in a system with
//! [`set_fullscreen`](aphyn_window::WindowResource::set_fullscreen) (or `set_size` / `set_title`);
//! it is applied to the real window at the end of the frame:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn go_borderless(mut window: ResMut<WindowResource>) {
//!     window.set_fullscreen(FullscreenState::Borderless);
//! }
//! ```
//!
//! # How to maintain
//!
//! #### The event loop
//!
//! [`App::run`] hands the world data, the systems builder, the initial window state and the
//! render feature registry to an internal `EventLoopHandler` and runs it under `winit` with
//! `ControlFlow::Poll`, so the loop keeps ticking even without OS events. The handler is a
//! three-state machine: it starts holding the [`WorldData`](aphyn_ecs::WorldData), the unbuilt
//! [`WorldBehaviorBuilder`](aphyn_ecs::WorldBehaviorBuilder) and the `WindowState`, moves through a
//! transient `Starting` state on the first `resumed` callback, and then stays in a `Polling` state
//! owning the data, the built [`WorldBehavior`](aphyn_ecs::WorldBehavior), the window, and the
//! gamepad host ([`GamepadHost`](aphyn_gamepad::host::GamepadHost); only `aphyn_app` creates one),
//! which frees the pads' effects when it is dropped with the handler after the event loop returns.
//!
//! On the first `resumed` the handler creates the window from the window state
//! (`window_attributes_from_state`: title, inner size, resizable, icon, maximized and fullscreen;
//! exclusive fullscreen uses the primary monitor's first video mode, else borderless), applies
//! cursor grab and visibility to the created window (no creation attributes exist for them),
//! re-reads fullscreen mode and size from it, builds the renderer's `RenderApiResource`, inserts
//! [`InputResource`], [`TimeResource`](aphyn_time::TimeResource) and [`WindowResource`](aphyn_window::WindowResource) into the world,
//! builds the behavior, runs the [`Schedule::Start`](aphyn_ecs::Schedule) pass once, applies the
//! window state it requested, and creates the gamepad host. A backend that fails to start is
//! logged and leaves its gamepads out rather than aborting.
//!
//! #### The frame
//!
//! Each `RedrawRequested` is one frame. Before the world runs, the window state is read back from
//! the real window, and the gamepad host updates [`InputResource`]`::gamepads`: it adds and removes
//! pads, writes their buttons, axes, motion and touches into the matching [`GamepadInputStorage`], and sends the
//! commands games queued on them in the previous frame. Then [`run_frame_schedules`] advances [`TimeResource`](aphyn_time::TimeResource) by the real time
//! since the previous redraw (measured by the handler's `last_frame` instant) and runs the due
//! `FixedUpdate` passes and one `Update` pass. Fixed catch-up steps are not clamped yet, so a very long
//! frame runs many fixed steps. Then the render core system runs, after which the handler clears the frame's events, calls
//! `clear_frame` on the input storages, reconciles the window state, and requests the next
//! redraw. Mouse (buttons, wheel), keyboard, and resize events arrive as their own
//! `winit` callbacks and write directly into the resources between frames. The cursor is the
//! exception: the handler keeps its raw window position and, at frame start after the window state
//! is read back, maps it into render-target pixels through the same letterbox the presentation uses,
//! so a resolution change takes effect on the cursor in the frame it becomes visible. Raw mouse motion arrives
//! as a `winit` device event rather than a window event; with `winit`'s default
//! `DeviceEvents::WhenFocused` it is only delivered while the window is focused.
//!
//! #### Rendering
//!
//! The handler owns the frame's color target outside the world: an `Rgba16Float` texture
//! (`RENDER_TARGET_FORMAT` from `aphyn_render`) sized by the window state's `resolution` resolved
//! against the surface size (`RenderApiResource::size`, not `WindowState::size`, so a `Native` target
//! always matches the surface), plus the `aphyn_render_core` shader and sampler that copy it onto the
//! surface (`assets/copy_texture.wgsl`, `REPLACE` blend, linear sampling with `should_interpolate`,
//! else nearest). The target is rebuilt whenever its size or that flag changes. The copy clears the
//! surface to black and draws through a viewport from `aphyn_window::letterbox`, which is a no-op
//! for the native resolution. Each frame
//! the render core system (without clearing the target, which the frame draws over) takes the first entity with a `GlobalTransform` and
//! a `CameraComponent`, and calls `RenderFeatureRegistry::render_view` on the app's registry with the
//! world data, a `CurrentRenderingResource` describing that camera and the target, and the same
//! `ThreadPoolAccess` the frame's schedules ran on.
//! `render_view` inserts the resource, collects and runs the passes of every registered render
//! feature, and removes the resource again. Further cameras are ignored for now, and
//! with no camera nothing is rendered. Finally the target is copied onto the surface with one
//! `RenderApiNew::draw_to_surface` call, which acquires, draws and presents; if the surface
//! texture cannot be acquired the presentation is skipped for that frame.
//!
//! The `RenderFeatureRegistry` lives in [`App`] beside the world data and the systems, at the same
//! distance from the data as the systems, and is moved into the event loop handler with them; a
//! game library's setup reaches all three through `AppInitCtxFfi` (see Init ctx).
//!
//! #### Frame-scoped input
//!
//! Each input storage keeps a persistent `pressed` set plus `frame_pressed` / `frame_released`
//! sets. `press`/`release` update both; `clear_frame` (called once per frame after `Update`)
//! empties only the two frame sets, which is what makes `is_just_pressed` / `is_just_released`
//! true for exactly one frame while `is_pressed` stays sticky. The mouse storage's `clear_frame`
//! also zeroes `motion_delta` and `scroll_delta_lines` / `scroll_delta_pixels`, which the motion
//! and wheel handlers accumulate into (`+=`) so several events between two frames add up. Every
//! `FixedUpdate` pass of a frame sees the same whole-frame deltas. Repeated key events emit a
//! [`TextInputEvent`] (when they carry text) and a [`KeyPressedEvent`] with `is_repeat` set, but
//! never reach the keyboard storage, so a held key does not re-trigger `is_just_pressed`.
//! [`GamepadInputStorage`]'s `press` differs from the keyboard's and the mouse's: it records an edge
//! only when the button was not already held, because the gamepad host writes every pad's full
//! button state each frame (`GamepadInputStorage::write_pressed`) rather than one event per change.
//!
//! #### Window state and change requests
//!
//! [`WindowResource`](aphyn_window::WindowResource) holds a [`WindowState`](aphyn_window::WindowState)
//! and [`WindowChangeRequests`](aphyn_window::WindowChangeRequests) (one optional value per field).
//! Systems only add requests; after the `Update` pass (and once after the `Start` pass)
//! `window_state_apply_changes` applies each request that differs from the current state to the
//! real window, which keeps redundant OS calls out of the steady state. The requests stay in the
//! resource until the next frame start, where they are taken and moved into the state in place
//! (through `WindowResource::state_mut`, so icon pixels are never cloned per frame), and then
//! fullscreen mode and size are re-read from the real window (`window_state_refresh_from_window`)
//! so the state reflects user resizes and requests the OS did not honor. The title, the
//! resizable flag, the icon, and cursor grab and visibility are never read back from the window
//! (`winit` cannot read the title on x11, Wayland, iOS, Android and Web, resizable on x11, iOS,
//! Android and Web, and the icon and cursor state nowhere), so they start as the initial window
//! state the window was created from and are afterwards kept from the last request. An icon whose
//! pixel buffer does not match its size is logged and falls back to the platform default. A grab
//! mode the platform rejects (`Locked` on Windows and x11, `Confined` on macOS, ...) is reset to
//! `CursorGrabState::None` at creation and removed from the requests in
//! `window_state_apply_changes` later, so the state keeps the previous mode. Exclusive fullscreen
//! uses the current monitor's first video mode and falls back to borderless when there is none.
//! Vsync is no window property: it is applied to the render surface (`RenderApi::set_vsync`), from the
//! initial state right after the surface is created and from a differing request in
//! `core_system_update_window`, and like the title it is never read back.
//!
//! #### Init ctx
//!
//! [`AppInitCtx`] lives here rather than in `aphyn_ecs` because it carries a
//! `aphyn_window::WindowState`, and `aphyn_window` depends on `aphyn_ecs`. [`AppInitCtxFfi`] is
//! its `#[repr(C)]` form for the dynamic-library boundary: raw pointers to the type registry, the
//! world data builder (`data_mut`, a `WorldDataBuilderUnsafeFfi`), the systems builder (`behavior_mut`),
//! the window state, the render registry (`render_mut`) and the `#[repr(C)]` [`ThreadingMode`]
//! (`threading_mut`). [`App`] only stores that mode during init and creates the pool (or none) in
//! `run`, so a single-threaded app never spawns worker threads. [`App`] owns the world data builder
//! (with both registry builders in its immutable resources) and builds it at the start of `run`; this
//! is the only point where the immutable resources freeze (the editor does the same for its simulated
//! worlds). Engine subsystem crates cannot take an `AppInitCtx` or a [`FeatureInitCtx`] (this crate
//! depends on them), so their registration functions take the data builder, behavior and render
//! feature registry as separate parameters; `aphyn_modules` and the editor
//! sit above this crate and take a [`FeatureInitCtx`].
//! `AppInitCtx::into_ffi` packs them on the host side and `AppInitCtxFfi::init_app` unpacks them
//! inside the game library (called by the `aphyn_entry_point!` expansion). `AppInitCtx::types` does not cross
//! the boundary as a cache: `init_app` builds a library-side `TypesRegistryCache` over the shared
//! `types_ref` registry, so `TypeId` lookups stay per binary while ids match on both sides. The pointers are only
//! valid while the ctx's borrows are, and the layout must match on both sides of the boundary
//! (change `AppInitCtxFfi` and the `aphyn_entry_point!` expansion in lockstep). The registry must
//! be dropped before a game library that registered features into it is unloaded; `App::run`
//! drops it on return, before the launcher closes the library.

mod app;
mod event_loop_handler;
mod init_ctx;
mod input_resource;
mod render_target;
mod time_resource;
mod window_events;
mod window_resources;

pub use app::*;
pub use init_ctx::*;
pub use input_resource::*;
pub use time_resource::*;
pub use window_events::*;
