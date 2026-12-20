//! The windows of one process: finding its main one, hearing when it appears or moves, and putting it somewhere.
//! For programs we start and want in a certain place.

use std::cell::RefCell;

use cc_base::{Callback, log, no_panic};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_LWIN, VK_RBUTTON, VK_RWIN};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Error, Result};

use crate::window;

/// Physical pixels on the desktop, with the invisible edges a window has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// A main window of the process appeared, or has another place or size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moved {
    pub hwnd: isize,
    /// The user did it, and not the program.
    pub by_user: bool,
}

const EVENTS: [u32; 3] = [EVENT_OBJECT_SHOW, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_MOVESIZESTART];

thread_local! {
    /// WinEvent callbacks carry no context, so they find whom to tell here, by hook handle.
    static WATCHES: RefCell<Vec<(isize, Callback<Moved>)>> = const { RefCell::new(Vec::new()) };
}

/// Reports the main windows of one process. Create and drop it on a thread that pumps messages, which is also where
/// the callback runs.
pub struct ProcessWindows {
    hooks: Vec<isize>,
}

impl ProcessWindows {
    /// Windows that are already there are not reported: look with [`main_window`] afterwards.
    pub fn watch(pid: u32, on_move: Callback<Moved>) -> Result<ProcessWindows> {
        // Made first, so a failure below is undone by Drop.
        let mut watch = ProcessWindows { hooks: Vec::new() };
        // 0 would mean every process.
        if pid == 0 {
            return Err(Error::empty());
        }
        for event in EVENTS {
            let hook = unsafe { SetWinEventHook(event, event, None, Some(win_event), pid, 0, WINEVENT_OUTOFCONTEXT) };
            if hook.is_invalid() {
                return Err(Error::from_thread());
            }
            watch.hooks.push(hook.0 as isize);
            WATCHES.with_borrow_mut(|w| w.push((hook.0 as isize, on_move.clone())));
        }
        Ok(watch)
    }
}

impl Drop for ProcessWindows {
    fn drop(&mut self) {
        for &hook in &self.hooks {
            if !unsafe { UnhookWinEvent(HWINEVENTHOOK(hook as *mut _)) }.as_bool() {
                log!("a window event hook was already gone");
            }
        }
        WATCHES.with_borrow_mut(|w| w.retain(|(hook, _)| !self.hooks.contains(hook)));
    }
}

/// The window a process shows to the user, if it has one by now. The topmost of several.
pub fn main_window(pid: u32) -> Option<isize> {
    struct Search {
        pid: u32,
        found: Option<isize>,
    }
    unsafe extern "system" fn look(h: HWND, search: LPARAM) -> BOOL {
        no_panic(BOOL(0), || {
            // SAFETY: `search` is the one below, alive for the whole EnumWindows call.
            let search = unsafe { &mut *(search.0 as *mut Search) };
            if window::pid(h) == search.pid && is_main(h) {
                search.found = Some(h.0 as isize);
            }
            BOOL(search.found.is_none().into())
        })
    }
    let mut search = Search { pid, found: None };
    if pid != 0 {
        // Reports an error when `look` stops early.
        let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut search as isize)) };
    }
    search.found
}

/// Where a window is. `None` if it is minimized or gone.
pub fn bounds(hwnd: isize) -> Option<Bounds> {
    let h = window::hwnd(hwnd);
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r) }.ok()?;
    let minimized = unsafe { IsIconic(h) }.as_bool();
    (!minimized).then_some(Bounds { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top })
}

/// Moves and resizes a window without bringing it to the front, and without waiting for its program.
pub fn place(hwnd: isize, to: Bounds) {
    let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    if let Err(e) = unsafe { SetWindowPos(window::hwnd(hwnd), None, to.x, to.y, to.w, to.h, flags) } {
        log!("cannot place window {hwnd:#x}: {e}");
    }
}

/// Not a dialog, a tool window or a console, and nothing that cannot be activated: Windows itself puts such windows into
/// other programs, for the keyboard layout for example.
fn is_main(h: HWND) -> bool {
    window::is_top_level(h)
        && window::is_visible(h)
        && window::owner(h).is_none()
        && window::ex_style(h) & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 == 0
        && !matches!(window::class_name(h).as_str(), "#32770" | "ConsoleWindowClass" | "Ghost")
}

/// Whether somebody is dragging, snapping or maximizing it right now. A button that is held somewhere else says
/// nothing about this window.
fn by_user(h: HWND, event: u32) -> bool {
    let held = |key: u16| unsafe { GetAsyncKeyState(key.into()) } < 0;
    event == EVENT_SYSTEM_MOVESIZESTART
        || unsafe { IsZoomed(h) }.as_bool()
        || (unsafe { GetForegroundWindow() } == h
            && [VK_LBUTTON, VK_RBUTTON, VK_LWIN, VK_RWIN].iter().any(|key| held(key.0)))
}

unsafe extern "system" fn win_event(
    hook: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    no_panic((), || {
        // Only windows themselves, not the things inside them.
        if h.is_invalid() || object != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 || !is_main(h) {
            return;
        }
        let tell = WATCHES.with_borrow(|w| w.iter().find(|(id, _)| *id == hook.0 as isize).map(|(_, c)| c.clone()));
        if let Some(tell) = tell {
            tell(Moved { hwnd: h.0 as isize, by_user: by_user(h, event) });
        }
    })
}
