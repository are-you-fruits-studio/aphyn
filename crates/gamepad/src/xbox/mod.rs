#[cfg(any(windows, test))]
mod vibration;
#[cfg(windows)]
mod wgi;

#[cfg(windows)]
pub(crate) use wgi::XboxBackend;

#[cfg(not(windows))]
pub(crate) struct XboxBackend {}

#[cfg(not(windows))]
impl XboxBackend {
    pub fn new() -> Self {
        Self {}
    }

    pub fn update(&mut self, _pads: &[(usize, u16, u16)]) {}

    pub fn apply(&mut self, _id: usize, _command: crate::GamepadCommand) -> bool {
        false
    }

    pub fn drives(&self, _id: usize) -> bool {
        false
    }

    pub fn release(&mut self) {}
}
