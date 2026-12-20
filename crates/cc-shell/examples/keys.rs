//! `keys <seconds>`  claims Win, Win+A and Win+N and prints what arrives
//! `keys --test`     checks the same with synthetic Win keys; opens stock Start three times
//! `keys --die`      claims, presses Win and ends without releasing it

use cc_base::from_wide;
use cc_shell::keys::{Claim, Combo, claim, send_native};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    TerminateProcess,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow};
use windows::core::{Owned, PWSTR, Result};

const ALL: [Combo; 3] = [Combo::WinTap, Combo::WinA, Combo::WinN];

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("--test") => test(),
        Some("--die") => {
            let _claim = claim(&ALL, Arc::new(|_| {}))?;
            key(VK_LWIN, true);
            unsafe { TerminateProcess(GetCurrentProcess(), 1) }
        }
        seconds => {
            let _claim = claim(&ALL, Arc::new(|combo| println!("{combo:?}")))?;
            println!("claimed");
            wait(1000 * seconds.and_then(|s| s.parse().ok()).unwrap_or(10));
            Ok(())
        }
    }
}

struct Test {
    /// The window the user was in.
    home: HWND,
    fired: Arc<Mutex<Vec<Combo>>>,
    failed: i32,
}

impl Test {
    fn claim(&self, combos: &[Combo]) -> Result<Claim> {
        let fired = self.fired.clone();
        claim(combos, Arc::new(move |c| fired.lock().unwrap().push(c)))
    }

    /// Compares what fired, and which program came to the front, with what should have happened.
    fn expect(&mut self, what: &str, combos: &[Combo], front: Front) {
        wait(600);
        let fired = std::mem::take(&mut *self.fired.lock().unwrap());
        let (program, down) = (foreground(), keys_down());
        let moved = unsafe { GetForegroundWindow() } != self.home;
        let right_front = match front {
            Front::Same => !moved,
            Front::Start => program.starts_with("StartMenu") || program.starts_with("SearchHost"),
            Front::Taskbar => program == "explorer.exe",
        };
        let ok = fired == combos && right_front && down.is_empty();
        self.failed += !ok as i32;
        let word = if ok { "ok  " } else { "FAIL" };
        println!("{word} {what}: fired {fired:?}, in front {program}, keys down {down:?}");
        if moved {
            self.go_home();
        }
    }

    /// Win+B moves the focus to the taskbar, which also closes Start. From there we may pass it on.
    fn go_home(&self) {
        press(&[VK_LWIN, VK_B]);
        wait(300);
        let back = unsafe { SetForegroundWindow(self.home) }.as_bool();
        wait(200);
        assert!(back && unsafe { GetForegroundWindow() } == self.home, "focus not given back");
    }
}

enum Front {
    Same,
    Start,
    Taskbar,
}

fn test() -> Result<()> {
    assert!(keys_down().is_empty(), "someone is typing");
    let mut t = Test { home: unsafe { GetForegroundWindow() }, fired: Default::default(), failed: 0 };

    let all = t.claim(&ALL)?;
    press(&[VK_LWIN]);
    t.expect("left Win tap", &[Combo::WinTap], Front::Same);
    press(&[VK_RWIN]);
    t.expect("right Win tap", &[Combo::WinTap], Front::Same);
    for _ in 0..5 {
        key(VK_LWIN, true);
        wait(30);
    }
    key(VK_LWIN, false);
    t.expect("held Win, repeating", &[Combo::WinTap], Front::Same);
    press(&[VK_LWIN, VK_A]);
    t.expect("Win+A", &[Combo::WinA], Front::Same);
    press(&[VK_LWIN, VK_N]);
    t.expect("Win+N", &[Combo::WinN], Front::Same);
    press(&[VK_LWIN, VK_B]);
    t.expect("Win+B reaches Windows", &[], Front::Taskbar);

    let newer = t.claim(&[Combo::WinN])?;
    press(&[VK_LWIN, VK_N]);
    t.expect("two claims, one call", &[Combo::WinN], Front::Same);
    drop(newer);
    press(&[VK_LWIN, VK_N]);
    t.expect("older claim gets it back", &[Combo::WinN], Front::Same);

    send_native(Combo::WinTap);
    t.expect("send_native while claimed", &[], Front::Start);
    key(VK_LWIN, true);
    wait(50);
    drop(all);
    key(VK_LWIN, false);
    t.expect("claim dropped while Win is down", &[], Front::Start);
    let only_a = t.claim(&[Combo::WinA])?;
    press(&[VK_LWIN]);
    t.expect("Win is stock when only Win+A is claimed", &[], Front::Start);
    drop(only_a);

    println!("{} failed", t.failed);
    std::process::exit(t.failed);
}

/// Presses the keys in order and releases them in reverse, like fingers do.
fn press(keys: &[VIRTUAL_KEY]) {
    keys.iter().for_each(|&k| key(k, true));
    keys.iter().rev().for_each(|&k| key(k, false));
}

/// Not marked as ours, so the hook treats it like a real key.
fn key(vk: VIRTUAL_KEY, down: bool) {
    let mut flags = if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
    if matches!(vk, VK_LWIN | VK_RWIN) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    let ki = KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() };
    let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } };
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}

fn keys_down() -> Vec<u16> {
    let keys = [VK_LWIN, VK_RWIN, VK_CONTROL, VK_SHIFT, VK_MENU, VK_A, VK_B, VK_N, VIRTUAL_KEY(0xE8)];
    keys.iter().map(|k| k.0).filter(|&k| unsafe { GetAsyncKeyState(k as i32) } < 0).collect()
}

fn foreground() -> String {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return "?".into() };
        let (process, mut buf, mut len) = (Owned::new(process), [0u16; 512], 512);
        let _ = QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        from_wide(&buf).rsplit('\\').next().unwrap_or_default().to_string()
    }
}

fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}
