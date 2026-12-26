//! Alt+Tab.

use super::*;
use crate::keys::Press;
use Switch::{Begin, Cancel, Commit, Key};

const ESCAPE: u32 = 0x1B;
const DELETE: u32 = 0x2E;
const RALT: u32 = 0xA5;
const PRTSC: u32 = 0x2C;

const BEGIN: Switch = Begin { back: false };

fn typed(vk: u32) -> Switch {
    Key(Press { vk: vk as u16, ..Press::default() })
}
fn held_down(vk: u32) -> Switch {
    Key(Press { vk: vk as u16, repeat: true, ..Press::default() })
}
fn with_shift(vk: u32) -> Switch {
    Key(Press { vk: vk as u16, shift: true, ..Press::default() })
}

impl Pc {
    /// A key event that goes to the lock screen or an admin window: the hook does not hear of it.
    fn unseen(&mut self, vk: u32, down: bool) {
        self.arrive(vk, down);
        if down {
            self.fingers.insert(vk)
        } else {
            self.fingers.remove(&vk)
        };
    }

    fn untouched(&self) -> bool {
        self.windows.is_empty() && self.stock.is_empty() && self.menus == 0 && self.state.switching.holds_nothing()
    }
}

#[test]
fn a_quick_alt_tab() {
    for alt_first in [false, true] {
        let last = if alt_first { [lift(ALT), lift(TAB)] } else { [lift(TAB), lift(ALT)] };
        let mut pc = run(&[press(ALT), press(TAB)]);
        assert!(!pc.windows.contains(&TAB) && pc.state.wants_mouse());
        pc.keys(&last);
        assert_eq!(pc.switches, [BEGIN, Commit]);
        assert!(pc.untouched() && !pc.state.wants_mouse(), "{pc:?}");
    }
}

#[test]
fn alt_shift_tab_goes_back() {
    let shift_tab = [press(SHIFT), press(TAB), lift(TAB), lift(SHIFT)];
    let mut pc = run(&[press(ALT)]);
    pc.keys(&shift_tab).keys(&[press(TAB), lift(TAB)]).keys(&shift_tab).key(ALT, false);
    assert_eq!(pc.switches, [Begin { back: true }, typed(TAB), with_shift(TAB), Commit]);
    assert!(pc.untouched());
}

#[test]
fn everything_goes_to_the_panel_until_alt_is_up() {
    let mut pc = run(&[press(ALT), press(TAB), lift(TAB)]);
    for vk in [TAB, A, N, V, E, DELETE, 0x25, 0x31, 0x73, 0x20] {
        pc.switches.clear();
        pc.keys(&[press(vk), press(vk), lift(vk), press(vk), lift(vk)]);
        assert_eq!(pc.switches, [typed(vk), held_down(vk), typed(vk)], "{vk:#x}");
        assert_eq!(pc.windows, BTreeSet::from([ALT]));
    }
    assert!(pc.fired.is_empty());
    pc.key(ALT, false);
    assert!(pc.untouched());
    pc.keys(&[press(A), lift(A)]);
    assert_eq!(pc.switches.last(), Some(&Commit), "typing afterwards is just typing");
    pc.key(E, true);
    assert!(pc.windows.contains(&E));
}

#[test]
fn escape_gives_the_keys_back_at_once() {
    let mut pc = run(&[press(ALT), press(TAB), press(ESCAPE), press(ESCAPE), press(TAB), lift(ESCAPE)]);
    assert_eq!(pc.switches, [BEGIN, Cancel], "a Tab that is still held does not begin again");
    assert_eq!(pc.windows, BTreeSet::from([ALT]));
    pc.keys(&[press(E), lift(E), lift(TAB), press(TAB), lift(TAB), lift(ALT)]);
    assert_eq!(pc.switches, [BEGIN, Cancel, BEGIN, Commit]);
    assert!(pc.untouched());
}

#[test]
fn ended_by_the_panel() {
    let mut pc = run(&[press(ALT), press(TAB), lift(TAB), press(0x31)]);
    pc.state.switching.end();
    pc.keys(&[press(0x31), press(0x31), lift(0x31)]);
    assert_eq!(pc.windows, BTreeSet::from([ALT]), "the program that came to the front gets no 1");
    let first = pc.state.switching.number();
    pc.keys(&[press(TAB), lift(TAB)]);
    assert_eq!(pc.state.switching.session(), Some(first + 1));
    pc.key(ALT, false);
    assert_eq!(pc.switches, [BEGIN, typed(0x31), BEGIN, Commit]);
    assert!(pc.untouched());
}

#[test]
fn a_key_still_held_after_alt_types_nothing() {
    let mut pc = run(&[press(ALT), press(TAB), lift(ALT), press(TAB), press(TAB), press(TAB)]);
    assert!(pc.windows.is_empty());
    pc.keys(&[lift(TAB), press(TAB)]);
    assert!(pc.windows.contains(&TAB), "the next press is an ordinary Tab");
    pc.key(TAB, false);
    assert!(pc.untouched());
}

#[test]
fn keys_from_before_get_their_release() {
    let mut pc = run(&[press(E), press(ALT), press(TAB), press(E), lift(E)]);
    assert_eq!(pc.windows, BTreeSet::from([ALT]));
    pc.keys(&[lift(TAB), lift(ALT)]);
    assert_eq!(pc.switches, [BEGIN, Commit], "a letter held since before is not typed");
    assert!(pc.untouched());

    let pc = run(&[press(TAB), press(ALT), press(TAB), lift(TAB), lift(ALT)]);
    assert!(pc.switches.is_empty() && pc.windows.is_empty(), "Tab came first");
}

#[test]
fn other_alt_tabs_belong_to_windows() {
    for modifier in [CTRL, LWIN] {
        for keys in [[modifier, ALT], [ALT, modifier]] {
            let pc = run(&[press(keys[0]), press(keys[1]), press(TAB), lift(TAB), lift(keys[1]), lift(keys[0])]);
            assert!(pc.switches.is_empty() && pc.stock.contains(&Some(TAB)), "{keys:?}");
            assert!(pc.windows.is_empty());
        }
    }
    let mut pc = Pc::new(Claimed::of(&Combo::ALL));
    pc.keys(&[press(ALT), press(TAB), lift(TAB)]);
    pc.claimed = all();
    pc.keys(&[press(TAB), lift(TAB)]);
    assert_eq!(pc.stock, [Some(TAB); 2], "Windows keeps what it began");
    pc.keys(&[lift(ALT), press(ALT), press(TAB), lift(TAB), lift(ALT)]);
    assert_eq!((pc.switches, pc.stock.len()), (vec![BEGIN, Commit], 2));
}

#[test]
fn modifiers_and_media_keys_go_on_working() {
    let pc = run(&[press(ALT), press(TAB), lift(TAB), press(LOUDER), press(LOUDER), lift(LOUDER), lift(ALT)]);
    assert_eq!(pc.fired, [Combo::VolumeUp; 2]);
    assert_eq!(pc.switches, [BEGIN, Commit]);
    let mut pc = run(&[press(ALT), press(TAB), lift(TAB), press(PRTSC)]);
    assert!(pc.windows.contains(&PRTSC));
    pc.keys(&[lift(PRTSC), press(CTRL), press(E), lift(E), lift(CTRL), lift(ALT)]);
    let ctrl_e = Key(Press { vk: E as u16, ctrl: true, ..Press::default() });
    assert_eq!(pc.switches, [BEGIN, ctrl_e, Commit]);
    assert!(pc.untouched());
}

#[test]
fn win_ends_it() {
    let mut pc = run(&[press(ALT), press(TAB), lift(TAB), press(LWIN)]);
    assert_eq!(pc.switches, [BEGIN, Cancel]);
    assert_eq!(pc.windows, BTreeSet::from([ALT, LWIN]));
    pc.keys(&[lift(LWIN), lift(ALT)]);
    assert!(pc.fired.is_empty() && pc.windows.is_empty());
}

#[test]
fn a_combo_let_go_during_a_session() {
    let mut pc = run(&[press(LWIN), press(A), lift(LWIN), press(ALT), press(TAB), lift(A), lift(TAB), lift(ALT)]);
    assert_eq!(pc.fired, [Combo::WinA]);
    assert_eq!(pc.switches, [BEGIN, Commit]);
    assert_eq!(pc.state.eaten, [None; 6]);
    pc.key(A, true);
    assert!(pc.windows.contains(&A));
}

#[test]
fn alt_let_go_where_nobody_saw_it() {
    // Tab went up unseen too.
    let mut pc = run(&[press(ALT), press(TAB)]);
    pc.unseen(TAB, false);
    pc.unseen(ALT, false);
    pc.keys(&[press(E), lift(E)]);
    assert_eq!(pc.switches, [BEGIN, Cancel]);
    assert!(pc.windows.is_empty() && pc.state.switching.session().is_none());

    pc.now += 10_000;
    pc.key(TAB, true);
    assert!(pc.windows.contains(&TAB), "Tab works again although its release went missing");
    pc.key(TAB, false);
    assert!(pc.untouched());

    // The first key back is Alt itself.
    let mut pc = run(&[press(ALT), press(TAB), lift(TAB)]);
    pc.unseen(ALT, false);
    pc.key(ALT, true);
    assert_eq!(pc.switches, [BEGIN, Cancel]);
    pc.keys(&[press(TAB), lift(TAB), lift(ALT)]);
    assert_eq!(pc.switches, [BEGIN, Cancel, BEGIN, Commit]);
    assert!(pc.untouched());
}

#[test]
fn a_release_windows_waits_for_is_never_swallowed() {
    // Another program pressed E while ours was swallowed.
    let mut pc = run(&[press(ALT), press(TAB), lift(TAB), press(E)]);
    pc.arrive(E, true);
    pc.key(E, false);
    assert_eq!(pc.windows, BTreeSet::from([ALT]));
}

#[test]
fn claim_dropped_during_a_session() {
    let mut pc = run(&[press(ALT), press(TAB)]);
    pc.claimed = Claimed::default();
    pc.keys(&[press(TAB), lift(TAB), press(E), lift(E), lift(ALT)]);
    assert!(pc.windows.is_empty() && pc.state.switching.holds_nothing());
    assert!(pc.stock.is_empty(), "no half of Alt+Tab leaks out");
}

#[test]
fn either_alt_key() {
    let mut pc = Pc::new(all());
    let held = Held { alt: true, ..Held::default() };
    let mut key = |vk, down| pc.state.key(&Event { vk, scan: 0, down, time: 0, held }, all());
    assert_eq!(key(TAB, true).switch, Some(BEGIN));
    let up = key(RALT, false);
    assert_eq!((up.switch, up.swallow), (Some(Commit), false));
}

/// Every possible sequence of five steps, then all fingers up.
#[test]
fn nothing_ever_sticks() {
    fn check(pc: &Pc, ended: usize) {
        let mut end = pc.clone();
        for vk in end.fingers.clone() {
            end.key(vk, false);
        }
        assert!(end.windows.is_empty(), "stuck: {end:?}");
        assert!(end.state.switching.holds_nothing(), "{end:?}");
        assert_eq!(end.state.eaten, [None; 6]);
        let count = |f: fn(&Switch) -> bool| end.switches.iter().filter(|s| f(s)).count();
        let over = count(|s| matches!(s, Commit | Cancel));
        assert_eq!(count(|s| matches!(s, Begin { .. })), over + ended, "every session ends once: {end:?}");
    }
    fn explore(pc: &Pc, ended: usize, steps: u32, count: &mut u64) {
        check(pc, ended);
        *count += 1;
        if steps == 0 {
            return;
        }
        for vk in [ALT, TAB, ESCAPE, A, SHIFT, LWIN] {
            let mut next = pc.clone();
            let down = !pc.fingers.contains(&vk);
            next.key(vk, down);
            explore(&next, ended, steps - 1, count);
            if !down {
                let mut next = pc.clone();
                next.key(vk, true); // repeat
                explore(&next, ended, steps - 1, count);
            }
        }
        if pc.state.switching.session().is_some() {
            let mut next = pc.clone();
            next.state.switching.end();
            explore(&next, ended + 1, steps - 1, count);
        }
        let mut next = pc.clone();
        next.claimed = if pc.claimed == all() { Claimed::default() } else { all() };
        explore(&next, ended, steps - 1, count);
    }
    let mut count = 0;
    for start in [&[][..], &[press(ALT), press(TAB)]] {
        explore(&run(start), 0, 5, &mut count);
    }
    assert!(count > 50_000, "{count}");
}
