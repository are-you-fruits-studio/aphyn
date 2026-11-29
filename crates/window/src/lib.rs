//! # aphyn_window
//!
//! Window state as world data: [`WindowResource`] with its [`WindowState`] and
//! [`FullscreenState`]. The crate has no `winit` dependency, so lower-level crates (e.g.
//! `aphyn_transform`) can read the window and render size without depending on `aphyn_app`.
//!
//! # How to use
//!
//! The window is created from an initial [`WindowState`] the app owns (starting from
//! [`WindowState::default`]: windowed 800x600, titled "aphyn app", resizable, no icon,
//! free visible cursor), which the game sets through `aphyn_app`'s `AppInitCtx` before the
//! window opens. `aphyn_app` then inserts [`WindowResource`] into the world.
//! [`state`](WindowResource::state) is the window state at the start of the frame; read it for
//! the current window size:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn log_window_size(window: Res<WindowResource>) {
//!     let [width, height] = window.state().size;
//!     println!("{width}x{height}");
//! }
//! ```
//!
//! To change the window, request it with [`set_fullscreen`](WindowResource::set_fullscreen),
//! [`set_size`](WindowResource::set_size), [`set_title`](WindowResource::set_title),
//! [`set_resizable`](WindowResource::set_resizable), [`set_icon`](WindowResource::set_icon)
//! (a [`WindowIcon`] of RGBA8 pixels, `None` for the platform default),
//! [`set_cursor_grab`](WindowResource::set_cursor_grab) (a [`CursorGrabState`]) or
//! [`set_cursor_visible`](WindowResource::set_cursor_visible) or
//! [`set_vsync`](WindowResource::set_vsync) (on by default; off picks an immediate or mailbox present
//! mode when the platform has one, else stays on); the request is applied to the real window at the end of the frame and shows up in
//! [`state`](WindowResource::state) from the next frame on. A cursor grab mode the platform does
//! not support is dropped, so the state keeps the previous mode:
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn go_borderless(mut window: ResMut<WindowResource>) {
//!     window.set_fullscreen(FullscreenState::Borderless);
//! }
//! ```
//!
//! #### Render resolution
//!
//! The frame is rendered into its own target texture and copied onto the window afterwards, so the
//! two can differ in size. [`WindowState::resolution`] picks the target size:
//! [`RenderResolution::Native`] (default) follows the window, [`RenderResolution::Custom`] is a
//! fixed size in pixels (each side at least 1). The target is letterboxed onto the window (aspect
//! kept, centered, black bars) and sampled with linear filtering when
//! [`WindowState::should_interpolate`] is set, nearest otherwise (default). Set both in the initial
//! state or request them with [`set_resolution`](WindowResource::set_resolution) and
//! [`set_should_interpolate`](WindowResource::set_should_interpolate):
//!
//! ```ignore
//! use aphyn::*;
//!
//! fn setup(ctx: AppInitCtx) {
//!     ctx.window.resolution = RenderResolution::Custom([320, 180]);
//! }
//! ```
//!
//! The render resolution is the game's screen space: [`WindowState::render_size`] (the custom size,
//! or the window size for `Native`) is what UI layout uses, and `aphyn_app` reports the mouse position
//! in its pixels, so a cursor over a letterbox bar lies outside `0..render_size`.
//! [`WindowState::size`] stays the real window size. [`letterbox`] computes where a target of a given
//! size lands inside a container (offset and size in container pixels).
//!
//! # How to maintain
//!
//! The types here are plain `#[repr(C)]` data. Everything touching the real window
//! (reading a [`WindowState`] from it, applying [`WindowChangeRequests`]) lives in
//! `aphyn_app`, which owns `winit`; see its "Window state and change requests" section.
//! `resolution` and `should_interpolate` are no window properties: `aphyn_app` reads them from the
//! state when it sizes and presents its render target, and hosts that simulate a window (the
//! editor's game view) set them directly. `RenderResolution::resolve` turns a resolution into a size
//! given the native one, so every consumer clamps custom sizes the same way.
//! [`state_mut`](WindowResource::state_mut) is an associated function rather than a method so
//! game systems reach for the `set_*` requests instead; it is meant for the frame-start sync in
//! `aphyn_app` and for hosts that simulate a window (the editor's scene view). The state is
//! updated in place there, never cloned, because it can hold icon pixel data.

use aphyn_ecs::Resource;
use aphyn_ffi::{FfiOption, FfiString, FfiVec};

#[repr(C)]
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum FullscreenState {
    Windowed,
    WindowedMaximized,
    Borderless,
    Exclusive,
}

#[repr(C)]
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum CursorGrabState {
    None,
    Confined,
    Locked,
}

#[repr(C)]
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum RenderResolution {
    #[default]
    Native,
    Custom([usize; 2]),
}

#[repr(C)]
#[derive(Clone)]
pub struct WindowState {
    pub fullscreen: FullscreenState,
    pub size: [u32; 2],
    pub title: FfiString,
    pub is_resizable: bool,
    pub icon: FfiOption<WindowIcon>,
    pub cursor_grab: CursorGrabState,
    pub is_cursor_visible: bool,
    pub is_vsync: bool,
    pub resolution: RenderResolution,
    pub should_interpolate: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            fullscreen: FullscreenState::Windowed,
            size: [800, 600],
            title: "aphyn app".into(),
            is_resizable: true,
            icon: FfiOption::None,
            cursor_grab: CursorGrabState::None,
            is_cursor_visible: true,
            is_vsync: true,
            resolution: RenderResolution::Native,
            should_interpolate: false,
        }
    }
}

impl WindowState {
    pub fn apply_changes(this: &mut Self, changes: WindowChangeRequests) {
        if let Some(fullscreen) = changes.fullscreen.into_option() {
            this.fullscreen = fullscreen;
        }
        if let Some(size) = changes.size.into_option() {
            this.size = size;
        }
        if let Some(title) = changes.title.into_option() {
            this.title = title;
        }
        if let Some(resizable) = changes.is_resizable.into_option() {
            this.is_resizable = resizable;
        }
        if let Some(icon) = changes.icon.into_option() {
            this.icon = icon;
        }
        if let Some(cursor_grab) = changes.cursor_grab.into_option() {
            this.cursor_grab = cursor_grab;
        }
        if let Some(cursor_visible) = changes.is_cursor_visible.into_option() {
            this.is_cursor_visible = cursor_visible;
        }
        if let Some(vsync) = changes.is_vsync.into_option() {
            this.is_vsync = vsync;
        }
        if let Some(resolution) = changes.resolution.into_option() {
            this.resolution = resolution;
        }
        if let Some(should_interpolate) = changes.should_interpolate.into_option() {
            this.should_interpolate = should_interpolate;
        }
    }

    pub fn render_size(&self) -> [u32; 2] {
        self.resolution.resolve(self.size)
    }
}

impl RenderResolution {
    pub fn resolve(self, native_size: [u32; 2]) -> [u32; 2] {
        match self {
            RenderResolution::Native => native_size,
            RenderResolution::Custom(size) => size.map(|v| v.clamp(1, u32::MAX as usize) as u32),
        }
    }
}

pub fn letterbox(content: [u32; 2], container: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    let [width, height] = content.map(|v| v.max(1) as f32);
    let scale = (container[0] / width).min(container[1] / height).max(0.0);
    let size = [width * scale, height * scale];
    let offset = [(container[0] - size[0]) * 0.5, (container[1] - size[1]) * 0.5];
    (offset, size)
}

#[repr(C)]
#[derive(Clone, PartialEq)]
pub struct WindowIcon {
    pub rgba: FfiVec<u8>,
    pub size: [u32; 2],
}

#[repr(C)]
#[derive(Default)]
pub struct WindowChangeRequests {
    pub fullscreen: FfiOption<FullscreenState>,
    pub size: FfiOption<[u32; 2]>,
    pub title: FfiOption<FfiString>,
    pub is_resizable: FfiOption<bool>,
    pub icon: FfiOption<FfiOption<WindowIcon>>,
    pub cursor_grab: FfiOption<CursorGrabState>,
    pub is_cursor_visible: FfiOption<bool>,
    pub is_vsync: FfiOption<bool>,
    pub resolution: FfiOption<RenderResolution>,
    pub should_interpolate: FfiOption<bool>,
}

#[repr(C)]
#[derive(Resource)]
pub struct WindowResource {
    state: WindowState,
    change_requests: WindowChangeRequests,
}

impl WindowResource {
    pub fn new(state: WindowState) -> Self {
        Self {
            state,
            change_requests: WindowChangeRequests::default(),
        }
    }

    pub fn state(&self) -> &WindowState {
        &self.state
    }
    pub fn state_mut(this: &mut Self) -> &mut WindowState {
        &mut this.state
    }
    pub fn take_changes(this: &mut Self) -> WindowChangeRequests {
        std::mem::take(&mut this.change_requests)
    }
    pub fn changes(this: &Self) -> &WindowChangeRequests {
        &this.change_requests
    }
    pub fn state_and_changes_mut(this: &mut Self) -> (&WindowState, &mut WindowChangeRequests) {
        (&this.state, &mut this.change_requests)
    }

    pub fn set_fullscreen(&mut self, fullscreen: FullscreenState) {
        self.change_requests.fullscreen = fullscreen.into();
    }
    pub fn set_size(&mut self, size: [u32; 2]) {
        self.change_requests.size = size.into();
    }
    pub fn set_title(&mut self, title: FfiString) {
        self.change_requests.title = title.into();
    }
    pub fn set_resizable(&mut self, resizable: bool) {
        self.change_requests.is_resizable = resizable.into();
    }
    pub fn set_icon(&mut self, icon: Option<WindowIcon>) {
        self.change_requests.icon = FfiOption::Some(icon.into());
    }
    pub fn set_cursor_grab(&mut self, cursor_grab: CursorGrabState) {
        self.change_requests.cursor_grab = cursor_grab.into();
    }
    pub fn set_cursor_visible(&mut self, cursor_visible: bool) {
        self.change_requests.is_cursor_visible = cursor_visible.into();
    }
    pub fn set_vsync(&mut self, is_vsync: bool) {
        self.change_requests.is_vsync = is_vsync.into();
    }
    pub fn set_resolution(&mut self, resolution: RenderResolution) {
        self.change_requests.resolution = resolution.into();
    }
    pub fn set_should_interpolate(&mut self, should_interpolate: bool) {
        self.change_requests.should_interpolate = should_interpolate.into();
    }
}
