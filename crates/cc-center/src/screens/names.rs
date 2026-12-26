//! Words for the values monitors know by number.

use cc_sys::monitors::modes::Mode;
use cc_sys::monitors::vcp::{Code, INPUT, PICTURE, PRESET};

/// What `value` of `code` is called. `all` are the values this monitor has: a single one needs no number.
pub fn value(code: Code, value: u8, all: &[u8]) -> String {
    let numbered = |name: &str, first: u8, count: u8| {
        let same = all.iter().filter(|v| (first..first + count).contains(v)).count();
        if same > 1 { format!("{name} {}", value - first + 1) } else { name.into() }
    };
    let name = match (code, value) {
        (INPUT, 0x01..=0x02) => return numbered("VGA", 0x01, 2),
        (INPUT, 0x03..=0x04) => return numbered("DVI", 0x03, 2),
        (INPUT, 0x0F..=0x10) => return numbered("DisplayPort", 0x0F, 2),
        (INPUT, 0x11..=0x12) => return numbered("HDMI", 0x11, 2),
        (INPUT, 0x1B) => "USB-C",
        (PRESET, 0x01) => "sRGB",
        (PRESET, 0x02) => "Native",
        (PRESET, 0x03) => "4000 K",
        (PRESET, 0x04) => "5000 K",
        (PRESET, 0x05) => "6500 K",
        (PRESET, 0x06) => "7500 K",
        (PRESET, 0x07) => "8200 K",
        (PRESET, 0x08) => "9300 K",
        (PRESET, 0x09) => "10000 K",
        (PRESET, 0x0A) => "11500 K",
        (PRESET, 0x0B..=0x0D) => return numbered("Custom", 0x0B, 3),
        (PICTURE, 0x00) => "Standard",
        (PICTURE, 0x01) => "Work",
        (PICTURE, 0x02) => "Mixed",
        (PICTURE, 0x03) => "Movie",
        (PICTURE, 0x04) => "Custom",
        (PICTURE, 0x05) => "Game",
        (PICTURE, 0x06) => "Sports",
        (PICTURE, 0x07) => "Professional",
        _ => return format!("No. {value}"),
    };
    name.into()
}

pub const TURNS: [&str; 4] = ["Landscape", "Portrait", "Upside down", "Portrait, flipped"];

pub fn mode(m: &Mode) -> String {
    let turned = TURNS.get(m.turn as usize).filter(|_| m.turn != 0).map(|t| format!(", {}", t.to_lowercase()));
    format!("{} x {} at {} Hz{}", m.w, m.h, m.hz, turned.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_only_where_there_are_several() {
        let dell = [0x0F, 0x11, 0x12];
        assert_eq!(dell.map(|v| value(INPUT, v, &dell)), ["DisplayPort", "HDMI 1", "HDMI 2"]);
        assert_eq!([0x01, 0x11].map(|v| value(INPUT, v, &[0x01, 0x11])), ["VGA", "HDMI"]);
        assert_eq!(value(PRESET, 0x0B, &[5, 0x0B]), "Custom");
        assert_eq!(value(PRESET, 0x0C, &[5, 0x0B, 0x0C]), "Custom 2");
        assert_eq!(value(INPUT, 0xEE, &[0xEE]), "No. 238");
    }

    #[test]
    fn modes() {
        let m = Mode { w: 1920, h: 1080, hz: 60, turn: 0 };
        assert_eq!(mode(&m), "1920 x 1080 at 60 Hz");
        assert_eq!(mode(&Mode { turn: 1, ..m }), "1920 x 1080 at 60 Hz, portrait");
        assert_eq!(mode(&Mode { turn: 9, ..m }), "1920 x 1080 at 60 Hz");
    }
}
