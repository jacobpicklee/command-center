//! What `live` needs from Windows: finding its own bars, clicking them, pictures, measurements, and a tray
//! icon and a fullscreen window of its own to test with.

use cc_core::{Image, PxRect, shot};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Result, w};

pub fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

// Measuring.

pub struct Usage {
    pub private_kb: usize,
    pub cpu_ms: f64,
    pub handles: u32,
    pub gdi: u32,
    pub user: u32,
}

pub fn usage() -> Usage {
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let [mut t0, mut t1, mut kernel, mut user] = [FILETIME::default(); 4];
    let mut handles = 0;
    unsafe {
        let me = GetCurrentProcess();
        let _ = GetProcessMemoryInfo(me, (&raw mut m).cast(), size_of_val(&m) as u32);
        let _ = GetProcessTimes(me, &mut t0, &mut t1, &mut kernel, &mut user);
        let _ = GetProcessHandleCount(me, &mut handles);
        let ms = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 10_000.0;
        Usage {
            private_kb: m.PrivateUsage / 1024,
            cpu_ms: ms(kernel) + ms(user),
            handles,
            gdi: GetGuiResources(me, GR_GDIOBJECTS),
            user: GetGuiResources(me, GR_USEROBJECTS),
        }
    }
}

// Our own windows.

/// Every visible window of ours with this class, topmost first.
pub fn windows_of(class: &str) -> Vec<(HWND, PxRect)> {
    unsafe extern "system" fn add(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe { &mut *(list.0 as *mut Vec<HWND>) }.push(hwnd);
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut all as isize)) };
    all.retain(|h| unsafe {
        let (mut pid, mut name) = (0, [0u16; 64]);
        GetWindowThreadProcessId(*h, Some(&mut pid));
        let n = GetClassNameW(*h, &mut name).max(0) as usize;
        pid == std::process::id() && String::from_utf16_lossy(&name[..n]) == class && IsWindowVisible(*h).as_bool()
    });
    let rect = |h: HWND| {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(h, &mut r) };
        r.into()
    };
    all.into_iter().map(|h| (h, rect(h))).collect()
}

/// The bars from left to right.
pub fn bars() -> Vec<(HWND, PxRect)> {
    let mut bars = windows_of("CommandCenterSurface");
    bars.retain(|b| b.1.h == 46);
    bars.sort_by_key(|b| b.1.x);
    bars
}

pub fn post(hwnd: HWND, msg: u32, w: usize, x: i32, y: i32) {
    let at = (x as u32 & 0xffff) | (y as u32) << 16;
    let _ = unsafe { PostMessageW(Some(hwnd), msg, WPARAM(w), LPARAM(at as i32 as isize)) };
}

/// A click that never goes through the real mouse.
pub fn posted_click(hwnd: HWND, x: i32, y: i32) {
    post(hwnd, WM_LBUTTONDOWN, 1, x, y);
    post(hwnd, WM_LBUTTONUP, 0, x, y);
}

pub fn posted_middle_click(hwnd: HWND, x: i32, y: i32) {
    post(hwnd, WM_MBUTTONDOWN, 0x10, x, y);
    post(hwnd, WM_MBUTTONUP, 0, x, y);
}

/// Is `a` above `b`?
pub fn above(a: HWND, b: HWND) -> bool {
    let mut next = Some(a);
    while let Some(h) = next {
        if h == b {
            return true;
        }
        next = unsafe { GetWindow(h, GW_HWNDNEXT) }.ok();
    }
    false
}

// The real mouse, put back where it was when dropped.

pub struct Mouse(POINT);

impl Mouse {
    pub fn take() -> Mouse {
        let mut at = POINT::default();
        let _ = unsafe { GetCursorPos(&mut at) };
        Mouse(at)
    }
    pub fn go(&self, x: i32, y: i32) {
        let _ = unsafe { SetCursorPos(x, y) };
        pause(60);
    }
    pub fn click(&self, down: MOUSE_EVENT_FLAGS, up: MOUSE_EVENT_FLAGS) {
        for flags in [down, up] {
            let mut input = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
            input.Anonymous.mi = MOUSEINPUT { dwFlags: flags, ..Default::default() };
            unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
            pause(40);
        }
    }
}

impl Drop for Mouse {
    fn drop(&mut self) {
        let _ = unsafe { SetCursorPos(self.0.x, self.0.y) };
    }
}

/// Saves what is on the screen.
pub fn capture(path: &Path, r: PxRect) {
    let mut bgra = vec![0u8; (r.w * r.h * 4) as usize];
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: r.w,
        biHeight: -r.h,
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    let mut info = BITMAPINFO { bmiHeader: header, ..Default::default() };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, r.w, r.h);
        let old = SelectObject(dc, bitmap.into());
        let _ = BitBlt(dc, 0, 0, r.w, r.h, Some(screen), r.x, r.y, SRCCOPY | CAPTUREBLT);
        SelectObject(dc, old);
        GetDIBits(dc, bitmap, 0, r.h as u32, Some(bgra.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
    }
    bgra.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    let image = Image { w: r.w as u32, h: r.h as u32, bgra };
    if let Err(e) = shot::write_png(path, &image) {
        println!("no picture {}: {e}", path.display());
    }
}

fn pump() {
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        unsafe { DispatchMessageW(&msg) };
    }
}

fn make_window(proc: WNDPROC, ex: WINDOW_EX_STYLE, r: PxRect) -> Result<HWND> {
    unsafe {
        let class = WNDCLASSW { lpfnWndProc: proc, lpszClassName: w!("cc_topbar_live"), ..Default::default() };
        RegisterClassW(&class);
        let title = w!("cc-topbar test");
        CreateWindowExW(ex, w!("cc_topbar_live"), title, WS_POPUP, r.x, r.y, r.w, r.h, None, None, None, None)
    }
}

/// Takes the name of the class `cc_tray` needs, so it cannot start in this process.
pub fn block_tray() {
    let class =
        WNDCLASSW { lpfnWndProc: Some(fullscreen_proc), lpszClassName: w!("Shell_TrayWnd"), ..Default::default() };
    unsafe { RegisterClassW(&class) };
}

// A fullscreen window.

pub struct Fullscreen(pub HWND);

impl Fullscreen {
    /// Covers `r` and takes the focus, like a game.
    pub fn open(r: PxRect) -> Fullscreen {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let hwnd = make_window(Some(fullscreen_proc), WS_EX_APPWINDOW, r).unwrap();
            let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
            take_focus(hwnd);
            tx.send(hwnd.0 as isize).unwrap();
            pump();
        });
        Fullscreen(HWND(rx.recv().unwrap() as *mut _))
    }
    pub fn focus(&self) {
        post(self.0, WM_APP, 0, 0, 0);
    }
    pub fn in_front(&self) -> bool {
        unsafe { GetForegroundWindow() == self.0 }
    }
}

/// From the thread that owns the window, or Windows may refuse.
fn take_focus(hwnd: HWND) {
    unsafe {
        SendInput(&[INPUT { r#type: INPUT_MOUSE, ..Default::default() }], size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(hwnd);
    }
}

impl Drop for Fullscreen {
    fn drop(&mut self) {
        let _ = unsafe { PostMessageW(Some(self.0), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        pause(300);
    }
}

unsafe extern "system" fn fullscreen_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_APP => take_focus(hwnd),
        WM_DESTROY => PostQuitMessage(0),
        WM_ERASEBKGND => return LRESULT(1),
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}

// A tray icon, in a process of its own.

const CALLBACK: u32 = WM_APP + 1;

/// Shows an icon until killed or 60 s have passed. Its picture and tip change every second, and it opens a
/// menu on a right click, the way apps are told to. Prints what it hears.
pub fn tray_app() -> Result<()> {
    let hwnd = make_window(Some(tray_proc), WS_EX_TOOLWINDOW, PxRect::default())?;
    let _ = unsafe { Shell_NotifyIconW(NIM_ADD, &icon_data(hwnd, 0)) };
    unsafe { SetTimer(Some(hwnd), 1, 1000, None) };
    pump();
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd, 0)) };
    Ok(())
}

fn icon_data(hwnd: HWND, n: usize) -> NOTIFYICONDATAW {
    let icon = if n.is_multiple_of(2) { IDI_INFORMATION } else { IDI_WARNING };
    let mut d = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: CALLBACK,
        hIcon: unsafe { LoadIconW(None, icon) }.unwrap_or_default(),
        ..Default::default()
    };
    for (to, from) in d.szTip.iter_mut().zip(format!("cc-topbar test\nsecond {n}").encode_utf16()) {
        *to = from;
    }
    d
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    static SECONDS: AtomicUsize = AtomicUsize::new(0);
    match msg {
        CALLBACK => match l.0 as u32 {
            WM_MOUSEMOVE => println!("  icon: pointer rests on it"),
            WM_LBUTTONUP => println!("  icon: left click"),
            WM_LBUTTONDBLCLK => println!("  icon: double click"),
            WM_MBUTTONUP => println!("  icon: MIDDLE CLICK, which the bar should have kept"),
            WM_RBUTTONUP => {
                let mut at = POINT::default();
                let _ = GetCursorPos(&mut at);
                let front = SetForegroundWindow(hwnd).as_bool();
                let menu = CreatePopupMenu().unwrap_or_default();
                for i in 1..=3 {
                    let _ = AppendMenuW(menu, MF_STRING, i, w!("An entry of the test app"));
                }
                println!("  icon: right click at {},{}, foreground {front}", at.x, at.y);
                let picked = TrackPopupMenu(menu, TPM_RETURNCMD, at.x, at.y, None, hwnd, None);
                println!("  icon: menu closed, picked {}", picked.0);
                let _ = DestroyMenu(menu);
            }
            _ => {}
        },
        WM_TIMER => {
            let n = SECONDS.fetch_add(1, Relaxed) + 1;
            if n > 60 {
                PostQuitMessage(0);
            }
            let _ = Shell_NotifyIconW(NIM_MODIFY, &icon_data(hwnd, n));
        }
        _ if msg == RegisterWindowMessageW(w!("TaskbarCreated")) => {
            let _ = Shell_NotifyIconW(NIM_ADD, &icon_data(hwnd, 0));
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}
