use super::*;

fn notify(op: Op, hwnd: u32, uid: u32) -> Notify {
    Notify { op, hwnd, uid, guid: None, callback: None, icon: None, tip: None, state: None, version: 0 }
}

fn add(hwnd: u32, uid: u32) -> Notify {
    Notify { callback: Some(0x8000), icon: Some(1), tip: Some("tip".into()), ..notify(Op::Add, hwnd, uid) }
}

fn image(v: u8) -> Option<Image> {
    Some(Image { w: 1, h: 1, bgra: vec![v; 4] })
}

fn owner(hwnd: u32) -> Owner {
    Owner { pid: hwnd / 10, exe: format!("app{}.exe", hwnd / 10) }
}

fn shown(icons: &Icons) -> Vec<String> {
    icons.visible(|_| true).into_iter().map(|i| i.tip).collect()
}

#[test]
fn add_change_delete() {
    let mut icons = Icons::default();
    assert!(icons.apply(&add(10, 1), image(1), owner));
    let seen = icons.visible(|_| true);
    assert_eq!((seen[0].exe.as_str(), seen[0].tip.as_str()), ("app1.exe", "tip"));

    // Only real changes are worth a redraw.
    let same = Notify { op: Op::Modify, ..add(10, 1) };
    assert!(!icons.apply(&same, image(1), owner));
    assert!(icons.apply(&same, image(2), owner));
    let tip = Notify { tip: Some("new".into()), ..notify(Op::Modify, 10, 1) };
    assert!(icons.apply(&tip, None, owner));
    assert_eq!(icons.visible(|_| true)[0].image, image(2).unwrap(), "a message without an icon keeps the picture");

    assert!(icons.apply(&notify(Op::Delete, 10, 1), None, owner));
    assert!(!icons.apply(&notify(Op::Delete, 10, 1), None, owner));
    assert!(shown(&icons).is_empty());
}

#[test]
fn hidden_state_follows_its_mask() {
    let mut icons = Icons::default();
    icons.apply(&Notify { state: Some((1, 1)), ..add(10, 1) }, image(1), owner);
    assert!(shown(&icons).is_empty());
    let state = |state, mask| Notify { state: Some((state, mask)), ..notify(Op::Modify, 10, 1) };
    assert!(!icons.apply(&state(0, 2), None, owner), "another bit");
    assert!(icons.apply(&state(0, 1), None, owner));
    assert!(icons.apply(&state(1, 1), None, owner));
    assert!(!icons.apply(&Notify { tip: Some("x".into()), ..notify(Op::Modify, 10, 1) }, None, owner));
}

#[test]
fn needs_a_picture_to_be_visible() {
    let mut icons = Icons::default();
    assert!(!icons.apply(&Notify { icon: None, ..add(10, 1) }, None, owner));
    assert!(icons.apply(&add(10, 1), image(1), owner));
    assert!(!icons.apply(&add(10, 1), None, owner), "an unreadable handle keeps the old picture");
    assert!(icons.apply(&Notify { icon: Some(0), ..add(10, 1) }, None, owner));
}

#[test]
fn version_comes_from_set_version_only() {
    let mut icons = Icons::default();
    icons.apply(&Notify { version: 4, ..add(10, 1) }, image(1), owner);
    assert_eq!(icons.find(None, 10, 1).unwrap().version, 0);
    for (sent, kept) in [(4, 4), (3, 3), (0, 0)] {
        icons.apply(&Notify { version: sent, ..notify(Op::SetVersion, 10, 1) }, None, owner);
        assert_eq!(icons.find(None, 10, 1).unwrap().version, kept);
    }
    // Except for an icon from before we started, where the struct is the only hint.
    icons.apply(&Notify { op: Op::Modify, version: 4, ..add(20, 1) }, image(1), owner);
    assert_eq!(icons.find(None, 20, 1).unwrap().version, 4);
}

#[test]
fn guid_survives_an_app_restart() {
    let mut icons = Icons::default();
    let guid = |hwnd| Notify { guid: Some(77), ..add(hwnd, 0) };
    icons.apply(&guid(10), image(1), owner);
    icons.apply(&Notify { version: 4, guid: Some(77), ..notify(Op::SetVersion, 10, 0) }, None, owner);
    let key = icons.visible(|_| true)[0].key;
    assert!(icons.apply(&guid(20), image(1), owner));
    let seen = icons.visible(|_| true);
    assert_eq!((seen.len(), seen[0].key, seen[0].exe.as_str(), seen[0].version), (1, key, "app2.exe", 0));
}

#[test]
fn guids_keep_icons_of_one_window_apart() {
    let mut icons = Icons::default();
    for guid in [1, 2] {
        icons.apply(&Notify { guid: Some(guid), ..add(10, 0) }, image(1), owner);
    }
    assert_eq!(shown(&icons).len(), 2);
    icons.apply(&Notify { guid: Some(2), ..notify(Op::Delete, 10, 0) }, None, owner);
    assert_eq!(icons.find(None, 10, 0).unwrap().guid, Some(1), "found without its GUID as well");
}

#[test]
fn key_and_order_are_stable() {
    let mut icons = Icons::default();
    for uid in 1..=3 {
        icons.apply(&Notify { tip: Some(uid.to_string()), ..add(10, uid) }, image(1), owner);
    }
    icons.apply(&Notify { tip: Some("1b".into()), ..notify(Op::Modify, 10, 1) }, None, owner);
    assert_eq!(shown(&icons), ["1b", "2", "3"]);
    let key = icons.find(None, 10, 2).unwrap().key;
    icons.apply(&notify(Op::Delete, 10, 2), None, owner);
    icons.apply(&add(10, 2), image(1), owner);
    assert_eq!(icons.find(None, 10, 2).unwrap().key, key);
}

#[test]
fn dead_owners_go_away() {
    let mut icons = Icons::default();
    icons.apply(&add(10, 1), image(1), owner);
    icons.apply(&add(20, 1), image(1), owner);
    assert_eq!(icons.visible(|i| i.hwnd != 10).len(), 1);
    assert!(icons.prune(|i| i.hwnd != 10));
    assert!(!icons.prune(|i| i.hwnd != 10));
    assert_eq!(icons.pids().collect::<Vec<_>>(), [2]);
    assert!(!icons.apply(&add(30, 1), image(1), |_| Owner::default()), "window already gone");
    assert_eq!(shown(&icons).len(), 1);
}

#[test]
fn has_an_upper_limit() {
    let mut icons = Icons::default();
    for uid in 0..1000 {
        icons.apply(&add(10, uid), image(1), owner);
    }
    assert_eq!(shown(&icons).len(), MAX_ICONS);
}
