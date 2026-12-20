use super::*;

/// A complete message as shell32 sends it: 8 bytes, then the 956 bytes of the 32-bit NOTIFYICONDATAW.
fn message(op: u32, flags: u32) -> Vec<u8> {
    let mut b = vec![0u8; 8 + 956];
    put(&mut b, 0, SIGNATURE);
    put(&mut b, 4, op);
    put(&mut b, 8, 956);
    put(&mut b, 12, 0x0002_045E);
    put(&mut b, 16, 7);
    put(&mut b, 20, flags);
    put(&mut b, 24, 0x8001);
    put(&mut b, 28, 0xFFFF_8ABC);
    text(&mut b, 32, "Tip ✓\r\nline 2");
    put(&mut b, 288, 1);
    put(&mut b, 292, 3);
    text(&mut b, 296, "balloon");
    put(&mut b, 808, 4);
    b[944..960].copy_from_slice(&0x1122_3344_5566u128.to_le_bytes());
    b
}

fn put(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn text(b: &mut [u8], at: usize, s: &str) {
    for (i, unit) in s.encode_utf16().enumerate() {
        b[at + i * 2..at + i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
}

#[test]
fn reads_every_field() {
    let n = parse_notify(&message(0, 0x2F)).unwrap();
    let expected = Notify {
        op: Op::Add,
        hwnd: 0x0002_045E,
        uid: 7,
        guid: Some(0x1122_3344_5566),
        callback: Some(0x8001),
        icon: Some(0xFFFF_8ABC),
        tip: Some("Tip ✓\nline 2".into()),
        state: Some((1, 3)),
        version: 4,
    };
    assert_eq!(n, expected);
}

#[test]
fn ignores_fields_without_their_flag() {
    let n = parse_notify(&message(1, 0)).unwrap();
    assert_eq!((n.op, n.guid, n.callback, n.icon, n.tip, n.state), (Op::Modify, None, None, None, None, None));
}

#[test]
fn knows_the_operations() {
    let ops: Vec<_> = (0..6).map(|op| parse_notify(&message(op, 0)).map(|n| n.op)).collect();
    use Op::*;
    assert_eq!(ops, [Some(Add), Some(Modify), Some(Delete), Some(SetFocus), Some(SetVersion), None]);
}

#[test]
fn every_length_is_safe() {
    let full = message(0, 0xFF);
    for len in 0..=full.len() {
        let parsed = parse_notify(&full[..len]);
        // The window, number and flags are the least a message needs.
        assert_eq!(parsed.is_some(), len >= 24, "{len} bytes");
        let _ = (as_modify(&full[..len]), parse_rect(&full[..len]));
    }
}

#[test]
fn old_short_structures_lose_only_late_fields() {
    // NOTIFYICONDATA version 1 ends after a tip of 64 characters.
    let n = parse_notify(&message(0, 0x2F)[..8 + 152]).unwrap();
    assert_eq!(n.tip.as_deref(), Some("Tip ✓\nline 2"));
    assert_eq!((n.icon, n.state, n.guid, n.version), (Some(0xFFFF_8ABC), None, None, 0));
}

#[test]
fn tip_without_terminator_stops_at_its_end() {
    let mut b = message(0, 0x04);
    b[32..288].fill(b'A');
    assert_eq!(parse_notify(&b).unwrap().tip.unwrap().encode_utf16().count(), 128);
}

#[test]
fn rejects_other_data() {
    let mut b = message(0, 0);
    put(&mut b, 0, 0x1234);
    assert_eq!(parse_notify(&b), None);
    assert_eq!(parse_rect(&b), None);
}

#[test]
fn modify_keeps_everything_but_the_balloon() {
    let add = message(0, 0x17);
    let modify = as_modify(&add).unwrap();
    assert_eq!(u32_at(&modify, 20), Some(0x07));
    let (mut a, m) = (parse_notify(&add).unwrap(), parse_notify(&modify).unwrap());
    assert_eq!(m.op, Op::Modify);
    a.op = Op::Modify;
    assert_eq!(a, m);
}

#[test]
fn reads_rect_queries() {
    let mut b = vec![0u8; 40];
    for (at, v) in [(0, SIGNATURE), (4, 2), (8, 40), (16, 0x2045E), (20, 7)] {
        put(&mut b, at, v);
    }
    assert_eq!(parse_rect(&b), Some(RectQuery { size: true, hwnd: 0x2045E, uid: 7, guid: None }));
    put(&mut b, 4, 1);
    b[24] = 9;
    assert_eq!(parse_rect(&b), Some(RectQuery { size: false, hwnd: 0x2045E, uid: 7, guid: Some(9) }));
    put(&mut b, 4, 3);
    assert_eq!(parse_rect(&b), None);
}

#[test]
fn app_bar_calls_get_other_memory() {
    let mut b = vec![0u8; 64];
    for (at, v) in [(0, 40), (4, 0x2045E), (40, 3), (48, 0x1122_3344), (52, 0x55), (56, 7)] {
        put(&mut b, at, v);
    }
    let call = app_bar_call(&b).unwrap();
    assert_eq!((call.hwnd, call.memory), (0x2045E, 0x55_1122_3344));
    let new = call.with_memory(0x1234, 9);
    assert_eq!((u32_at(&new, 48), u32_at(&new, 52), u32_at(&new, 56)), (Some(0x1234), Some(0), Some(9)));
    assert_eq!((&new[..48], &new[60..]), (&b[..48], &b[60..]));
    assert!(app_bar_call(&b[..56]).is_none());
}
