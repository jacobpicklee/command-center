//! Keys, the mouse, windows and the other two processes, seen from outside.

use super::{Outcome, wait};
use cc_core::{Image, shot};
use std::io::{BufRead, Write};
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GR_GDIOBJECTS, GR_USEROBJECTS, GetGuiResources, GetProcessHandleCount};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

/// What `cc-shell` puts on the keys it sends itself. Its hook lets them pass without a look.
const MARK: usize = 0x6363_4B59;

pub struct Px {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// This program once more, in another role.
pub struct Child {
    process: std::process::Child,
    /// Closing it ends the process.
    input: Option<ChildStdin>,
    lines: Receiver<String>,
}

impl Child {
    pub fn start(args: &[&str]) -> Outcome<Child> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut command = Command::new(exe);
        command.args(args).stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut process = command.spawn().map_err(|e| e.to_string())?;
        let (input, output) = (process.stdin.take(), process.stdout.take());
        let (send, lines) = channel();
        std::thread::spawn(move || {
            for line in output.into_iter().flat_map(|o| std::io::BufReader::new(o).lines()).map_while(|l| l.ok()) {
                let _ = send.send(line);
            }
        });
        let child = Child { process, input, lines };
        child.wait_for("ready", 5000)?;
        Ok(child)
    }

    pub fn pid(&self) -> u32 {
        self.process.id()
    }

    pub fn tell(&mut self, line: &str) -> Outcome {
        let input = self.input.as_mut().ok_or("no way to tell the other process")?;
        writeln!(input, "{line}").map_err(|e| e.to_string())
    }

    pub fn said(&self) -> Vec<String> {
        self.lines.try_iter().collect()
    }

    pub fn wait_for(&self, line: &str, ms: u64) -> Outcome {
        loop {
            match self.lines.recv_timeout(Duration::from_millis(ms)) {
                Ok(l) if l == line => return Ok(()),
                Ok(_) => {}
                Err(_) => return Err(format!("the other process never said \"{line}\"")),
            }
        }
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.input = None;
        for _ in 0..100 {
            if matches!(self.process.try_wait(), Ok(Some(_))) {
                return;
            }
            wait(20);
        }
        println!("one process had to be killed");
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// Counts keys and mouse events that no program sent. Which ones they are, it does not look at.
pub fn watch_for_people() {
    unsafe extern "system" fn on_key(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let key = unsafe { (lp.0 as *const KBDLLHOOKSTRUCT).as_ref() };
        if code >= 0 && key.is_some_and(|k| !k.flags.contains(LLKHF_INJECTED)) {
            PEOPLE.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { CallNextHookEx(None, code, wp, lp) }
    }
    unsafe extern "system" fn on_mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let event = unsafe { (lp.0 as *const MSLLHOOKSTRUCT).as_ref() };
        if code >= 0 && event.is_some_and(|e| e.flags & LLMHF_INJECTED == 0) {
            PEOPLE.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { CallNextHookEx(None, code, wp, lp) }
    }
    std::thread::spawn(|| unsafe {
        let _keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0);
        let _mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {}
    });
}

static PEOPLE: AtomicUsize = AtomicUsize::new(0);

pub fn people() -> usize {
    PEOPLE.load(Ordering::Relaxed)
}

/// The window and the pointer as somebody left them.
pub struct Home(HWND, (i32, i32));

impl Home {
    pub fn here() -> Home {
        let mut at = POINT::default();
        let _ = unsafe { GetCursorPos(&mut at) };
        Home(in_front(), (at.x, at.y))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        move_to(self.1);
        let _ = unsafe { SetForegroundWindow(self.0) };
    }
}

pub fn see_real_pixels() {
    // Pictures are written with COM.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// As a keyboard sends it.
pub fn key(vk: u16, down: bool) {
    send_key(vk, down, 0);
}

pub fn key_unseen(vk: u16, down: bool) {
    send_key(vk, down, MARK);
}

fn send_key(vk: u16, down: bool, extra: usize) {
    let mut flags = if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
    if (0x21..=0x2E).contains(&vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    let scan = unsafe { MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC) } as u16;
    let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, dwExtraInfo: extra, ..Default::default() };
    send(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } });
}

fn send(input: INPUT) {
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}

fn send_mouse(dx: i32, dy: i32, flags: MOUSE_EVENT_FLAGS) {
    let mi = MOUSEINPUT { dx, dy, dwFlags: flags, ..Default::default() };
    send(INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } });
}

pub fn move_to((x, y): (i32, i32)) {
    let _ = unsafe { SetCursorPos(x, y) };
    // Windows tells the window below only about real movement.
    send_mouse(0, 0, MOUSEEVENTF_MOVE);
}

pub fn click() {
    send_mouse(0, 0, MOUSEEVENTF_LEFTDOWN);
    wait(20);
    send_mouse(0, 0, MOUSEEVENTF_LEFTUP);
}

pub fn is_down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk.into()) < 0 }
}

pub fn in_front() -> HWND {
    unsafe { GetForegroundWindow() }
}

pub fn under((x, y): (i32, i32)) -> HWND {
    unsafe { WindowFromPoint(POINT { x, y }) }
}

pub fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

pub fn class_of(hwnd: HWND) -> String {
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(hwnd, &mut name) }.max(0) as usize;
    String::from_utf16_lossy(name.get(..length).unwrap_or_default())
}

pub fn find(title: &str) -> Option<HWND> {
    unsafe { FindWindowW(PCWSTR::null(), &HSTRING::from(title)) }.ok()
}

pub fn is_minimized(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd) }.as_bool()
}

/// Without the invisible borders.
fn frame(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    let size = size_of::<RECT>() as u32;
    unsafe { DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size) }.ok()?;
    Some(r)
}

pub fn aspect(hwnd: HWND) -> Option<f32> {
    frame(hwnd).map(|r| (r.right - r.left) as f32 / (r.bottom - r.top) as f32)
}

/// A place in the window near its bottom left.
pub fn corner(hwnd: HWND) -> Option<(i32, i32)> {
    frame(hwnd).map(|r| (r.left + 12, r.bottom - 12))
}

/// The switcher's panel, if it is up.
pub fn panel_of(pid: u32) -> Option<Px> {
    let mut last = None;
    while let Ok(hwnd) = unsafe { FindWindowExW(None, last, w!("CommandCenterSurface"), None) } {
        last = Some(hwnd);
        let mut r = RECT::default();
        if pid_of(hwnd) == pid && unsafe { IsWindowVisible(hwnd).as_bool() && GetWindowRect(hwnd, &mut r).is_ok() } {
            return Some(Px { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top });
        }
    }
    None
}

pub fn usage(of: &Child) -> String {
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let mut handles = 0;
    let process = HANDLE(of.process.as_raw_handle());
    let (gdi, user) = unsafe {
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let _ = K32GetProcessMemoryInfo(process, (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(), size);
        let _ = GetProcessHandleCount(process, &mut handles);
        (GetGuiResources(process, GR_GDIOBJECTS), GetGuiResources(process, GR_USEROBJECTS))
    };
    let mb = memory.PrivateUsage as f64 / (1024.0 * 1024.0);
    format!("{mb:.2} MB private, {handles} handles, {gdi} GDI, {user} USER")
}

/// What is on the screen there, previews included.
pub fn save_picture(at: Px, name: &str) -> Outcome {
    let mut bgra = vec![0u8; (at.w * at.h * 4) as usize];
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, at.w, at.h);
        let before = SelectObject(memory, bitmap.into());
        let _ = BitBlt(memory, 0, 0, at.w, at.h, Some(screen), at.x, at.y, SRCCOPY);
        SelectObject(memory, before);
        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: at.w,
            biHeight: -at.h,
            biPlanes: 1,
            biBitCount: 32,
            ..info.bmiHeader
        };
        GetDIBits(memory, bitmap, 0, at.h as u32, Some(bgra.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
    }
    bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots").join(format!("{name}.png"));
    let image = Image { w: at.w as u32, h: at.h as u32, bgra };
    shot::write_png(&path, &image).map_err(|e| e.to_string())
}
