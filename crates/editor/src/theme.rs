use std::sync::LazyLock;

use aphyn::*;

pub const MENUBAR_H: f32 = 26.0;
pub const TOOLBAR_H: f32 = 32.0;
pub const FOOTER_H: f32 = 26.0;
pub const PANEL_HEADER_H: f32 = 26.0;
pub const GRIP_H: f32 = 12.0;
pub const ROW_H: f32 = 22.0;
pub const CONTROL_H: f32 = 24.0;
pub const CONTROL_H_SM: f32 = 20.0;
pub const INDENT: f32 = 14.0;
pub const FONT: f32 = 12.0;
pub const FONT_MONO: f32 = 11.0;
pub const FOLDOUT_ARROW_FONT: f32 = 16.0;
pub const PAD_X: f32 = 8.0;
pub const SCROLLBAR_W: f32 = 6.0;
pub const SCROLLBAR_HANDLE_W: f32 = 4.0;
pub const BORDER: f32 = 1.0;

pub static PAL: LazyLock<Palette> = LazyLock::new(Palette::dark);

pub fn srgb(hex: &str) -> Color {
    Color::from_srgba_hex(hex).unwrap()
}

// the opaque UI template discards fragments below the alpha threshold, so translucent design tokens are pre-blended;
// in sRGB, as the design tool (a browser) composites them
pub fn blend(top: Color, bottom: Color, alpha: f32) -> Color {
    let channel = |t: f32, b: f32| {
        let (t, b) = (linear_to_srgb(t), linear_to_srgb(b));
        srgb_to_linear(b + (t - b) * alpha)
    };
    Color::rgb(channel(top.r, bottom.r), channel(top.g, bottom.g), channel(top.b, bottom.b))
}

pub struct Palette {
    pub night_950: Color,
    pub night_600: Color,
    pub night_500: Color,
    pub night_300: Color,

    pub bg_app: Color,
    pub bg_sunken: Color,
    pub bg_viewport: Color,

    pub surface_panel: Color,
    pub surface_raised: Color,
    pub surface_overlay: Color,
    pub surface_input: Color,
    pub surface_hover: Color,
    pub surface_selected: Color,

    pub border_subtle: Color,
    pub border_default: Color,
    pub border_strong: Color,
    pub border_focus: Color,

    pub text_1: Color,
    pub text_2: Color,
    pub text_3: Color,
    pub text_disabled: Color,
    pub text_on_accent: Color,

    pub accent: Color,
    pub accent_hover: Color,
    pub accent_fg: Color,
    pub highlight: Color,
    pub danger: Color,
    pub danger_soft_on_hover: Color,
    pub warning: Color,
    pub warning_soft_on_panel: Color,

    pub axis_x: Color,
    pub axis_y: Color,
    pub axis_z: Color,

    pub bilberry_500: Color,
    pub bloom_400: Color,
    pub bloom_600: Color,
    pub juice_300: Color,
    pub resin_300: Color,
    pub leaf_200: Color,
    pub leaf_400: Color,

    pub transparent: Color,
}

impl Palette {
    fn dark() -> Self {
        let night_1000 = srgb("#0B0A10ff");
        let night_950 = srgb("#0E0D14ff");
        let night_900 = srgb("#14131Cff");
        let night_850 = srgb("#191822ff");
        let night_800 = srgb("#1F1E2Aff");
        let night_750 = srgb("#262533ff");
        let night_700 = srgb("#2E2D3Dff");
        let night_600 = srgb("#3A394Cff");
        let night_500 = srgb("#535268ff");
        let night_400 = srgb("#75748Cff");
        let night_300 = srgb("#9C9BB0ff");
        let night_100 = srgb("#E3E2EAff");

        let bilberry_300 = srgb("#9790D4ff");
        let bilberry_400 = srgb("#7870C4ff");
        let bilberry_500 = srgb("#5A51AEff");
        let rowan_400 = srgb("#D2675Bff");
        let resin_400 = srgb("#D4A458ff");

        Self {
            night_950,
            night_600,
            night_500,
            night_300,

            bg_app: night_900,
            bg_sunken: night_950,
            bg_viewport: night_1000,

            surface_panel: night_850,
            surface_raised: night_800,
            surface_overlay: night_800,
            surface_input: night_950,
            surface_hover: night_750,
            surface_selected: srgb("#2A2658ff"),

            border_subtle: srgb("#24232Fff"),
            border_default: night_700,
            border_strong: night_600,
            border_focus: bilberry_400,

            text_1: night_100,
            text_2: night_300,
            text_3: night_400,
            text_disabled: night_500,
            text_on_accent: srgb("#FFFFFFff"),

            accent: bilberry_500,
            accent_hover: bilberry_400,
            accent_fg: bilberry_300,
            highlight: srgb("#9D62BEff"),
            danger: rowan_400,
            danger_soft_on_hover: blend(rowan_400, night_750, 0.16),
            warning: resin_400,
            warning_soft_on_panel: blend(resin_400, night_850, 0.16),

            axis_x: rowan_400,
            axis_y: srgb("#6E9B67ff"),
            axis_z: srgb("#7287B0ff"),

            bilberry_500,
            bloom_400: srgb("#8FA3C7ff"),
            bloom_600: srgb("#586C93ff"),
            juice_300: srgb("#BD8DD6ff"),
            resin_300: srgb("#E0BA78ff"),
            leaf_200: srgb("#C3D8BFff"),
            leaf_400: srgb("#6E9B67ff"),

            transparent: Color::TRANSPARENT,
        }
    }
}
