use super::*;
use cc_core::shot;
use cc_sys::monitors::Choice;
use cc_sys::monitors::modes::{Mode, Modes, Size};

/// Has everything there is.
pub fn full() -> Monitor {
    let level = |code| Level { code, now: 50, most: 100 };
    let choice = |code, now, values: &[u8]| Choice { code, now: Some(now), values: values.into() };
    let all = [vcp::BRIGHTNESS, vcp::CONTRAST, vcp::VOLUME, vcp::RED, vcp::GREEN, vcp::BLUE];
    let size =
        |n: u32| Size { w: 3840 - 100 * n, h: 2160 - 50 * n, rates: vec![240, 165, 144, 120, 100, 75, 60, 59, 50] };
    Monitor {
        id: "a".into(),
        name: "A".into(),
        answer: Answer::Yes,
        complete: false,
        levels: all.into_iter().chain(vcp::SATURATION).chain(vcp::HUE).map(level).collect(),
        choices: vec![
            choice(vcp::PRESET, 5, &[5, 6, 8, 0x0B]),
            choice(vcp::INPUT, 0x11, &[0x0F, 0x10, 0x11, 0x12, 0x1B]),
            choice(vcp::PICTURE, 0, &[0, 1, 2, 3, 4, 5, 6, 7]),
        ],
        resets: vec![vcp::RESET_COLORS, vcp::RESET_ALL],
        turns_off: true,
        modes: Some(Modes { now: Mode { w: 3840, h: 2160, hz: 60, turn: 1 }, sizes: (0..30).map(size).collect() }),
        ..Default::default()
    }
}

fn hits(v: &View) -> Vec<(Id, Rect)> {
    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
    let (w, h) = Page::OVERLAY;
    shot::render(w, h, 1.0, None, |c| paint(v, c)).unwrap().1
}

#[test]
fn everything_is_on_the_page_and_apart() {
    for tab in TABS {
        for note in [None, Some("A note".to_string())] {
            let v = View { list: vec![full(), full()], tab, armed: Some(vcp::RESET_ALL), note, ..Default::default() };
            let hits = hits(&v);
            for (i, &(id, r)) in hits.iter().enumerate() {
                assert!(r.intersect(&Page::AREA) == r, "{tab:?}: {id:#x} at {r:?} falls off");
                assert!(id < Page::OVERLAY_IDS);
                for &(other, s) in &hits[i + 1..] {
                    let both = r.intersect(&s);
                    assert!(both.w * both.h == 0.0 && id != other, "{tab:?}: {id:#x} and {other:#x} overlap");
                }
            }
        }
    }
}

#[test]
fn ids_say_what_was_clicked() {
    let v = View { list: vec![full()], ..Default::default() };
    let on = |tab| hits(&View { tab, ..v.clone() }).into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    let choices: Vec<_> = on(Tab::Picture).into_iter().filter_map(choice_of).collect();
    assert!(choices.contains(&(vcp::INPUT, 0x1B)) && choices.contains(&(vcp::PICTURE, 7)));
    let levels: Vec<_> = on(Tab::Colours).into_iter().filter_map(level_of).filter(|c| *c >= vcp::RED).collect();
    assert_eq!(levels.len(), 15);
    let screen = on(Tab::Screen);
    assert!(screen.contains(&SIZE) && screen.contains(&(RATE + 60)) && screen.contains(&(TURN + 3)));
    assert!(!screen.contains(&(SIZE + SIZES as Id)), "further down");
    assert_eq!((choice_of(LEVEL), choice_of(CHOICE_END), level_of(AGAIN)), (None, None, None));
}

#[test]
fn a_slider_is_where_it_was_drawn() {
    let v = View { list: vec![full()], ..Default::default() };
    for (tab, code) in [(Tab::Picture, vcp::CONTRAST), (Tab::Colours, vcp::HUE[2])] {
        let v = View { tab, ..v.clone() };
        let drawn = hits(&v).into_iter().find(|(id, _)| level_of(*id) == Some(code)).unwrap().1;
        assert_eq!(track(&v, code), Some(drawn));
    }
    assert_eq!(track(&v, vcp::HUE[2]), None, "not on this tab");
}

#[test]
fn scrolling_ends_with_the_list() {
    let v = View { list: vec![full()], tab: Tab::Screen, scroll: 999, ..Default::default() };
    assert_eq!(v.most_scroll(), 30 - SIZES);
    assert!(hits(&v).iter().any(|(id, _)| *id == SIZE + 29));
    assert_eq!(View::default().most_scroll(), 0);
}

#[test]
fn which_monitor() {
    let named = |id: &str, primary| Monitor { id: id.into(), primary, ..full() };
    let mut v = View { list: vec![named("left", false), named("main", true)], ..Default::default() };
    let chosen = |v: &View| v.monitor().map(|m| m.id.clone());
    assert_eq!(chosen(&v).as_deref(), Some("main"));
    v.chosen = Some("left".into());
    assert_eq!(chosen(&v).as_deref(), Some("left"));
    v.chosen = Some("unplugged".into());
    assert_eq!(chosen(&v).as_deref(), Some("main"));
    assert_eq!(chosen(&View::default()), None);
}
