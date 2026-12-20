//! The desktop lock, windows, synthetic input and process counters.

use cc_core::{Image, PxRect, shot};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_LWIN,
};
pub use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_ESCAPE, VK_LEFT, VK_N, VK_RIGHT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PWSTR, w};

fn target() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target")
}

/// Only one agent at a time may disturb the desktop, and for at most a minute.
pub struct DesktopLock;

impl DesktopLock {
    pub fn take() -> DesktopLock {
        let path = target().join("live-desktop.lock");
        let mut tries = 0;
        while std::fs::create_dir(&path).is_err() {
            tries += 1;
            if tries > 100 {
                eprintln!("someone else holds the desktop lock");
                std::process::exit(3);
            }
            sleep(Duration::from_secs(1));
        }
        std::thread::spawn(|| {
            sleep(Duration::from_secs(58));
            eprintln!("out of time");
            drop(DesktopLock);
            std::process::exit(2);
        });
        DesktopLock
    }
}

impl Drop for DesktopLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(target().join("live-desktop.lock"));
    }
}

/// Our visible panels, as numbers because handles cannot cross threads.
pub fn panels() -> Vec<isize> {
    let mut found = Vec::new();
    let mut last = None;
    while let Ok(hwnd) = unsafe { FindWindowExW(None, last, w!("CommandCenterSurface"), None) } {
        last = Some(hwnd);
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == std::process::id() && unsafe { IsWindowVisible(hwnd) }.as_bool() {
            found.push(hwnd.0 as isize);
        }
    }
    found
}

fn hwnd(window: isize) -> HWND {
    HWND(window as *mut _)
}

pub fn rect(window: isize) -> PxRect {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd(window), &mut r) };
    r.into()
}

pub fn foreground() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

pub fn activate(window: isize) {
    let _ = unsafe { SetForegroundWindow(hwnd(window)) };
}

pub fn close_window(window: isize) {
    let _ = unsafe { PostMessageW(Some(hwnd(window)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

/// The Settings app, which lives inside a frame window.
pub fn settings_window() -> Option<isize> {
    let frame = unsafe { FindWindowExW(None, None, w!("ApplicationFrameWindow"), w!("Settings")) }.ok()?;
    unsafe { IsWindowVisible(frame) }.as_bool().then_some(frame.0 as isize)
}

// Messages go straight to our own window. Posted ones are handled before real input, so a batch cannot mix with
// what the user does with the mouse.

fn post(window: isize, message: u32, (x, y): (f32, f32)) {
    let at = (x as i32 & 0xffff) | ((y as i32) << 16);
    let _ = unsafe { PostMessageW(Some(hwnd(window)), message, WPARAM(0), LPARAM(at as isize)) };
}

pub fn click(window: isize, x: f32, y: f32) {
    for message in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
        post(window, message, (x, y));
    }
}

pub fn drag(window: isize, from: (f32, f32), to: (f32, f32)) {
    post(window, WM_LBUTTONDOWN, from);
    post(window, WM_MOUSEMOVE, to);
    post(window, WM_LBUTTONUP, to);
}

pub fn key(window: isize, key: VIRTUAL_KEY) {
    let _ = unsafe { PostMessageW(Some(hwnd(window)), WM_KEYDOWN, WPARAM(key.0 as usize), LPARAM(0)) };
}

/// Win plus `key`, as if pressed on the keyboard.
pub fn press(key: VIRTUAL_KEY) {
    let input = |vk: VIRTUAL_KEY, up: bool| {
        let mut flags = if up { KEYEVENTF_KEYUP } else { Default::default() };
        if vk == VK_LWIN {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() } },
        }
    };
    let keys = [input(VK_LWIN, false), input(key, false), input(key, true), input(VK_LWIN, true)];
    unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
}

/// Presses Win+N and Win+A twice each, and tells which program came to the front in between.
pub fn stock_panels() -> String {
    let mut seen = Vec::new();
    for (name, vk) in [("Win+N", VK_N), ("Win+A", VK_A)] {
        let before = foreground();
        press(vk);
        for _ in 0..40 {
            sleep(Duration::from_millis(50));
            if foreground() != before && foreground() != 0 {
                break;
            }
        }
        sleep(Duration::from_millis(400));
        let opened = foreground();
        let who = if opened == before { "NOTHING".into() } else { program(opened) };
        if opened != before {
            press(vk);
            sleep(Duration::from_millis(600));
        }
        let closed = foreground() != opened;
        seen.push(format!("{name} opens {who}{}", if closed { ", again closes it" } else { "" }));
    }
    seen.join("; ")
}

pub fn program(window: isize) -> String {
    let mut name = [0u16; 260];
    let mut len = name.len() as u32;
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd(window), Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return "?".into() };
        let _ = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
    }
    let path = String::from_utf16_lossy(&name[..len as usize]);
    path.rsplit('\\').next().unwrap_or_default().to_string()
}

pub fn usage() -> String {
    unsafe {
        let process = GetCurrentProcess();
        let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of_val(&m) as u32;
        let _ = GetProcessMemoryInfo(process, (&raw mut m).cast(), size);
        let mut handles = 0;
        let _ = GetProcessHandleCount(process, &mut handles);
        let (gdi, user) = (GetGuiResources(process, GR_GDIOBJECTS), GetGuiResources(process, GR_USEROBJECTS));
        let private = m.PrivateUsage as f32 / 1048576.0;
        format!("{private:5.1} MB, {handles} handles, {gdi} GDI, {user} user, {} threads", threads())
    }
}

unsafe fn threads() -> usize {
    let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) else { return 0 };
    let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
    let (mut count, mut more) = (0, Thread32First(list, &mut entry).is_ok());
    while more {
        count += usize::from(entry.th32OwnerProcessID == std::process::id());
        more = Thread32Next(list, &mut entry).is_ok();
    }
    let _ = CloseHandle(list);
    count
}

/// What is on the screen where `window` is. The panel is opaque, so nothing else gets in but its round corners.
pub fn save_screen(window: isize, file: &str) {
    let r = rect(window);
    let mut image = Image { w: r.w as u32, h: r.h as u32, bgra: vec![0; (r.w * r.h * 4) as usize] };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, r.w, r.h);
        let before = SelectObject(memory, bitmap.into());
        let _ = BitBlt(memory, 0, 0, r.w, r.h, Some(screen), r.x, r.y, SRCCOPY);
        SelectObject(memory, before);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: r.w,
                biHeight: -r.h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let bits = image.bgra.as_mut_ptr().cast();
        GetDIBits(memory, bitmap, 0, r.h as u32, Some(bits), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
    }
    image.bgra.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    let _ = shot::write_png(&target().join("shots").join(file), &image);
}
