//! What the autopilot writes about itself, as `gAutopilotStatus` in the game.

pub(crate) const SIZE: usize = 0x4c;
pub(crate) const MAGIC: [u8; 4] = *b"IDL3";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    /// It does not know this place, or something is still going on.
    Waiting,
    /// Somebody pressed a button.
    Player,
    Training,
    /// On the way to where its Pokemon get well.
    Healing,
    Battle,
    /// On the way to a fight that the story needs.
    Rival,
    /// On the way back to Prof. Birch after that.
    Birch,
    /// Buying Poké Balls, or on the way there.
    Shopping,
    /// For a Pokemon it has not caught yet.
    Searching,
    /// In a battle with one.
    Catching,
    /// Its mother, for money.
    Asking,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub doing: Doing,
    /// Of the first Pokemon, empty before there is one.
    pub name: String,
    pub level: u8,
    pub hp: u16,
    pub max_hp: u16,
    /// How far it is to the next level, in percent.
    pub progress: u8,
    pub place: String,
    /// Empty outside a battle.
    pub foe: String,
    pub foe_level: u8,
    /// Different Pokemon.
    pub caught: u8,
    pub balls: u8,
    /// How often it has saved since the game was started.
    pub(crate) saves: u16,
}

impl Status {
    /// For tests and pictures.
    #[doc(hidden)]
    pub fn new(
        doing: Doing,
        name: &str,
        level: u8,
        (hp, max_hp): (u16, u16),
        progress: u8,
        place: &str,
        (foe, foe_level): (&str, u8),
    ) -> Status {
        let (name, place, foe) = (name.into(), place.into(), foe.into());
        Status { doing, name, level, hp, max_hp, progress, place, foe, foe_level, caught: 4, balls: 7, saves: 0 }
    }

    /// `None` if this is something else.
    pub(crate) fn parse(from: &[u8]) -> Option<Status> {
        let from: &[u8; SIZE] = from.get(..SIZE)?.try_into().ok()?;
        let short = |at: usize| u16::from_le_bytes([from[at], from[at + 1]]);
        if from[..4] != MAGIC {
            return None;
        }
        let doing = match from[0x04] {
            0 => Doing::Waiting,
            1 => Doing::Player,
            2 => Doing::Training,
            3 => Doing::Healing,
            4 => Doing::Battle,
            5 => Doing::Rival,
            6 => Doing::Birch,
            7 => Doing::Shopping,
            8 => Doing::Searching,
            9 => Doing::Catching,
            10 => Doing::Asking,
            _ => return None,
        };
        Some(Status {
            doing,
            name: text(&from[0x1a..0x25]),
            level: from[0x07],
            hp: short(0x0a),
            max_hp: short(0x0c),
            progress: from[0x19].min(100),
            place: text(&from[0x30..0x48]),
            foe: text(&from[0x25..0x30]),
            foe_level: from[0x18],
            caught: from[0x48],
            balls: from[0x49],
            saves: short(0x12),
        })
    }

    /// Where the status starts in the game's memory.
    pub(crate) fn find(memory: &[u8]) -> Option<usize> {
        let at = memory.as_chunks::<4>().0.iter().position(|word| *word == MAGIC)? * 4;
        Status::parse(memory.get(at..)?).map(|_| at)
    }
}

/// The game has an alphabet of its own, and writes names in capitals.
fn text(from: &[u8]) -> String {
    let mut start = true;
    let mut out = String::new();
    for &byte in from.iter().take_while(|byte| **byte != 0xff) {
        let c = match byte {
            0x00 => ' ',
            0x1b => 'é',
            0xa1..=0xaa => (byte - 0xa1 + b'0') as char,
            0xab => '!',
            0xac => '?',
            0xad => '.',
            0xae => '-',
            0xb4 => '’',
            0xb5 => '♂',
            0xb6 => '♀',
            0xbb..=0xd4 if start => (byte - 0xbb + b'A') as char,
            0xbb..=0xd4 => (byte - 0xbb + b'a') as char,
            0xd5..=0xee => (byte - 0xd5 + b'a') as char,
            _ => continue,
        };
        start = matches!(c, ' ' | '-');
        out.push(c);
    }
    out.trim_end().into()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// In the game's alphabet. Only what the tests need.
    fn write(to: &mut [u8], what: &str) {
        let end = std::iter::once(0xff);
        let letters = what.bytes().map(|b| match b {
            b'A'..=b'Z' => b - b'A' + 0xbb,
            b'0'..=b'9' => b - b'0' + 0xa1,
            b'-' => 0xae,
            _ => 0,
        });
        to.iter_mut().zip(letters.chain(end)).for_each(|(to, from)| *to = from);
    }

    pub(crate) fn example() -> [u8; SIZE] {
        let mut bytes = [0; SIZE];
        bytes[..4].copy_from_slice(&MAGIC);
        bytes[0x04] = 4;
        bytes[0x07] = 10;
        bytes[0x0a] = 20;
        bytes[0x0c..0x0e].copy_from_slice(&300u16.to_le_bytes());
        bytes[0x12] = 2;
        bytes[0x18] = 3;
        bytes[0x19] = 49;
        bytes[0x48] = 4;
        bytes[0x49] = 7;
        write(&mut bytes[0x1a..0x25], "MUDKIP");
        write(&mut bytes[0x25..0x30], "HO-OH");
        write(&mut bytes[0x30..0x48], "ROUTE 101");
        bytes
    }

    #[test]
    fn reads_the_status() {
        let status = Status::parse(&example()).unwrap();
        assert_eq!(status.doing, Doing::Battle);
        assert_eq!((status.name.as_str(), status.level, status.progress), ("Mudkip", 10, 49));
        assert_eq!((status.hp, status.max_hp, status.saves), (20, 300, 2));
        assert_eq!((status.caught, status.balls), (4, 7));
        assert_eq!((status.foe.as_str(), status.foe_level, status.place.as_str()), ("Ho-Oh", 3, "Route 101"));
    }

    #[test]
    fn refuses_anything_else() {
        assert_eq!(Status::parse(&[0; SIZE]), None);
        assert_eq!(Status::parse(&example()[..SIZE - 1]), None);
        let mut other = example();
        other[4] = 99;
        assert_eq!(Status::parse(&other), None);
    }

    #[test]
    fn finds_it_in_memory() {
        let mut memory = vec![0; 1024];
        assert_eq!(Status::find(&memory), None);
        memory[516..516 + SIZE].copy_from_slice(&example());
        assert_eq!(Status::find(&memory), Some(516));
        let mut end = vec![0; 8];
        end[4..].copy_from_slice(&MAGIC);
        assert_eq!(Status::find(&end), None, "cut off");
    }

    #[test]
    fn a_name_without_an_end() {
        assert_eq!(text(&[0xbb; 11]), "Aaaaaaaaaaa");
        assert_eq!(text(&[0xff, 0xbb]), "");
    }
}
