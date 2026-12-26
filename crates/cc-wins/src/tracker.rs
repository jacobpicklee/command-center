//! Follows the shell's messages and a few WinEvents, and keeps the list up to date.
//!
//! Events only note which windows to look at again. A one-shot timer then reads them, at most
//! every 100 ms, and calls back if the result differs. With no events there is no timer.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use cc_base::{Callback, log, no_panic};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Error, PCWSTR, Result, w};

use crate::Win;
use crate::filter::{Facts, belongs};
use crate::window::{self, Identity};

const CLASS: PCWSTR = w!("cc-wins.tracker");
const TIMER: usize = 1;
const INTERVAL: Duration = Duration::from_millis(100);

// Shell hook codes (winuser.h).
const HSHELL_CREATED: usize = 1;
const HSHELL_DESTROYED: usize = 2;
const HSHELL_ACTIVATED: usize = 4;
const HSHELL_REDRAWN: usize = 6;
const HSHELL_REPLACED: usize = 13;
const HSHELL_REPLACING: usize = 14;
const HSHELL_MONITOR: usize = 16;
const HSHELL_RUDE_ACTIVATED: usize = 0x8004;
const HSHELL_FLASHING: usize = 0x8006;

const WIN_EVENTS: [(u32, u32); 5] = [
    (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
    (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
    (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
    (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
];

thread_local! {
    /// WinEvent callbacks carry no context, so they find their tracker here by hook handle.
    static TRACKERS: RefCell<Vec<Weak<Shared>>> = const { RefCell::new(Vec::new()) };
}

/// What arrived since the last look.
#[derive(Default)]
struct Pending {
    /// Windows to read again.
    dirty: Vec<isize>,
    /// Latest word per window: `true` it asked for attention, `false` it was activated.
    flash: Vec<(isize, bool)>,
    rescan: bool,
}

impl Pending {
    fn touch(&mut self, h: isize) {
        if h != 0 && !self.dirty.contains(&h) {
            self.dirty.push(h);
        }
    }

    fn set_flash(&mut self, h: isize, on: bool) {
        match self.flash.iter_mut().find(|f| f.0 == h) {
            Some(f) => f.1 = on,
            None => self.flash.push((h, on)),
        }
    }
}

/// One window worth remembering: on the taskbar, or hidden only for now (cloaked, untitled).
struct Entry {
    hwnd: isize,
    pid: u32,
    class: String,
    title: String,
    app: Identity,
    monitor: isize,
    minimized: bool,
    flashing: bool,
    shown: bool,
}

#[derive(Default)]
struct Model {
    /// In order of appearance.
    entries: Vec<Entry>,
    /// The last foreground window that was not ours.
    foreground: Option<isize>,
    active: Option<isize>,
    snapshot: Vec<Win>,
}

struct Shared {
    window: Cell<isize>,
    shell_message: Cell<u32>,
    restart_message: Cell<u32>,
    hooks: RefCell<Vec<isize>>,
    on_change: Callback<()>,
    /// Last used window first. Those that were never in front are missing.
    recent: RefCell<Vec<isize>>,
    pending: RefCell<Pending>,
    model: RefCell<Model>,
    scheduled: Cell<bool>,
    busy: Cell<bool>,
    last_run: Cell<Option<Instant>>,
}

/// The live window list. Create, use and drop it on a thread that pumps messages.
pub struct Tracker {
    shared: Rc<Shared>,
}

impl Tracker {
    /// Lists the windows before returning; `on_change` reports changes after that.
    pub fn start(on_change: Callback<()>) -> Result<Self> {
        let shared = Rc::new(Shared {
            window: Cell::new(0),
            shell_message: Cell::new(0),
            restart_message: Cell::new(0),
            hooks: RefCell::default(),
            on_change,
            recent: RefCell::default(),
            pending: RefCell::default(),
            model: RefCell::default(),
            scheduled: Cell::new(false),
            busy: Cell::new(false),
            last_run: Cell::new(None),
        });
        // Made before anything is registered, so a failure below is undone by Drop.
        let tracker = Tracker { shared };
        tracker.listen()?;
        tracker.shared.pending.borrow_mut().rescan = true;
        tracker.shared.update();
        // At first Windows lists them from front to back.
        let listed = tracker.windows().iter().map(|w| w.hwnd).collect();
        tracker.shared.recent.replace(listed);
        Ok(tracker)
    }

    fn listen(&self) -> Result<()> {
        let shared = &self.shared;
        let instance = HINSTANCE(unsafe { GetModuleHandleW(None) }?.0);
        let class =
            WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: instance, lpszClassName: CLASS, ..Default::default() };
        // Fails harmlessly if another tracker registered it; CreateWindowExW reports real trouble.
        unsafe { RegisterClassW(&class) };
        // A hidden top-level window rather than a message-only one, to get broadcasts.
        let window = unsafe {
            CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, None, WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None)
        }?;
        shared.window.set(window.0 as isize);
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, Rc::as_ptr(shared) as isize) };

        shared.shell_message.set(unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) });
        shared.restart_message.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
        if !unsafe { RegisterShellHookWindow(window) }.as_bool() {
            return Err(Error::from_thread());
        }

        TRACKERS.with_borrow_mut(|t| t.push(Rc::downgrade(shared)));
        for (first, last) in WIN_EVENTS {
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            let hook = unsafe { SetWinEventHook(first, last, None, Some(win_event), 0, 0, flags) };
            if hook.is_invalid() {
                return Err(Error::from_thread());
            }
            shared.hooks.borrow_mut().push(hook.0 as isize);
        }
        Ok(())
    }

    /// The taskbar windows, in order of appearance. Cached: cheap enough for every redraw.
    pub fn windows(&self) -> Vec<Win> {
        self.shared.model.borrow().snapshot.clone()
    }

    /// The listed window in front. While one of our own windows has the focus, the one before it.
    pub fn active(&self) -> Option<isize> {
        self.shared.model.borrow().active
    }

    /// The taskbar windows, last used first.
    pub fn recent(&self) -> Vec<Win> {
        self.shared.used(unsafe { GetForegroundWindow() });
        let mut windows = self.windows();
        let recent = self.shared.recent.borrow();
        windows.sort_by_key(|w| recent.iter().position(|&r| r == w.hwnd).unwrap_or(usize::MAX));
        windows
    }

    /// The listed window that has the focus right now. `None` for the desktop and for windows of our own.
    pub fn in_front(&self) -> Option<isize> {
        let front = window::behind_ghost(unsafe { GetForegroundWindow() });
        foreground_entry(&self.shared.model.borrow().entries, front, None)
    }
}

impl Drop for Tracker {
    fn drop(&mut self) {
        let shared = &self.shared;
        for hook in shared.hooks.take() {
            unsafe {
                let _ = UnhookWinEvent(HWINEVENTHOOK(hook as *mut _));
            }
        }
        TRACKERS.with_borrow_mut(|t| t.retain(|w| w.upgrade().is_some_and(|s| !Rc::ptr_eq(&s, shared))));
        let window = window::hwnd(shared.window.replace(0));
        if !window.is_invalid() {
            unsafe {
                SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                let _ = DeregisterShellHookWindow(window);
                // Takes the timer with it.
                if DestroyWindow(window).is_err() {
                    log!("could not destroy the tracker window");
                }
                // Refused while another tracker still has a window of this class.
                if let Ok(module) = GetModuleHandleW(None) {
                    let _ = UnregisterClassW(CLASS, Some(HINSTANCE(module.0)));
                }
            }
        }
    }
}

/// Moves `window` to the start.
fn promote(recent: &mut Vec<isize>, window: isize) {
    if recent.first() != Some(&window) {
        recent.retain(|&r| r != window);
        recent.insert(0, window);
    }
}

/// How long to wait before reading, so reads stay `INTERVAL` apart.
fn delay(since_last: Option<Duration>) -> Duration {
    let wait = since_last.map_or(Duration::ZERO, |s| INTERVAL.saturating_sub(s));
    // The shortest timer Windows offers; it also gathers events that arrive together.
    wait.max(Duration::from_millis(u64::from(USER_TIMER_MINIMUM)))
}

impl Shared {
    fn schedule(&self) {
        if self.scheduled.get() || self.window.get() == 0 {
            return;
        }
        let wait = delay(self.last_run.get().map(|t| t.elapsed())).as_millis() as u32;
        let set = unsafe { SetTimer(Some(window::hwnd(self.window.get())), TIMER, wait, None) };
        self.scheduled.set(set != 0);
    }

    fn shell_event(&self, code: usize, h: isize) {
        let h = window::behind_ghost(window::hwnd(h)).0 as isize;
        let mut pending = self.pending.borrow_mut();
        match code {
            HSHELL_ACTIVATED | HSHELL_RUDE_ACTIVATED => {
                pending.touch(h);
                pending.set_flash(h, false);
            }
            HSHELL_FLASHING => {
                pending.touch(h);
                pending.set_flash(h, true);
            }
            HSHELL_CREATED | HSHELL_DESTROYED | HSHELL_REDRAWN | HSHELL_REPLACED | HSHELL_REPLACING
            | HSHELL_MONITOR => pending.touch(h),
            _ => return,
        }
        drop(pending);
        self.schedule();
    }

    fn win_event(&self, event: u32, h: HWND) {
        if event == EVENT_SYSTEM_FOREGROUND {
            // Not later, because the next one may come first.
            self.used(h);
        }
        // News about a stand-in is news about the hung window.
        let key = window::behind_ghost(h).0 as isize;
        let known = self.model.borrow().entries.iter().any(|e| e.hwnd == key);
        let wanted = match event {
            // Only these two can concern a window we do not know yet.
            EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED => window::is_top_level(h),
            EVENT_SYSTEM_FOREGROUND => true,
            _ => known || self.busy.get(),
        };
        if wanted {
            self.pending.borrow_mut().touch(key);
            self.schedule();
        }
    }

    /// This window came to the front.
    fn used(&self, h: HWND) {
        // Finds nothing while `update` works on the entries, which does the same at its end.
        let listed = foreground_entry(&self.model.borrow().entries, window::behind_ghost(h), None);
        if let Some(window) = listed {
            promote(&mut self.recent.borrow_mut(), window);
        }
    }

    /// Reads what changed; true if the list or the active window differs. Some calls can pump
    /// messages (COM), so no `RefCell` stays borrowed across them.
    fn update(&self) -> bool {
        if self.busy.replace(true) {
            return false;
        }
        let pending = self.pending.take();
        let mut entries = std::mem::take(&mut self.model.borrow_mut().entries);

        if pending.rescan {
            let all = top_level_windows();
            entries.retain(|e| all.contains(&e.hwnd));
            for h in all {
                refresh(&mut entries, h);
            }
        }
        for &h in &pending.dirty {
            refresh(&mut entries, h);
        }
        // A destroyed window does not always announce itself.
        entries.retain(|e| unsafe { IsWindow(Some(window::hwnd(e.hwnd))) }.as_bool());

        let front = window::behind_ghost(unsafe { GetForegroundWindow() });
        for &(h, on) in &pending.flash {
            if let Some(e) = entries.iter_mut().find(|e| e.hwnd == h) {
                e.flashing = on && h != front.0 as isize;
            }
        }

        let previous = self.model.borrow().foreground;
        let foreground = foreground_entry(&entries, front, previous);
        let active = foreground.filter(|&h| entries.iter().any(|e| e.hwnd == h && e.shown && !e.minimized));
        if let Some(e) = entries.iter_mut().find(|e| Some(e.hwnd) == active) {
            e.flashing = false;
        }

        let snapshot: Vec<Win> = entries.iter().filter(|e| e.shown).map(Entry::win).collect();
        let changed = {
            let mut model = self.model.borrow_mut();
            let changed = snapshot != model.snapshot || active != model.active;
            *model = Model { entries, foreground, active, snapshot };
            changed
        };
        {
            let model = self.model.borrow();
            self.recent.borrow_mut().retain(|r| model.entries.iter().any(|e| e.hwnd == *r));
        }
        self.used(front);

        self.last_run.set(Some(Instant::now()));
        self.busy.set(false);
        let more = {
            let p = self.pending.borrow();
            p.rescan || !p.dirty.is_empty()
        };
        if more {
            self.schedule();
        }
        changed
    }
}

impl Entry {
    fn win(&self) -> Win {
        Win {
            hwnd: self.hwnd,
            title: self.title.clone(),
            exe: self.app.exe.clone(),
            aumid: self.app.aumid.clone(),
            monitor: self.monitor,
            minimized: self.minimized,
            flashing: self.flashing,
        }
    }
}

/// Looks at one window again: adds it, updates it, hides it or forgets it.
fn refresh(entries: &mut Vec<Entry>, key: isize) {
    let h = window::hwnd(key);
    let mut at = entries.iter().position(|e| e.hwnd == key);
    let pid = window::pid(h);
    let top_level = pid != 0 && window::is_top_level(h);
    let visible = top_level && window::is_visible(h);
    // Handles are reused, so the same number can be a different window.
    if let Some(i) = at
        && (!visible || entries[i].pid != pid)
    {
        entries.remove(i);
        at = None;
    }
    if !visible || pid == std::process::id() {
        return;
    }

    let class = at.map_or_else(|| window::class_name(h), |i| entries[i].class.clone());
    let title = window::title(h);
    let facts = Facts {
        top_level,
        visible,
        cloaked: window::is_cloaked(h),
        own_process: false,
        owned: window::owner(h).is_some(),
        deleted: window::is_deleted_from_taskbar(h),
        ex_style: window::ex_style(h),
        class: &class,
        title: &title,
        exe: "",
    };

    let at = match at {
        Some(i) => {
            if !entries[i].app.complete {
                entries[i].app = window::identity(h, &class, pid);
            }
            i
        }
        None => {
            // Ask the process only about windows that would otherwise be listed.
            if !belongs(&facts) {
                return;
            }
            entries.push(Entry {
                hwnd: key,
                pid,
                class: class.clone(),
                title: String::new(),
                app: window::identity(h, &class, pid),
                monitor: 0,
                minimized: false,
                flashing: false,
                shown: false,
            });
            entries.len() - 1
        }
    };

    let entry = &mut entries[at];
    let exe = window::file_name(&entry.app.exe);
    entry.shown = belongs(&Facts { exe: &exe, ..facts });
    entry.title = title;
    entry.monitor = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) }.0 as isize;
    entry.minimized = unsafe { IsIconic(window::ghost_of(h).unwrap_or(h)) }.as_bool();
}

/// The listed window that `front` stands for, following owners so a dialog counts as its app.
/// Our own windows leave the previous answer in place.
fn foreground_entry(entries: &[Entry], front: HWND, previous: Option<isize>) -> Option<isize> {
    if front.is_invalid() || window::pid(front) == std::process::id() {
        return previous;
    }
    let mut h = front;
    for _ in 0..8 {
        if entries.iter().any(|e| e.shown && e.hwnd == h.0 as isize) {
            return Some(h.0 as isize);
        }
        h = window::owner(h)?;
    }
    None
}

fn top_level_windows() -> Vec<isize> {
    unsafe extern "system" fn collect(h: HWND, list: LPARAM) -> BOOL {
        no_panic(BOOL(0), || {
            // SAFETY: `list` is the Vec below, alive for the whole EnumWindows call.
            unsafe { (*(list.0 as *mut Vec<isize>)).push(h.0 as isize) };
            BOOL(1)
        })
    }
    let mut list: Vec<isize> = Vec::new();
    if let Err(e) = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut list as isize)) } {
        log!("EnumWindows failed: {e}");
    }
    list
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
        if h.is_invalid() || object != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 {
            return;
        }
        let tracker = TRACKERS.with_borrow(|t| {
            t.iter().filter_map(Weak::upgrade).find(|s| s.hooks.borrow().contains(&(hook.0 as isize)))
        });
        if let Some(shared) = tracker {
            shared.win_event(event, h);
        }
    })
}

unsafe extern "system" fn wndproc(h: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    no_panic(LRESULT(0), || {
        let pointer = unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } as *const Shared;
        if !pointer.is_null() {
            // SAFETY: points into the tracker's Rc; Drop clears it before letting go. The extra
            // count keeps `Shared` alive if the callback drops the tracker.
            let shared = unsafe {
                Rc::increment_strong_count(pointer);
                Rc::from_raw(pointer)
            };
            if message == WM_TIMER && wparam.0 == TIMER {
                unsafe {
                    let _ = KillTimer(Some(h), TIMER);
                }
                shared.scheduled.set(false);
                if shared.update() {
                    (shared.on_change)(());
                }
                return LRESULT(0);
            }
            if message == shared.shell_message.get() {
                shared.shell_event(wparam.0, lparam.0);
                return LRESULT(0);
            }
            if message == shared.restart_message.get() || message == WM_DISPLAYCHANGE {
                shared.pending.borrow_mut().rescan = true;
                shared.schedule();
            }
        }
        unsafe { DefWindowProcW(h, message, wparam, lparam) }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_stay_apart() {
        let ms = Duration::from_millis;
        assert_eq!(delay(None), ms(10));
        assert_eq!(delay(Some(ms(0))), ms(100));
        assert_eq!(delay(Some(ms(30))), ms(70));
        assert_eq!(delay(Some(ms(95))), ms(10));
        assert_eq!(delay(Some(ms(5000))), ms(10));
    }

    #[test]
    fn the_last_used_window_is_first() {
        let mut recent = vec![1, 2, 3];
        for (window, after) in [(3, [3, 1, 2]), (3, [3, 1, 2]), (1, [1, 3, 2])] {
            promote(&mut recent, window);
            assert_eq!(recent, after);
        }
        promote(&mut recent, 4);
        assert_eq!(recent, [4, 1, 3, 2]);
    }

    #[test]
    fn pending_keeps_one_of_each() {
        let mut p = Pending::default();
        for _ in 0..1000 {
            p.touch(5);
            p.set_flash(5, true);
        }
        p.touch(0);
        p.set_flash(5, false);
        assert_eq!(p.dirty, [5]);
        assert_eq!(p.flash, [(5, false)]);
    }
}
