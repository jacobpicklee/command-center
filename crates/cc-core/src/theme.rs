//! Satin Day, a light theme in blush, raspberry and gold, and the few sizes everything shares.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn hex(rgb: u32) -> Color {
        Color {
            r: ((rgb >> 16) & 0xff) as f32 / 255.0,
            g: ((rgb >> 8) & 0xff) as f32 / 255.0,
            b: (rgb & 0xff) as f32 / 255.0,
            a: 1.0,
        }
    }

    pub const fn alpha(self, a: f32) -> Color {
        Color { a, ..self }
    }
}

pub const ROSEWATER: Color = Color::hex(0xa8505c);
pub const PINK: Color = Color::hex(0xc92763);
pub const MAUVE: Color = Color::hex(0x8a4a9e);
pub const RED: Color = Color::hex(0xbd2a1a);
pub const PEACH: Color = Color::hex(0xb04f16);
pub const YELLOW: Color = Color::hex(0x8a5f00);
pub const GREEN: Color = Color::hex(0x3b7a3a);
pub const TEAL: Color = Color::hex(0x1f746c);
pub const SKY: Color = Color::hex(0x2a7391);
pub const BLUE: Color = Color::hex(0x3f62ad);
pub const LAVENDER: Color = Color::hex(0x6a55b0);
/// From the darkest text to the lightest background. `CRUST` is also the text on an accent.
pub const TEXT: Color = Color::hex(0x3a1c29);
pub const SUBTEXT1: Color = Color::hex(0x55323f);
pub const SUBTEXT0: Color = Color::hex(0x6f4857);
pub const OVERLAY1: Color = Color::hex(0x875f6e);
pub const OVERLAY0: Color = Color::hex(0xa27a88);
pub const SURFACE2: Color = Color::hex(0xdba9b3);
pub const SURFACE1: Color = Color::hex(0xebc6cb);
pub const SURFACE0: Color = Color::hex(0xf5dcdc);
pub const BASE: Color = Color::hex(0xfdf2ee);
pub const MANTLE: Color = Color::hex(0xf9e8e5);
pub const CRUST: Color = Color::hex(0xfffaf7);

/// The one colour for "selected", "on" and focus.
pub const ACCENT: Color = PINK;
/// `ACCENT` under the pointer.
pub const ACCENT_HOVER: Color = Color::hex(0xa91c50);

/// Text. Windows picks another font for letters it does not have.
pub const FONT: &str = "Zen Maru Gothic";
/// Icons: the private characters of a Nerd Font, proportional.
pub const ICON_FONT: &str = "JetBrainsMono NFP";

/// Corner radius of pills on the bar, and of panels and popups.
pub const RADIUS: f32 = 14.0;
/// Corner radius of rows and buttons inside a panel.
pub const RADIUS_SMALL: f32 = 9.0;
/// From the left and right edges of the screen to the pills on the bar and to widgets.
pub const MARGIN: f32 = 12.0;
/// Panels and popups: 1 px border in this colour.
pub const BORDER: Color = SURFACE0;
