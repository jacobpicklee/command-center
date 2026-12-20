//! A test program with three tray icons, one for each callback version. Prints what it receives.
//! `cargo run -p cc-tray --example icon -- [seconds]`. Clicks come from `--example tray -- <seconds> test`.

use cc_base::wide;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const CALLBACK: u32 = WM_APP + 1;
const VERSIONS: [u32; 3] = [0, 3, 4];

fn main() -> windows::core::Result<()> {
    let seconds = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(10);
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let class =
            WNDCLASSW { lpfnWndProc: Some(window_proc), lpszClassName: w!("cc_tray_test"), ..Default::default() };
        RegisterClassW(&class);
        let (title, style) = (w!("cc-tray test"), WS_OVERLAPPED);
        let hwnd =
            CreateWindowExW(Default::default(), w!("cc_tray_test"), title, style, 0, 0, 0, 0, None, None, None, None)?;
        println!("window {:x} pid {}", hwnd.0 as usize, std::process::id());
        add(hwnd);
        SetTimer(Some(hwnd), 1, 3000, None);

        let end = Instant::now() + Duration::from_secs(seconds);
        let mut msg = MSG::default();
        while Instant::now() < end {
            MsgWaitForMultipleObjectsEx(None, 200, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        for version in VERSIONS {
            println!("delete v{version}: {}", Shell_NotifyIconW(NIM_DELETE, &data(hwnd, version)).0);
        }
    }
    Ok(())
}

fn data(hwnd: HWND, version: u32) -> NOTIFYICONDATAW {
    let mut d = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 100 + version,
        ..Default::default()
    };
    d.Anonymous.uVersion = version;
    d
}

/// Sets the version only if adding worked, as careful apps do.
unsafe fn add(hwnd: HWND) {
    for version in VERSIONS {
        let mut d = data(hwnd, version);
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        d.uCallbackMessage = CALLBACK;
        // Destroyed right after the call.
        d.hIcon = CopyIcon(LoadIconW(None, IDI_SHIELD).unwrap_or_default()).unwrap_or_default();
        for (to, from) in d.szTip.iter_mut().zip(wide(&format!("cc-tray test v{version} ✓"))) {
            *to = from;
        }
        let started = Instant::now();
        let added = Shell_NotifyIconW(NIM_ADD, &d).as_bool();
        let _ = DestroyIcon(d.hIcon);
        let versioned = added.then(|| Shell_NotifyIconW(NIM_SETVERSION, &d).as_bool());
        println!("add v{version}: {added}, set version: {versioned:?}, {:?}", started.elapsed());
    }
}

/// Calls that go through the same window as the icons.
unsafe fn other_calls(hwnd: HWND) {
    for version in VERSIONS {
        let id = NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: hwnd,
            uID: 100 + version,
            ..Default::default()
        };
        println!("rect v{version}: {:?}", Shell_NotifyIconGetRect(&id));
    }
    let mut bar = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: hwnd, ..Default::default() };
    let state = SHAppBarMessage(ABM_GETSTATE, &mut bar);
    let found = SHAppBarMessage(ABM_GETTASKBARPOS, &mut bar);
    println!("app bar state {state}, position {found} {:?}, edge {}", bar.rc, bar.uEdge);
    let list: windows::core::Result<ITaskbarList3> = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER);
    println!("ITaskbarList: {:?}", list.and_then(|l| l.HrInit()));
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        CALLBACK if l.0 as u16 != WM_MOUSEMOVE as u16 || w.0 < 200 => println!("callback w {:08x} l {:08x}", w.0, l.0),
        CALLBACK => println!("callback w {:08x} l {:08x} (move)", w.0, l.0),
        WM_TIMER => other_calls(hwnd),
        _ if msg == RegisterWindowMessageW(w!("TaskbarCreated")) => {
            println!("TaskbarCreated");
            add(hwnd);
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}
