//! The hidden window that stands in front of Explorer's tray, and the thread it lives on.

use crate::app_bar;
use crate::click::pack;
use crate::explorer::{Explorer, TRAY_CLASS};
use crate::icons::Icons;
use crate::message::{self, Notify, Op};
use crate::owner::{self, Watched, pid_of};
use cc_base::{Callback, Image, log, no_panic};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};
use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WAIT_FAILED, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThreadId, INFINITE};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CopyImage, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    DispatchMessageW, EVENT_OBJECT_REORDER, EnumWindows, FindWindowW, GetDesktopWindow, GetPropW, GetWindowRect, HICON,
    HWND_BOTTOM, HWND_TOPMOST, IMAGE_FLAGS, IMAGE_ICON, MSG, MSGFLT_ALLOW, MWMO_INPUTAVAILABLE,
    MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, RegisterClassW, RegisterWindowMessageW,
    RemovePropW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendNotifyMessageW, SetPropW, SetWindowPos,
    UnregisterClassW, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_CLOSE, WM_COMMAND, WM_COPYDATA,
    WM_DISPLAYCHANGE, WM_QUIT, WM_SYSCOMMAND, WM_USER, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, Result, w};

/// Window property with the handle of the task button area.
const TASKBAND: PCWSTR = w!("TaskbandHWND");
/// Size of the square we report as an icon's place on the bar.
const ICON_PX: i32 = 24;
/// Icons are drawn at about 16 px, so larger ones are not kept at full size.
const MAX_PX: u32 = 64;

pub type Shared = Arc<Mutex<Icons>>;

pub fn lock(icons: &Mutex<Icons>) -> MutexGuard<'_, Icons> {
    icons.lock().unwrap_or_else(|e| e.into_inner())
}

thread_local! {
    // The WinEvent callback has no user pointer, so both callbacks find the host here.
    static HOST: RefCell<Option<Rc<Host>>> = const { RefCell::new(None) };
}

fn host() -> Option<Rc<Host>> {
    HOST.with_borrow(Clone::clone)
}

struct Host {
    window: HWND,
    explorer: Explorer,
    icons: Shared,
    on_change: Callback<()>,
    taskbar_created: u32,
}

/// Runs until the thread gets `WM_QUIT`. Reports its thread id once the window is in place.
pub fn run(icons: Shared, on_change: Callback<()>, ready: Sender<Result<u32>>) {
    let window = match Window::create() {
        Ok(window) => window,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    for msg in [WM_COPYDATA, taskbar_created] {
        // Only matters if we run elevated: lets normal programs reach us.
        let _ = unsafe { ChangeWindowMessageFilterEx(window.hwnd, msg, MSGFLT_ALLOW, None) };
    }
    let host = Rc::new(Host { window: window.hwnd, explorer: Explorer::default(), icons, on_change, taskbar_created });
    HOST.set(Some(host.clone()));
    let hook = Hook::reorder();
    host.mirror();
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
    ask_for_icons(taskbar_created);
    host.pump();

    drop(hook);
    // Step behind Explorer first and answer what is already on its way to us, so nothing is lost.
    place(window.hwnd, HWND_BOTTOM);
    dispatch_waiting();
    drop(window);
    HOST.set(None);
}

impl Host {
    fn pump(&self) {
        let mut watched = Watched::default();
        loop {
            let pids: Vec<u32> = lock(&self.icons).pids().collect();
            watched.update(&pids);
            let handles = watched.handles();
            let woken =
                unsafe { MsgWaitForMultipleObjectsEx(Some(&handles), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
            if woken == WAIT_FAILED {
                log!("wait failed: {}", windows::core::Error::from_thread());
                return;
            }
            if let Some(pid) = watched.take(woken.0 as usize) {
                self.prune(pid);
            } else if dispatch_waiting() {
                return;
            }
        }
    }

    fn prune(&self, ended: u32) {
        let changed = lock(&self.icons).prune(|i| i.owner.pid != ended && owner::alive(i));
        if changed {
            (self.on_change)(());
        }
    }

    /// Programs send to the first `Shell_TrayWnd` from the top, so ours has to be above Explorer's.
    fn take_front(&self) {
        let front = unsafe { FindWindowW(TRAY_CLASS, PCWSTR::null()) }.unwrap_or_default();
        // A third one belongs to another tray host. Fighting it for the top would never end.
        if front != self.window && Some(front) == self.explorer.window() {
            place(self.window, HWND_TOPMOST);
            self.mirror();
        }
    }

    /// Makes our window look like Explorer's to programs that read from it instead of sending to it.
    fn mirror(&self) {
        let Some(real) = self.explorer.window() else { return };
        // ITaskbarList (progress bars, overlay icons) finds the task buttons through this.
        let band = unsafe { GetPropW(real, TASKBAND) };
        if !band.is_invalid() {
            let _ = unsafe { SetPropW(self.window, TASKBAND, Some(band)) };
        }
        let mut r = RECT::default();
        if unsafe { GetWindowRect(real, &mut r) }.is_ok() {
            let (cx, cy, flags) = (r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_NOZORDER);
            let _ = unsafe { SetWindowPos(self.window, None, r.left, r.top, cx, cy, flags) };
        }
    }

    fn message(&self, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match msg {
            WM_COPYDATA => self.copy_data(w, l),
            // Explorer restarted. The icons we know are still valid, and apps are adding theirs again.
            _ if msg == self.taskbar_created => {
                self.mirror();
                self.take_front();
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                self.mirror();
                LRESULT(0)
            }
            // Not from us: only `run` may end this window.
            WM_CLOSE => LRESULT(0),
            // Commands some tools send to the taskbar, such as "show desktop" and "open Start". Registered
            // messages (0xC000 and up) are broadcasts, which Explorer gets by itself.
            WM_COMMAND | WM_SYSCOMMAND | WM_USER..=0xBFFF => self.explorer.pass_on(msg, w, l),
            _ => unsafe { DefWindowProcW(self.window, msg, w, l) },
        }
    }

    fn copy_data(&self, w: WPARAM, l: LPARAM) -> LRESULT {
        // Windows has copied the sender's data into our process, so it is valid for exactly cbData bytes.
        let Some(data) = (unsafe { (l.0 as *const COPYDATASTRUCT).as_ref() }) else { return LRESULT(0) };
        let bytes = if data.lpData.is_null() {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) }
        };
        let forward = || self.explorer.send(WM_COPYDATA, w, l);
        let answer = match data.dwData {
            message::APP_BAR => app_bar::own_call(&self.explorer, w, bytes).or_else(forward),
            message::NOTIFY => match message::parse_notify(bytes) {
                Some(n) => self.notify(&n, bytes, w, forward),
                None => forward(),
            },
            message::RECT => self.icon_rect(bytes).or_else(forward),
            _ => forward(),
        };
        LRESULT(answer.unwrap_or(0))
    }

    fn notify(&self, n: &Notify, bytes: &[u8], w: WPARAM, forward: impl Fn() -> Option<isize>) -> Option<isize> {
        // The sender may destroy the icon as soon as we answer.
        let image = n.icon.and_then(copy_icon);
        let mut answer = forward();
        let known = lock(&self.icons).find(n.guid, n.hwnd, n.uid).cloned();
        if answer == Some(0) && n.op == Op::Add && known.is_none() {
            // Either Explorer does not want this icon, or it has it from before we started, and the app only
            // adds it again because we asked. The app must not take the second case for a failure: many would
            // then not set the version again. Updating tells the two apart, and works only in the second.
            answer = self.add_again(bytes, w);
        }
        // Explorer knows best which icons exist. No answer (hung or restarting) is not a no.
        let refused = answer == Some(0) && n.op != Op::Delete;
        let taken = known.as_ref().is_some_and(|i| i.hwnd != n.hwnd && owner::alive(i));
        if refused && (known.is_none() || taken) {
            return answer;
        }
        let changed = lock(&self.icons).apply(n, image, owner::of);
        if changed {
            (self.on_change)(());
        }
        answer
    }

    fn add_again(&self, bytes: &[u8], w: WPARAM) -> Option<isize> {
        let mut copy = message::as_modify(bytes)?;
        let data =
            COPYDATASTRUCT { dwData: message::NOTIFY, cbData: copy.len() as u32, lpData: copy.as_mut_ptr().cast() };
        self.explorer.send(WM_COPYDATA, w, LPARAM(&raw const data as isize))
    }

    /// Apps ask where their icon is to put a window next to it. Explorer would give a place on its own,
    /// hidden taskbar, so we answer with the last place the bar told us about.
    fn icon_rect(&self, bytes: &[u8]) -> Option<isize> {
        let query = message::parse_rect(bytes)?;
        let at = lock(&self.icons).find(query.guid, query.hwnd, query.uid)?.at?;
        let (x, y) = if query.size { (ICON_PX, ICON_PX) } else { (at.x - ICON_PX / 2, at.y - ICON_PX / 2) };
        Some(pack(x, y) as i32 as isize)
    }
}

fn copy_icon(handle: u32) -> Option<Image> {
    let icon = HICON(owner::hwnd(handle).0);
    let image = Image::from_hicon(icon)?;
    if image.w <= MAX_PX && image.h <= MAX_PX {
        return Some(image);
    }
    let small = unsafe { CopyImage(HANDLE(icon.0), IMAGE_ICON, 32, 32, IMAGE_FLAGS(0)) }.ok()?;
    let small = HICON(small.0);
    let image = Image::from_hicon(small);
    let _ = unsafe { DestroyIcon(small) };
    image
}

fn place(window: HWND, after: HWND) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    let _ = unsafe { SetWindowPos(window, Some(after), 0, 0, 0, 0, flags) };
}

/// Handles everything that has arrived. Returns true for `WM_QUIT`.
fn dispatch_waiting() -> bool {
    let mut msg = MSG::default();
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        if msg.message == WM_QUIT {
            return true;
        }
        unsafe { DispatchMessageW(&msg) };
    }
    false
}

/// Tells programs that the taskbar is new, as Explorer does when it starts, so they add their icons again.
/// Same effect as a broadcast, but leaves out our own process, where nothing has restarted.
fn ask_for_icons(taskbar_created: u32) {
    unsafe extern "system" fn tell(window: HWND, msg: LPARAM) -> BOOL {
        if pid_of(window) != std::process::id() {
            let _ = unsafe { SendNotifyMessageW(window, msg.0 as u32, WPARAM(0), LPARAM(0)) };
        }
        true.into()
    }
    let _ = unsafe { EnumWindows(Some(tell), LPARAM(taskbar_created as isize)) };
}

struct Window {
    hwnd: HWND,
    instance: HINSTANCE,
}

impl Window {
    fn create() -> Result<Window> {
        let instance = unsafe { GetModuleHandleW(None) }?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: TRAY_CLASS,
            ..Default::default()
        };
        // Fails if a Tray already exists in this process.
        if unsafe { RegisterClassW(&class) } == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let mut window = Window { hwnd: HWND::default(), instance };
        // Never shown. The title keeps tools that look for Explorer's untitled window from finding ours.
        let style = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        let title = w!("command-center tray");
        window.hwnd = unsafe {
            CreateWindowExW(style, TRAY_CLASS, title, WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None)
        }?;
        Ok(window)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_invalid() {
                let _ = RemovePropW(self.hwnd, TASKBAND);
                let _ = DestroyWindow(self.hwnd);
            }
            let _ = UnregisterClassW(TRAY_CLASS, Some(self.instance));
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match host() {
        Some(host) if host.window == hwnd => no_panic(LRESULT(0), || host.message(msg, w, l)),
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

/// Reports changes in the order of top-level windows.
struct Hook(HWINEVENTHOOK);

impl Hook {
    fn reorder() -> Hook {
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let event = EVENT_OBJECT_REORDER;
        let hook = Hook(unsafe { SetWinEventHook(event, event, None, Some(on_reorder), 0, 0, flags) });
        if hook.0.is_invalid() {
            log!("no z-order events, the tray may fall behind Explorer's");
        }
        hook
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

unsafe extern "system" fn on_reorder(_: HWINEVENTHOOK, _: u32, parent: HWND, _: i32, _: i32, _: u32, _: u32) {
    no_panic((), || {
        // Controls inside windows report this too.
        if parent == unsafe { GetDesktopWindow() }
            && let Some(host) = host()
        {
            host.take_front();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{LR_SHARED, LoadImageW};

    #[test]
    fn copies_icons_and_shrinks_large_ones() {
        const SHIELD: PCWSTR = PCWSTR(32518 as _);
        for (px, kept) in [(32, 32), (256, 32)] {
            let icon = unsafe { LoadImageW(None, SHIELD, IMAGE_ICON, px, px, LR_SHARED) }.unwrap();
            let image = copy_icon(icon.0 as usize as u32).unwrap();
            assert_eq!((image.w, image.h), (kept, kept));
        }
        assert!(copy_icon(0).is_none());
        assert!(copy_icon(0xFFFF_FFF0).is_none());
    }
}
