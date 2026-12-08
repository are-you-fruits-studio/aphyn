use serde::{Deserialize, Serialize};

use aphyn_utils::mem::{AllBitVariationsValid, AllBitsInit};

use crate::Vec4;

const fn parse_hex(ascii_char: u8) -> Option<u8> {
    Some(match ascii_char {
        b'0' => 0,
        b'1' => 1,
        b'2' => 2,
        b'3' => 3,
        b'4' => 4,
        b'5' => 5,
        b'6' => 6,
        b'7' => 7,
        b'8' => 8,
        b'9' => 9,
        b'a' | b'A' => 10,
        b'b' | b'B' => 11,
        b'c' | b'C' => 12,
        b'd' | b'D' => 13,
        b'e' | b'E' => 14,
        b'f' | b'F' => 15,
        _ => return None,
    })
}

pub const fn parse_color_rgb_u8(v: &str) -> Option<[u8; 3]> {
    const REQUIRED_BYTES_COUNT: usize = 6;

    let mut result = 0_u32;

    let mut bytes = v.as_bytes();

    if bytes.is_empty() {
        return None;
    }

    if bytes[0] == b'#' {
        bytes = bytes.split_at(1).1;
    }

    if bytes.len() < REQUIRED_BYTES_COUNT {
        return None;
    }

    let mut i = 0;
    while i < REQUIRED_BYTES_COUNT {
        let Some(byte) = parse_hex(bytes[i]) else {
            return None;
        };
        let byte = byte as u32;
        result <<= 4;
        result |= byte;
        i += 1;
    }

    let [_, r, g, b] = result.to_be_bytes();
    Some([r, g, b])
}

pub const fn parse_color_rgb_f32(v: &str) -> Option<[f32; 3]> {
    let Some(result_as_u8) = parse_color_rgb_u8(v) else {
        return None;
    };

    let mut result_as_f32 = [0.0_f32; 3];

    let mut i = 0;
    while i < 3 {
        result_as_f32[i] = result_as_u8[i] as f32 / 255.0;
        i += 1;
    }

    Some(result_as_f32)
}

pub const fn parse_color_rgba_u8(v: &str) -> Option<[u8; 4]> {
    const REQUIRED_BYTES_COUNT: usize = 8;
    let mut result = 0_u32;

    let mut bytes = v.as_bytes();

    if bytes.is_empty() {
        return None;
    }

    if bytes[0] == b'#' {
        bytes = bytes.split_at(1).1;
    }

    if bytes.len() < REQUIRED_BYTES_COUNT {
        return None;
    }

    let mut i = 0;
    while i < REQUIRED_BYTES_COUNT {
        let Some(byte) = parse_hex(bytes[i]) else {
            return None;
        };
        let byte = byte as u32;
        result <<= 4;
        result |= byte;
        i += 1;
    }

    Some(result.to_be_bytes())
}

pub const fn parse_color_rgba_f32(v: &str) -> Option<[f32; 4]> {
    let Some(result_as_u8) = parse_color_rgba_u8(v) else {
        return None;
    };

    let mut result_as_f32 = [0.0_f32; 4];

    let mut i = 0;
    while i < 4 {
        result_as_f32[i] = result_as_u8[i] as f32 / 255.0;
        i += 1;
    }

    Some(result_as_f32)
}

pub fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

// alpha stays as is: it is not gamma-encoded
pub fn parse_color_srgba_to_linear_f32(v: &str) -> Option<[f32; 4]> {
    let [r, g, b, a] = parse_color_rgba_f32(v)?;
    Some([srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b), a])
}

pub fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

unsafe impl AllBitVariationsValid for Color {}
unsafe impl AllBitsInit for Color {}

impl Default for Color {
    fn default() -> Self {
        Self::WHITE
    }
}

impl Color {
    pub const WHITE: Self = Self::new(1.0, 1.0, 1.0, 1.0);
    pub const BLACK: Self = Self::new(0.0, 0.0, 0.0, 1.0);
    pub const TRANSPARENT: Self = Self::new(0.0, 0.0, 0.0, 0.0);
    pub const RED: Self = Self::new(1.0, 0.0, 0.0, 1.0);
    pub const GREEN: Self = Self::new(0.0, 1.0, 0.0, 1.0);
    pub const BLUE: Self = Self::new(0.0, 0.0, 1.0, 1.0);

    #[inline]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self::new(r, g, b, 1.0)
    }

    #[inline]
    pub const fn splat(v: f32) -> Self {
        Self::new(v, v, v, v)
    }

    #[inline]
    pub const fn from_array([r, g, b, a]: [f32; 4]) -> Self {
        Self::new(r, g, b, a)
    }

    #[inline]
    pub const fn into_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    #[inline]
    pub const fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }

    pub fn from_srgb(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self::new(srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b), a)
    }

    pub fn to_srgb(self) -> [f32; 4] {
        [linear_to_srgb(self.r), linear_to_srgb(self.g), linear_to_srgb(self.b), self.a]
    }

    pub fn from_srgba_hex(hex: &str) -> Option<Self> {
        let digits = hex.trim();
        let digits = digits.strip_prefix('#').unwrap_or(digits);
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }

        let [r, g, b, a] = match digits.len() {
            6 => {
                let [r, g, b] = parse_color_rgb_f32(digits)?;
                [r, g, b, 1.0]
            }
            8 => parse_color_rgba_f32(digits)?,
            _ => return None,
        };
        Some(Self::from_srgb(r, g, b, a))
    }

    pub fn to_srgba_hex(self) -> String {
        let [r, g, b, a] = self.to_srgb().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }

    // hue, saturation and value of the sRGB-encoded color (channels clamped to 0..=1), hue in 0..1; alpha passes through
    pub fn to_hsv(self) -> [f32; 4] {
        let [r, g, b, a] = self.to_srgb();
        let [r, g, b] = [r, g, b].map(|v| v.clamp(0.0, 1.0));

        let max = r.max(g).max(b);
        let delta = max - r.min(g).min(b);

        let hue = if delta <= 0.0 {
            0.0
        } else if max == r {
            ((g - b) / delta).rem_euclid(6.0)
        } else if max == g {
            (b - r) / delta + 2.0
        } else {
            (r - g) / delta + 4.0
        };
        let saturation = if max <= 0.0 { 0.0 } else { delta / max };

        [hue / 6.0, saturation, max, a]
    }

    pub fn from_hsv([h, s, v, a]: [f32; 4]) -> Self {
        let channel = |n: f32| {
            let k = (n + h.rem_euclid(1.0) * 6.0) % 6.0;
            v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
        };
        Self::from_srgb(channel(5.0), channel(3.0), channel(1.0), a)
    }
}

impl From<Vec4<f32>> for Color {
    #[inline]
    fn from(v: Vec4<f32>) -> Self {
        Self::from_array(v.into_array())
    }
}

impl From<Color> for Vec4<f32> {
    #[inline]
    fn from(c: Color) -> Self {
        Vec4::from_array(c.into_array())
    }
}

impl From<[f32; 4]> for Color {
    #[inline]
    fn from(v: [f32; 4]) -> Self {
        Self::from_array(v)
    }
}

impl From<Color> for [f32; 4] {
    #[inline]
    fn from(c: Color) -> Self {
        c.into_array()
    }
}
