use super::*;
use crate::flow::{Effect, Look as Checked};
use cc_core::shot;
use cc_play::{Check, GameFile};

const WORDS: Words = Words { game: "Corporate Clash", character: "toon", most: 6 };

fn names(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("Account {i}")).collect()
}

/// So many accounts, and a group of all of them if `group` is set. Files are checked if `outdated` is given.
fn view(n: usize, group: bool, outdated: Option<usize>) -> View {
    let mut flow = Flow::new(names(n));
    if let Some(outdated) = outdated {
        flow.check(false);
        let Some(Effect::Check { serial, .. }) = flow.take_effects().pop() else { panic!("no check") };
        let file = GameFile { path: "a".into(), sha1: [0; 20], url: String::new() };
        let check = Check { files: 67, outdated: vec![file; outdated], bytes: 1 << 28 };
        flow.checked(serial, Checked { installed: true, running: false, result: Ok(check) }, Instant::now());
    }
    let account = |name| GameAccount { game: "x".into(), name, slot: Some(0) };
    let accounts: Vec<GameAccount> = names(n).into_iter().map(account).collect();
    let groups = group.then(|| GameGroup { game: "x".into(), name: "All".into(), accounts: names(n) });
    View::new(&flow, &accounts, groups.as_slice(), WORDS, Instant::now())
}

/// Draws it and checks that everything clickable is inside and nothing overlaps.
fn areas(view: &View) -> Vec<(Id, Rect)> {
    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
    let (w, h) = view.size();
    let hits = shot::render(w, h, 1.0, None, |c| paint(view, None, c)).unwrap().1;
    for (i, (a, ra)) in hits.iter().enumerate() {
        assert!(ra.x >= PAD_X && ra.right() <= w - PAD_X + 0.5 && ra.y >= PAD_Y && ra.bottom() <= h - PAD_Y, "{a:#x}");
        for (b, rb) in &hits[i + 1..] {
            let both = ra.intersect(rb);
            assert!(both.w * both.h == 0.0, "{a:#x} and {b:#x}");
        }
    }
    hits
}

fn ids(view: &View) -> Vec<Id> {
    areas(view).into_iter().map(|a| a.0).collect()
}

#[test]
fn groups_and_accounts_can_be_played() {
    let v = view(2, true, Some(0));
    assert_eq!((v.status.as_str(), v.can_check, v.groups[0].about.as_str()), ("Up to date", true, "2 toons"));
    assert_eq!(v.accounts[0].about, "Toon 1");
    assert_eq!(v.size(), (WIDTH, 2.0 * PAD_Y + HEAD + 3.0 * (GAP + ROW)));
    assert_eq!(ids(&v), [SETUP, CHECK_AGAIN, GROUP_PLAY, ACCOUNT_PLAY, ACCOUNT_PLAY + 1]);
}

#[test]
fn nothing_is_known_before_the_first_check() {
    let v = view(1, false, None);
    assert_eq!((v.status.as_str(), v.can_check, v.can_play), (text::CHECK, true, true));
}

#[test]
fn an_update_makes_room_for_its_card() {
    let (without, with) = (view(2, true, Some(0)), view(2, true, Some(3)));
    assert!(with.size().1 > without.size().1 + 60.0);
    assert!(with.status.is_empty(), "the card says it");
    let hits = areas(&with);
    let y = |id| hits.iter().find(|a| a.0 == id).unwrap().1.y;
    assert!(y(SETUP) < y(CARD) && y(CARD) < y(GROUP_PLAY));
}

#[test]
fn without_accounts_there_is_a_way_to_add_one() {
    let v = view(0, false, None);
    assert!(!v.can_check);
    assert_eq!(ids(&v), [SETUP, ADD_ACCOUNT]);
}

#[test]
fn many_accounts_scroll() {
    let mut v = view(30, true, Some(0));
    assert_eq!(v.size().1, 2.0 * PAD_Y + HEAD + MOST_ROWS * (GAP + ROW));
    assert_eq!(ids(&v).last(), Some(&(ACCOUNT_PLAY + 5)));
    v.scroll = v.max_scroll();
    let hits = areas(&v);
    assert_eq!(hits.last().unwrap().0, ACCOUNT_PLAY + 29);
    assert!(hits.last().unwrap().1.h == 28.0, "all of the last button shows");
    assert_eq!(view(5, true, Some(0)).max_scroll(), 0.0);
}

#[test]
fn a_group_shows_what_its_accounts_do() {
    let mut flow = Flow::new(names(2));
    let group = GameGroup { game: "x".into(), name: "All".into(), accounts: names(2) };
    let of = |flow: &Flow| GroupPlay::of(flow, &group);
    assert_eq!(of(&flow), (GroupPlay::Play, 0));
    flow.play(["Account 0", "Account 1"], Instant::now());
    assert_eq!(of(&flow), (GroupPlay::Waiting, 0));
    let nobody = GameGroup { accounts: Vec::new(), ..group };
    assert_eq!(GroupPlay::of(&flow, &nobody), (GroupPlay::Nobody, 0));
}
