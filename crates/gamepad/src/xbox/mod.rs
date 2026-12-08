#[cfg(any(windows, test))]
mod vibration;
#[cfg(windows)]
mod wgi;

#[cfg(windows)]
pub(crate) use wgi::XboxBackend;

const MICROSOFT: u16 = 0x045e;
const XBOX_360_PRODUCTS: [u16; 7] = [0x028e, 0x028f, 0x0291, 0x02a0, 0x02a1, 0x02a9, 0x0719];

pub(crate) fn has_trigger_motors(vendor_id: u16, product_id: u16) -> bool {
    vendor_id == MICROSOFT && !XBOX_360_PRODUCTS.contains(&product_id)
}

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

#[cfg(test)]
mod tests {
    use super::has_trigger_motors;

    #[test]
    fn only_microsoft_pads_newer_than_the_xbox_360_have_trigger_motors() {
        assert!(has_trigger_motors(0x045e, 0x0b12), "Xbox Series");
        assert!(has_trigger_motors(0x045e, 0x02ea), "Xbox One S");
        assert!(!has_trigger_motors(0x045e, 0x028e), "Xbox 360 wired");
        assert!(!has_trigger_motors(0x045e, 0x0719), "Xbox 360 wireless receiver");
        assert!(!has_trigger_motors(0x0e6f, 0x02a8), "third-party pad");
    }
}
