//! The process with the windows to switch between. It says when one of them gets a key or a menu.

use std::collections::HashMap;
use std::sync::mpsc::channel;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_MOUSE, SendInput};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR};

pub const TITLE: &str = "cc-switcher test ";
pub const COLORS: [&str; 4] = ["red", "green", "blue", "yellow"];

pub fn title(name: &str) -> String {
    format!("{TITLE}{name}")
}

unsafe extern "system" fn procedure(hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Alt, Shift and the harmless key that keeps menus closed are meant to arrive.
    let expected = matches!(wp.0, 0x10 | 0x12 | 0xA0 | 0xA4 | 0xE8);
    match m {
        WM_KEYDOWN | WM_SYSKEYDOWN if !expected => println!("key {:#x}", wp.0),
        WM_ENTERMENULOOP => println!("menu"),
        WM_DESTROY => println!("closed"),
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, m, wp, lp) }
}

fn open(name: &str, i: i32, show: SHOW_WINDOW_CMD) -> Option<HWND> {
    // Different shapes, near the corner of the main monitor so that the panel leaves some of each visible.
    let (color, w, h) = match name {
        "red" => (0x3030C0, 900, 600),
        "green" => (0x40A040, 500, 640),
        "blue" => (0xC06030, 1000, 500),
        "yellow" => (0x30B0D0, 640, 480),
        _ => (0x806080, 600, 400),
    };
    unsafe {
        let class = HSTRING::from(format!("CcSwitcherTest{name}"));
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            lpszClassName: PCWSTR(class.as_ptr()),
            hbrBackground: CreateSolidBrush(COLORREF(color)),
            hCursor: LoadCursorW(None, IDC_ARROW).ok()?,
            hIcon: LoadIconW(None, IDI_APPLICATION).ok()?,
            ..Default::default()
        });
        let (style, at) = (WS_OVERLAPPEDWINDOW, 10 + 24 * (i % 12));
        let none = Default::default();
        let title = HSTRING::from(title(name));
        let hwnd = CreateWindowExW(none, &class, &title, style, at, at, w, h, None, None, None, None).ok()?;
        let _ = ShowWindow(hwnd, show);
        Some(hwnd)
    }
}

struct Windows {
    open: HashMap<String, HWND>,
    before: RECT,
}

impl Windows {
    fn command(&mut self, line: &str) {
        let (what, name) = line.split_once(' ').unwrap_or((line, ""));
        let hwnd = self.open.get(name).copied();
        unsafe {
            match (what, hwnd) {
                ("front", Some(hwnd)) => {
                    // Windows refuses unless this process had the last input, so send an empty one.
                    let nothing = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
                    SendInput(&[nothing], size_of::<INPUT>() as i32);
                    if IsIconic(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(hwnd);
                }
                ("minimize", Some(hwnd)) => _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE),
                ("close", Some(hwnd)) => _ = DestroyWindow(hwnd),
                ("fullscreen", Some(hwnd)) => {
                    let _ = GetWindowRect(hwnd, &mut self.before);
                    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                    let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
                    SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE).0 as isize);
                    place(hwnd, info.rcMonitor);
                }
                ("restore", Some(hwnd)) => {
                    SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_OVERLAPPEDWINDOW | WS_VISIBLE).0 as isize);
                    place(hwnd, self.before);
                }
                ("spare", _) => self.add("spare", 5, SW_SHOWNOACTIVATE),
                // Never shown, so Windows has no picture of it.
                ("asleep", _) => self.add("asleep", 6, SW_SHOWMINNOACTIVE),
                ("many", _) => {
                    let count = name.parse().unwrap_or(0);
                    (0..count).for_each(|i| self.add(&format!("more {i}"), i, SW_SHOWNOACTIVATE));
                    println!("many");
                }
                ("few", _) => {
                    self.open.iter().filter(|(n, _)| n.starts_with("more")).for_each(|(_, &h)| _ = DestroyWindow(h));
                    println!("few");
                }
                _ => {}
            }
        }
    }

    fn add(&mut self, name: &str, i: i32, show: SHOW_WINDOW_CMD) {
        if let Some(hwnd) = open(name, i, show) {
            self.open.insert(name.to_owned(), hwnd);
        }
    }
}

fn place(hwnd: HWND, r: RECT) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let _ = unsafe { SetWindowPos(hwnd, None, r.left, r.top, w, h, SWP_NOZORDER | SWP_FRAMECHANGED) };
}

/// Ends with the one that started it.
pub fn run() -> Result<(), String> {
    super::see_real_pixels();
    let mut windows = Windows { open: HashMap::new(), before: RECT::default() };
    for (i, name) in COLORS.iter().enumerate() {
        windows.add(name, i as i32, SW_SHOWNOACTIVATE);
    }
    let (tell, lines) = channel::<String>();
    let thread = unsafe { GetCurrentThreadId() };
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(|l| l.ok()) {
            let _ = tell.send(line);
            let _ = unsafe { PostThreadMessageW(thread, WM_APP, WPARAM(0), LPARAM(0)) };
        }
        let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    });
    println!("ready");
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        lines.try_iter().for_each(|l| windows.command(&l));
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}
