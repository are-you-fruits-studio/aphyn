use aphyn_ecs::Resource;
use aphyn_ffi::FfiIndexMap;
use aphyn_ffi::FfiIndexSet;

pub use aphyn_gamepad::GamepadAxis;
pub use aphyn_gamepad::GamepadButton;
pub use aphyn_gamepad::GamepadInputStorage;
pub use winit::event::MouseButton;
pub use winit::keyboard::KeyCode;

#[repr(C)]
#[derive(Resource, Clone, Default)]
pub struct InputResource {
    pub keyboard: KeyboardInputStorage,
    pub mouse: MouseInputStorage,
    pub gamepads: FfiIndexMap<usize, GamepadInputStorage>,
}

impl InputResource {
    pub fn clear_frame(&mut self) {
        self.keyboard.clear_frame();
        self.mouse.clear_frame();
        self.gamepads.values_mut().for_each(|g| g.clear_frame());
    }
}

//

#[repr(C)]
#[derive(Clone, Default)]
pub struct KeyboardInputStorage {
    pressed: FfiIndexSet<KeyCode>,
    frame_pressed: FfiIndexSet<KeyCode>,
    frame_released: FfiIndexSet<KeyCode>,
}

impl KeyboardInputStorage {
    pub fn is_pressed(&self, k: KeyCode) -> bool {
        self.pressed.contains(&k)
    }

    pub fn is_just_pressed(&self, k: KeyCode) -> bool {
        self.frame_pressed.contains(&k)
    }

    pub fn is_just_released(&self, k: KeyCode) -> bool {
        self.frame_released.contains(&k)
    }

    pub fn press(&mut self, k: KeyCode) {
        self.pressed.insert(k);
        self.frame_pressed.insert(k);
    }

    pub fn release(&mut self, k: KeyCode) {
        self.pressed.remove_swap(&k);
        self.frame_released.insert(k);
    }

    pub fn clear(&mut self) {
        self.pressed.clear();
        self.frame_pressed.clear();
        self.frame_released.clear();
    }

    pub fn clear_frame(&mut self) {
        self.frame_pressed.clear();
        self.frame_released.clear();
    }
}

//

#[repr(C)]
#[derive(Clone, Default)]
pub struct MouseInputStorage {
    pressed: FfiIndexSet<MouseButton>,
    frame_pressed: FfiIndexSet<MouseButton>,
    frame_released: FfiIndexSet<MouseButton>,
    pub position: [f64; 2],
    pub motion_delta: [f64; 2],
    pub scroll_delta_lines: [f32; 2],
    pub scroll_delta_pixels: [f64; 2],
}

impl MouseInputStorage {
    pub fn is_pressed(&self, k: MouseButton) -> bool {
        self.pressed.contains(&k)
    }

    pub fn is_just_pressed(&self, k: MouseButton) -> bool {
        self.frame_pressed.contains(&k)
    }

    pub fn is_just_released(&self, k: MouseButton) -> bool {
        self.frame_released.contains(&k)
    }

    pub fn press(&mut self, k: MouseButton) {
        self.pressed.insert(k);
        self.frame_pressed.insert(k);
    }

    pub fn release(&mut self, k: MouseButton) {
        self.pressed.remove_swap(&k);
        self.frame_released.insert(k);
    }

    pub fn clear(&mut self) {
        self.pressed.clear();
        self.clear_frame();
    }

    pub fn clear_frame(&mut self) {
        self.frame_pressed.clear();
        self.frame_released.clear();
        self.motion_delta = [0.0; 2];
        self.scroll_delta_lines = [0.0; 2];
        self.scroll_delta_pixels = [0.0; 2];
    }
}
