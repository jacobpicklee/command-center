use super::*;
use std::collections::BTreeSet;

mod switching;

const A: u32 = 0x41;
const N: u32 = 0x4E;
const V: u32 = 0x56;
const MUTE: u32 = 0xAD;
const SOFTER: u32 = 0xAE;
const LOUDER: u32 = 0xAF;
const TAB: u32 = 0x09;
const E: u32 = 0x45;
const CTRL: u32 = 0xA2;
const SHIFT: u32 = 0xA0;
const ALT: u32 = 0xA4;

fn all() -> Claimed {
    Claimed(Claimed::of(&Combo::ALL).0 | Claimed::SWITCHING.0)
}

/// A keyboard, our hook, and the part of Windows behind it.
#[derive(Clone, Debug)]
struct Pc {
    state: State,
    claimed: Claimed,
    now: u32,
    /// Keys under the user's fingers.
    fingers: BTreeSet<u32>,
    /// Keys Windows believes are down.
    windows: BTreeSet<u32>,
    fired: Vec<Combo>,
    /// Combos Windows acted on itself, `None` for stock Start.
    stock: Vec<Option<u32>>,
    lone_win: bool,
    /// What was reported about Alt+Tab.
    switches: Vec<Switch>,
    /// Alt went down with nothing after it, and how often a menu opened because of that.
    lone_alt: bool,
    menus: u32,
}

impl Pc {
    fn new(claimed: Claimed) -> Pc {
        let (fingers, windows) = (BTreeSet::new(), BTreeSet::new());
        let state = State::new();
        Pc {
            state,
            claimed,
            now: 0,
            fingers,
            windows,
            fired: vec![],
            stock: vec![],
            lone_win: false,
            switches: vec![],
            lone_alt: false,
            menus: 0,
        }
    }

    fn key(&mut self, vk: u32, down: bool) {
        self.now = self.now.wrapping_add(30);
        if down {
            self.fingers.insert(vk)
        } else {
            self.fingers.remove(&vk)
        };
        let has = |k: &u32| self.windows.contains(k);
        let held = Held {
            win: has(&LWIN) || has(&RWIN),
            alt: has(&ALT),
            ctrl: has(&CTRL),
            shift: has(&SHIFT),
            same: has(&vk),
        };
        let action = self.state.key(&Event { vk, scan: 0, down, time: self.now, held }, self.claimed);
        if let Some(combo) = action.fire {
            self.fired.push(combo);
            self.lone_win = false; // the 0xE8 key
        }
        self.switches.extend(action.switch);
        if action.mask {
            self.lone_alt = false;
        }
        if matches!(vk, LWIN | RWIN | ALT | CTRL | SHIFT) {
            assert!(!action.swallow, "a modifier was swallowed");
        }
        if !action.swallow {
            self.arrive(vk, down);
        }
    }

    fn arrive(&mut self, vk: u32, down: bool) {
        let win = self.windows.contains(&LWIN) || self.windows.contains(&RWIN);
        if matches!(vk, LWIN | RWIN) {
            if !down && self.lone_win {
                self.stock.push(None);
            }
            self.lone_win = down && (!win || self.lone_win) && !self.windows.contains(&CTRL);
        } else {
            self.lone_win = false;
            if win && down {
                self.stock.push(Some(vk));
            }
        }
        if vk == ALT {
            self.menus += (!down && self.lone_alt) as u32;
            self.lone_alt = down && (self.lone_alt || !self.windows.contains(&ALT));
        } else {
            self.lone_alt = false;
            if vk == TAB && down && !win && self.windows.contains(&ALT) {
                self.stock.push(Some(TAB));
            }
        }
        if down {
            self.windows.insert(vk)
        } else {
            self.windows.remove(&vk)
        };
    }

    fn mouse(&mut self) {
        self.lone_win = false;
        self.state.mouse();
    }

    fn keys(&mut self, keys: &[(u32, bool)]) -> &mut Pc {
        keys.iter().for_each(|&(vk, down)| self.key(vk, down));
        self
    }
}

fn press(vk: u32) -> (u32, bool) {
    (vk, true)
}
fn lift(vk: u32) -> (u32, bool) {
    (vk, false)
}

fn run(keys: &[(u32, bool)]) -> Pc {
    let mut pc = Pc::new(all());
    pc.keys(keys);
    pc
}

#[test]
fn tap_fires_and_start_stays_closed() {
    for win in [LWIN, RWIN] {
        let pc = run(&[press(win), lift(win)]);
        assert_eq!((pc.fired, pc.stock), (vec![Combo::WinTap], vec![]));
        assert!(pc.windows.is_empty());
    }
}

#[test]
fn holding_win_repeats_and_still_counts_as_one_tap() {
    let pc = run(&[press(LWIN), press(LWIN), press(LWIN), lift(LWIN)]);
    assert_eq!((pc.fired, pc.stock), (vec![Combo::WinTap], vec![]));
}

#[test]
fn other_combos_reach_windows_untouched() {
    // E, L, 1, left, D, Tab, Space, R, X, PrintScreen, F24
    for key in [E, 0x4C, 0x31, 0x25, 0x44, 0x09, 0x20, 0x52, 0x58, 0x2C, 0x87] {
        let pc = run(&[press(LWIN), press(key), lift(key), lift(LWIN)]);
        assert_eq!((pc.fired, pc.stock), (vec![], vec![Some(key)]), "{key:#x}");
        let pc = run(&[press(LWIN), press(key), lift(LWIN), lift(key)]);
        assert_eq!((pc.fired, pc.stock), (vec![], vec![Some(key)]), "{key:#x}, Win released first");
    }
}

#[test]
fn win_repeat_after_a_combo_is_not_a_tap() {
    let pc = run(&[press(LWIN), press(E), lift(E), press(LWIN), lift(LWIN)]);
    assert_eq!((pc.fired, pc.stock), (vec![], vec![Some(E)]));
}

#[test]
fn win_a_fires_once_while_repeating() {
    for (key, combo) in [(A, Combo::WinA), (N, Combo::WinN), (V, Combo::WinV)] {
        let pc = run(&[press(LWIN), press(key), press(key), press(key), lift(key), lift(LWIN)]);
        assert_eq!((pc.fired, pc.stock), (vec![combo], vec![]));
        assert!(pc.windows.is_empty());
    }
}

#[test]
fn volume_keys_fire_whatever_is_held() {
    for (key, combo) in [(MUTE, Combo::Mute), (SOFTER, Combo::VolumeDown), (LOUDER, Combo::VolumeUp)] {
        for held in [None, Some(CTRL), Some(SHIFT), Some(LWIN), Some(E)] {
            let mut pc = Pc::new(all());
            held.into_iter().for_each(|k| pc.key(k, true));
            pc.keys(&[press(key), lift(key)]);
            held.into_iter().for_each(|k| pc.key(k, false));
            assert_eq!((pc.fired, pc.stock), (vec![combo], vec![]), "{key:#x} with {held:?}");
            assert!(pc.windows.is_empty());
        }
    }
}

#[test]
fn holding_a_volume_key_repeats_but_mute_does_not() {
    let pc = run(&[press(LOUDER), press(LOUDER), press(LOUDER), lift(LOUDER), press(SOFTER), lift(SOFTER)]);
    assert_eq!(pc.fired, vec![Combo::VolumeUp, Combo::VolumeUp, Combo::VolumeUp, Combo::VolumeDown]);
    let pc = run(&[press(MUTE), press(MUTE), press(MUTE), lift(MUTE), press(MUTE), lift(MUTE)]);
    assert_eq!(pc.fired, vec![Combo::Mute, Combo::Mute]);
}

#[test]
fn volume_keys_change_hands_only_between_presses() {
    let mut pc = Pc::new(Claimed::default());
    pc.keys(&[press(LOUDER), press(LOUDER)]);
    pc.claimed = all();
    pc.key(LOUDER, true);
    assert_eq!((pc.fired.len(), pc.windows.contains(&LOUDER)), (0, true), "claimed late: Windows keeps this press");
    pc.keys(&[lift(LOUDER), press(LOUDER)]);
    assert_eq!(pc.fired, vec![Combo::VolumeUp]);
    pc.claimed = Claimed::default();
    pc.key(LOUDER, true);
    assert_eq!((pc.fired.len(), pc.windows.len()), (1, 0), "dropped: neither gets the rest of the press");
    pc.key(LOUDER, false);
    pc.key(LOUDER, true);
    assert!(pc.windows.contains(&LOUDER));
}

#[test]
fn releasing_win_before_a_types_no_letter() {
    let mut pc = run(&[press(LWIN), press(A), lift(LWIN), press(A), press(A)]);
    assert!(!pc.windows.contains(&A), "repeats after the Win release stay swallowed");
    pc.key(A, false);
    assert_eq!((pc.fired.len(), pc.stock.len()), (1, 0));
    pc.key(A, true);
    assert!(pc.windows.contains(&A), "the next A is an ordinary letter");
}

#[test]
fn a_twice_and_then_n_under_one_win() {
    let pc = run(&[press(LWIN), press(A), lift(A), press(A), lift(A), press(N), lift(N), lift(LWIN)]);
    assert_eq!((pc.fired, pc.stock), (vec![Combo::WinA, Combo::WinA, Combo::WinN], vec![]));
}

#[test]
fn a_held_before_win_is_not_a_combo() {
    let pc = run(&[press(A), press(LWIN), press(A), lift(A), lift(LWIN)]);
    assert_eq!(pc.fired, vec![]);
    assert!(pc.windows.is_empty());
}

#[test]
fn extra_modifiers_belong_to_windows() {
    for modifier in [CTRL, SHIFT] {
        for keys in [[modifier, LWIN], [LWIN, modifier]] {
            let pc = run(&[press(keys[0]), press(keys[1]), press(A), lift(A), lift(keys[1]), lift(keys[0])]);
            assert!(pc.fired.is_empty(), "{keys:?}");
            assert!(pc.stock.contains(&Some(A)));
        }
        assert!(run(&[press(modifier), press(LWIN), lift(LWIN), lift(modifier)]).fired.is_empty());
    }
}

#[test]
fn both_win_keys_are_not_a_tap() {
    assert!(run(&[press(LWIN), press(RWIN), lift(RWIN), lift(LWIN)]).fired.is_empty());
    assert!(run(&[press(LWIN), press(RWIN), lift(LWIN), lift(RWIN)]).fired.is_empty());
}

#[test]
fn mouse_use_makes_win_a_modifier() {
    let mut pc = run(&[press(LWIN)]);
    assert!(pc.state.tap_pending());
    pc.mouse();
    assert!(!pc.state.tap_pending());
    pc.keys(&[press(LWIN), lift(LWIN)]);
    assert!(pc.fired.is_empty());
}

/// PowerToys sends a lone key-up (0xFF) after its own Win shortcuts, to keep Start closed.
#[test]
fn a_lone_key_up_cancels_the_tap() {
    assert!(run(&[press(LWIN), lift(0xFF), lift(LWIN)]).fired.is_empty());
}

#[test]
fn claim_dropped_or_made_halfway() {
    let mut pc = run(&[press(LWIN)]);
    pc.claimed = Claimed::default();
    pc.key(LWIN, false);
    assert_eq!((pc.fired, pc.stock), (vec![], vec![None]), "dropped: stock Start");

    let mut pc = Pc::new(Claimed::default());
    pc.key(LWIN, true);
    pc.claimed = all();
    pc.key(LWIN, false);
    assert_eq!((pc.fired, pc.stock), (vec![], vec![None]), "claimed late: stock Start");

    let mut pc = run(&[press(LWIN), press(A)]);
    pc.claimed = Claimed::default();
    pc.keys(&[press(A), lift(A), lift(LWIN)]);
    assert!(pc.windows.is_empty());
    assert_eq!(pc.stock, vec![], "no half of Win+A leaks out");
}

#[test]
fn only_claimed_combos_fire() {
    let mut pc = Pc::new(Claimed::of(&[Combo::WinN]));
    pc.keys(&[press(LWIN), lift(LWIN), press(LWIN), press(A), lift(A), press(N), lift(N), lift(LWIN)]);
    assert_eq!((pc.fired, pc.stock), (vec![Combo::WinN], vec![None, Some(A)]));
}

/// Win+L: the lock screen swallows the releases, and Windows clears its own state.
#[test]
fn releases_lost_to_the_lock_screen() {
    let mut pc = run(&[press(LWIN), press(0x4C)]);
    pc.windows.clear();
    pc.keys(&[press(A), lift(A), press(N), lift(N), press(E), lift(E)]);
    assert_eq!(pc.fired, vec![], "typing after unlocking is just typing");
    pc.keys(&[press(LWIN), lift(LWIN)]);
    assert_eq!(pc.fired, vec![Combo::WinTap]);

    let mut pc = run(&[press(LWIN), press(A)]);
    pc.windows.clear();
    pc.now += 10_000;
    pc.key(A, true);
    assert!(pc.windows.contains(&A), "A works again after its release went missing");
    pc.key(A, false);
    assert!(pc.windows.is_empty());
}

#[test]
fn time_wraps_around() {
    let mut pc = Pc::new(all());
    pc.now = u32::MAX - 70;
    pc.keys(&[press(LWIN), press(A), press(A), press(A), lift(A), lift(LWIN)]);
    assert_eq!((pc.fired, pc.stock), (vec![Combo::WinA], vec![]));
}

/// Every possible sequence of six steps, then all fingers up.
#[test]
fn nothing_ever_sticks() {
    fn explore(pc: &Pc, steps: u32, count: &mut u64) {
        let mut end = pc.clone();
        for vk in end.fingers.clone() {
            end.key(vk, false);
        }
        assert!(end.windows.is_empty(), "stuck: {:?}", end.windows);
        assert_eq!(end.state.eaten, [None; 6]);
        assert!(!end.state.tap_pending());
        *count += 1;
        if steps == 0 {
            return;
        }
        for vk in [LWIN, RWIN, A, LOUDER, E, CTRL] {
            let mut next = pc.clone();
            let down = !pc.fingers.contains(&vk);
            next.key(vk, down);
            explore(&next, steps - 1, count);
            if !down {
                let mut next = pc.clone();
                next.key(vk, true); // repeat
                explore(&next, steps - 1, count);
            }
        }
        let mut next = pc.clone();
        next.mouse();
        explore(&next, steps - 1, count);
        let mut next = pc.clone();
        next.claimed = if pc.claimed == all() { Claimed::default() } else { all() };
        explore(&next, steps - 1, count);
    }
    let mut count = 0;
    explore(&Pc::new(all()), 6, &mut count);
    assert!(count > 100_000);
}
