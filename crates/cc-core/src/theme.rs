//! Catppuccin Mocha, and the few sizes everything shares.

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

pub const ROSEWATER: Color = Color::hex(0xf5e0dc);
pub const PINK: Color = Color::hex(0xf5c2e7);
pub const MAUVE: Color = Color::hex(0xcba6f7);
pub const RED: Color = Color::hex(0xf38ba8);
pub const PEACH: Color = Color::hex(0xfab387);
pub const YELLOW: Color = Color::hex(0xf9e2af);
pub const GREEN: Color = Color::hex(0xa6e3a1);
pub const TEAL: Color = Color::hex(0x94e2d5);
pub const SKY: Color = Color::hex(0x89dceb);
pub const BLUE: Color = Color::hex(0x89b4fa);
pub const LAVENDER: Color = Color::hex(0xb4befe);
pub const TEXT: Color = Color::hex(0xcdd6f4);
pub const SUBTEXT1: Color = Color::hex(0xbac2de);
pub const SUBTEXT0: Color = Color::hex(0xa6adc8);
pub const OVERLAY1: Color = Color::hex(0x7f849c);
pub const OVERLAY0: Color = Color::hex(0x6c7086);
pub const SURFACE2: Color = Color::hex(0x585b70);
pub const SURFACE1: Color = Color::hex(0x45475a);
pub const SURFACE0: Color = Color::hex(0x313244);
pub const BASE: Color = Color::hex(0x1e1e2e);
pub const MANTLE: Color = Color::hex(0x181825);
pub const CRUST: Color = Color::hex(0x11111b);

/// The one colour for "selected", "on" and focus.
pub const ACCENT: Color = BLUE;

/// Text and icons both come from this font (Nerd Font, proportional).
pub const FONT: &str = "JetBrainsMono NFP";

/// Corner radius of pills on the bar, and of panels and popups.
pub const RADIUS: f32 = 10.0;
/// Corner radius of rows and buttons inside a panel.
pub const RADIUS_SMALL: f32 = 6.0;
/// Panels and popups: 1 px border in this colour.
pub const BORDER: Color = SURFACE0;
