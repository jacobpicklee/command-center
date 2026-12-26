//! The codes monitors use for their settings, and the list of codes a monitor says it has. No Windows calls.

/// A "VCP code" from the MCCS standard.
pub type Code = u8;

pub const BRIGHTNESS: Code = 0x10;
pub const CONTRAST: Code = 0x12;
pub const PRESET: Code = 0x14;
pub const RED: Code = 0x16;
pub const GREEN: Code = 0x18;
pub const BLUE: Code = 0x1A;
pub const INPUT: Code = 0x60;
pub const VOLUME: Code = 0x62;
pub const POWER: Code = 0xD6;
pub const PICTURE: Code = 0xDC;
/// Of red, yellow, green, cyan, blue and magenta.
pub const SATURATION: [Code; 6] = [0x59, 0x5A, 0x5B, 0x5C, 0x5D, 0x5E];
pub const HUE: [Code; 6] = [0x9B, 0x9C, 0x9D, 0x9E, 0x9F, 0xA0];
/// Writing anything but 0 to these puts settings back to how the monitor left the factory.
pub const RESET_ALL: Code = 0x04;
pub const RESET_COLORS: Code = 0x08;

pub const POWER_ON: u8 = 1;
pub const POWER_OFF: u8 = 4;

/// Settings with a handful of named values. All others go from 0 to a maximum.
pub fn is_choice(code: Code) -> bool {
    matches!(code, PRESET | INPUT | PICTURE)
}

/// Whether other settings may have changed too once this one has.
pub fn moves_others(code: Code) -> bool {
    !matches!(code, BRIGHTNESS | CONTRAST | VOLUME) && !SATURATION.contains(&code) && !HUE.contains(&code)
}

/// What we ask for, in this order. A choice never follows another one, see `Link::ask`.
const ORDER: [Code; 9] = [CONTRAST, INPUT, RED, PRESET, GREEN, PICTURE, BLUE, VOLUME, BRIGHTNESS];

/// The codes from [`ORDER`] and the colours that `listed` has.
pub fn plan(listed: &Listed) -> Vec<Code> {
    let all = ORDER.into_iter().chain(SATURATION).chain(HUE);
    all.filter(|&code| listed.values(code).is_some_and(|v| !is_choice(code) || v.len() > 1)).collect()
}

/// Every code a monitor lists, each with the values it lists for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listed(Vec<(Code, Vec<u8>)>);

impl Listed {
    /// Reads the part in `vcp(..)` of a capabilities string, such as `(prot(monitor)vcp(02 14(05 08) 60(11 12)))`.
    /// What makes no sense is left out.
    pub fn parse(capabilities: &str) -> Listed {
        let mut list: Vec<(Code, Vec<u8>)> = Vec::new();
        let lower = capabilities.to_ascii_lowercase();
        let Some(start) = lower.find("vcp(") else { return Listed(list) };
        let mut depth = 1;
        let mut word = String::new();
        for c in lower[start + 4..].chars() {
            if c.is_ascii_hexdigit() {
                word.push(c);
                continue;
            }
            take(&mut list, &std::mem::take(&mut word), depth);
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return Listed(list);
            }
        }
        take(&mut list, &word, depth);
        Listed(list)
    }

    /// `None` if the monitor does not have this setting.
    pub fn values(&self, code: Code) -> Option<&[u8]> {
        self.0.iter().find(|(c, _)| *c == code).map(|(_, values)| values.as_slice())
    }
}

fn take(list: &mut Vec<(Code, Vec<u8>)>, word: &str, depth: i32) {
    let byte = |at: usize| word.get(at..at + 2).and_then(|two| u8::from_str_radix(two, 16).ok());
    match depth {
        // Some monitors leave out the spaces between codes.
        1 if word.len().is_multiple_of(2) => {
            list.extend((0..word.len()).step_by(2).filter_map(byte).map(|c| (c, Vec::new())))
        }
        // Longer ones belong to codes of the maker's own.
        2 if word.len() == 2 => {
            if let (Some((_, values)), Some(value)) = (list.last_mut(), byte(0)) {
                values.push(value);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: &str = "(prot(monitor)type(LCD)model(M2700EXA)cmds(01 02 03 07 0C E3 F3)vcp(02 04 05 08 10 12 \
        14(05 08 0B 0C) 16 18 1A 52 60(0F 11 12 ) 62 AC AE B2 B6 C6 C8 C9 CA CC(02 0A 03 04 08 09 0D 06 ) \
        D6(01 04 05) DC(00 05 ) DF E0 E1 E2(00 20 21 22 2F 04 1E 1F 1D 0E 12 14 ) F0(0D 0E 0C 0F 10 11 13 ) F1 F2 FD)\
        mswhql(1)asset_eep(40)mccs_ver(2.1))";
    const TALL: &str = "(prot(monitor)vcp(02 04 05 08 10 12 14(05 08 0B 0C) 16 18 1A 52 60(1B 0F 11 ) AA(01 02 04 ) \
        D6(01 04 05) DC(00 03 05 ) E0 EA(FC01 FC02 ) F0(0C ) FD)mswhql(1))";
    const COLOURS: &str = "(vcp(04 05 08 10 12 14(05 06 08 0B) 16 18 1A 59 5A 5B 5C 5D 5E 60(01 11) 9B 9C 9D 9E 9F A0 \
        D6(01 02 04 05)E0(04 05 06) E1(00 01 02 03) FD FF)mswhql(1))";

    #[test]
    fn reads_what_monitors_say() {
        let wide = Listed::parse(WIDE);
        assert_eq!(wide.values(INPUT), Some(&[0x0F, 0x11, 0x12][..]));
        assert_eq!(wide.values(BRIGHTNESS), Some(&[][..]));
        assert_eq!(wide.values(0x59), None);
        assert_eq!(wide.values(0xFD), Some(&[][..]), "the last one");
        assert_eq!(wide.values(0x40), None, "not from what comes after the list");

        let tall = Listed::parse(TALL);
        assert_eq!(tall.values(0xEA), Some(&[][..]), "values of two bytes are not ours");
        assert_eq!(tall.values(PICTURE), Some(&[0, 3, 5][..]));
        assert_eq!(Listed::parse(COLOURS).values(0xE0), Some(&[4, 5, 6][..]), "without a space before it");
    }

    #[test]
    fn odd_lists() {
        assert_eq!(Listed::parse(""), Listed::default());
        assert_eq!(Listed::parse("(prot(monitor)type(LCD))"), Listed::default());
        assert_eq!(Listed::parse("vcp()"), Listed::default());
        assert_eq!(Listed::parse("VCP(1012 6").0, [(0x10, vec![]), (0x12, vec![])], "cut off, and without spaces");
        assert_eq!(Listed::parse("vcp(10 zz 14((05)) (06) 12").0, [(0x10, vec![]), (0x14, vec![0x06]), (0x12, vec![])]);
        assert_eq!(Listed::parse("vcp(\u{fffd}10ü14(05)").values(PRESET), Some(&[5][..]));
    }

    #[test]
    fn asks_for_what_is_there() {
        let wide = plan(&Listed::parse(WIDE));
        assert_eq!(wide, [CONTRAST, INPUT, RED, PRESET, GREEN, PICTURE, BLUE, VOLUME, BRIGHTNESS]);
        let colours = plan(&Listed::parse(COLOURS));
        assert!(!colours.contains(&PICTURE) && !colours.contains(&VOLUME));
        assert!(SATURATION.iter().chain(&HUE).all(|c| colours.contains(c)));
        assert_eq!(plan(&Listed::parse("vcp(10 60(11))")), [BRIGHTNESS], "one input is no choice");
        for plan in [wide, colours] {
            assert!(plan.windows(2).all(|two| !(is_choice(two[0]) && is_choice(two[1]))));
        }
    }
}
