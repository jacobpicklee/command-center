//! Hiding Explorer's taskbars and putting them back.
//!
//! Auto-hide makes Explorer give up the space it reserves; hiding the windows then removes the strip
//! that would slide back in. Explorer can drop auto-hide when displays change, so we look again whenever
//! the free space changes. Explorer saves the auto-hide setting itself, so it survives a crash, an
//! Explorer restart and a reboot. That is what the state file is for.

mod bars;
mod rehide;
pub(crate) mod saved;

use cc_base::{log, no_panic};
use rehide::{Answer, Policy};
use saved::Saved;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_BUSY, ERROR_NOT_READY, ERROR_TIMEOUT, GetLastError, HANDLE, HWND, LPARAM, LRESULT,
    WAIT_ABANDONED, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::Shell::ABS_AUTOHIDE;
use windows::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, EVENT_OBJECT_SHOW,
    GWLP_USERDATA, GetWindowLongPtrW, KillTimer, MSGFLT_ALLOW, OBJID_WINDOW, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, SPI_SETWORKAREA, SetTimer, SetWindowLongPtrW, WINEVENT_OUTOFCONTEXT, WM_APP,
    WM_DISPLAYCHANGE, WM_ENDSESSION, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{Error, Owned, PCWSTR, Result, w};

/// Explorer showed the taskbar in `wParam`.
const SHOWN: u32 = WM_APP;
/// Auto-hide is set (`wParam` 1) or could not be (0).
const SETTLED: u32 = WM_APP + 1;
const TIMER: usize = 1;
const CHECK_TIMER: usize = 2;
/// These changes come in bursts.
const CHECK_AFTER_MS: u32 = 1_000;
/// Explorer's bars come back a few times in this time after it switched to auto-hide, or after displays changed.
const SETTLING: Duration = Duration::from_secs(10);
const OWNER: PCWSTR = w!("Local\\command-center-taskbar-owner");

/// Our window, for the WinEvent callback, which gets no context pointer. One per process is enough:
/// only one `HiddenTaskbar` can exist in the whole session.
static WINDOW: AtomicIsize = AtomicIsize::new(0);

/// Keeps the taskbar hidden. Dropping it puts the taskbar back.
///
/// Create it on a thread with a message loop. It also puts the taskbar back when Windows shuts down,
/// when another process calls [`restore`], and when something keeps showing the taskbar against us.
pub struct HiddenTaskbar(Rc<Hider>);

struct Hider {
    window: Cell<HWND>,
    taskbar_created: u32,
    /// Explorer's process and taskbar thread, and our hook on it.
    explorer: Cell<(u32, u32)>,
    hook: RefCell<Option<Owned<HWINEVENTHOOK>>>,
    /// A named object that exists while somebody hides the taskbar. `None` once we no longer do.
    owner: RefCell<Option<Owned<HANDLE>>>,
    policy: RefCell<Policy>,
    /// The same for auto-hide being switched off.
    losses: RefCell<Policy>,
    /// Waiting for the timer instead of hiding at once.
    waiting: Cell<bool>,
    /// Explorer is busy switching to auto-hide.
    settling: Cell<bool>,
    started: Instant,
    /// When we last asked Explorer for auto-hide, or displays last changed.
    stirred: Cell<Instant>,
}

impl HiddenTaskbar {
    /// Fails without changing anything if Explorer is not running yet (`ERROR_NOT_READY`) or someone
    /// already hides the taskbar (`ERROR_ALREADY_EXISTS`).
    pub fn hide() -> Result<Self> {
        let hider = HiddenTaskbar(Rc::new(Hider::new()?));
        let _lock = Lock::take(2_000).ok_or_else(|| Error::from(ERROR_TIMEOUT))?;
        let owner = claim_ownership()?;
        if bars::main().is_none() {
            return Err(ERROR_NOT_READY.into());
        }

        // A file that is already there comes from a run that died, and it has the real original.
        let path = saved::path();
        let original = saved::read(&path).map_or_else(bars::state, |old| old.state);
        saved::write(&path, Saved { state: original, pid: std::process::id() })?;

        // From here on, dropping `hider` restores.
        hider.0.owner.replace(Some(owner));
        hider.0.watch()?;
        hider.0.set_auto_hide()?;
        Ok(hider)
    }

    /// False once the taskbar was given back although this still exists.
    pub fn is_hidden(&self) -> bool {
        self.0.is_active()
    }
}

impl Drop for HiddenTaskbar {
    fn drop(&mut self) {
        self.0.give_back();
        unsafe {
            SetWindowLongPtrW(self.0.window.get(), GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.0.window.get());
        }
    }
}

/// Puts the taskbar back to how it was. Does nothing if it already is, and works from any process;
/// one that hides the taskbar at that moment stops doing so.
pub fn restore() -> Result<()> {
    // If the holder is frozen, go ahead without the lock: restoring matters more.
    let _lock = Lock::take(1_000);
    let path = saved::path();
    let saved = saved::read(&path);
    if bars::main().is_none() {
        // Explorer will be back with the setting it saved, so keep the file for the next try.
        return if saved.is_some() { Err(ERROR_NOT_READY.into()) } else { Ok(()) };
    }
    if let Some(saved) = saved {
        saved::write(&path, Saved { pid: saved::NOBODY, ..saved })
            .unwrap_or_else(|e| log!("cannot mark the state file: {e}"));
    }
    // First what the user sees: Explorer can take a second to change the state.
    bars::show_all();
    let state_ok = saved.is_none_or(|s| bars::set_state(s.state));
    if !(state_ok && bars::wait_until_shown()) {
        return Err(ERROR_BUSY.into());
    }
    Ok(saved::delete(&path)?)
}

/// Whether some living process hides the taskbar.
pub(crate) fn has_owner() -> bool {
    unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, OWNER).map(|h| Owned::new(h)) }.is_ok()
}

fn claim_ownership() -> Result<Owned<HANDLE>> {
    unsafe {
        let event = CreateEventW(None, true, false, OWNER)?;
        let existed = GetLastError() == ERROR_ALREADY_EXISTS;
        let event = Owned::new(event);
        if existed { Err(ERROR_ALREADY_EXISTS.into()) } else { Ok(event) }
    }
}

impl Hider {
    fn new() -> Result<Hider> {
        Ok(Hider {
            window: Cell::new(create_window()?),
            taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            explorer: Cell::default(),
            hook: RefCell::default(),
            owner: RefCell::default(),
            policy: RefCell::default(),
            losses: RefCell::default(),
            waiting: Cell::default(),
            settling: Cell::default(),
            started: Instant::now(),
            stirred: Cell::new(Instant::now()),
        })
    }

    fn is_active(&self) -> bool {
        self.owner.borrow().is_some()
    }

    /// Starts listening for windows being shown on Explorer's taskbar thread.
    fn watch(&self) -> Result<()> {
        let window = self.window.get();
        unsafe {
            SetWindowLongPtrW(window, GWLP_USERDATA, self as *const Hider as isize);
            // Without this, Explorer's broadcast would not reach us if we run as admin.
            let _ = ChangeWindowMessageFilterEx(window, self.taskbar_created, MSGFLT_ALLOW, None);
        }
        WINDOW.store(window.0 as isize, Ordering::Release);

        let (pid, tid) = bars::thread_of(bars::main().ok_or_else(|| Error::from(ERROR_NOT_READY))?);
        if self.hook.borrow().is_some() && self.explorer.get() == (pid, tid) {
            return Ok(());
        }
        let hook = unsafe {
            SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), pid, tid, WINEVENT_OUTOFCONTEXT)
        };
        if hook.is_invalid() {
            return Err(ERROR_NOT_READY.into());
        }
        self.hook.replace(Some(unsafe { Owned::new(hook) }));
        self.explorer.set((pid, tid));
        Ok(())
    }

    /// Sets auto-hide, then hides the windows. Explorer can take a second to slide them away, so this waits
    /// on a thread of its own. Hiding them sooner only makes them flicker.
    fn set_auto_hide(&self) -> Result<()> {
        let window = self.window.get().0 as isize;
        thread::Builder::new().name("auto-hide".into()).stack_size(128 * 1024).spawn(move || {
            let ok = no_panic(false, set_auto_hide);
            unsafe {
                let _ = PostMessageW(Some(HWND(window as _)), SETTLED, WPARAM(ok as usize), LPARAM(0));
            }
        })?;
        self.settling.set(true);
        self.stirred.set(Instant::now());
        Ok(())
    }

    fn on_settled(&self, ok: bool) {
        self.settling.set(false);
        if ok {
            self.hide_again();
        } else {
            log!("Explorer does not accept auto-hide, giving the taskbar back");
            self.give_back();
        }
    }

    /// Explorer started again, or someone pretends it did.
    fn on_taskbar_created(&self) {
        if !self.is_active() {
            return;
        }
        if let Err(e) = self.watch() {
            log!("lost track of the taskbar, giving it back: {e}");
            return self.give_back();
        }
        if let Err(e) = self.set_auto_hide() {
            log!("cannot set auto-hide, giving the taskbar back: {e}");
            self.give_back();
        }
    }

    /// `bar` may have become visible.
    fn on_shown(&self, bar: HWND) {
        if !self.is_active() || self.settling.get() || self.waiting.get() || !bars::visible(bar) {
            return;
        }
        let (now, settling) = (self.started.elapsed().as_millis() as u64, self.stirred.get().elapsed() < SETTLING);
        let answer = self.policy.borrow_mut().shown(bar.0 as isize, now, settling);
        match answer {
            Answer::HideNow => self.hide_again(),
            Answer::HideAfter(ms) => self.hide_later(ms),
            Answer::GiveUp => {
                log!("something keeps showing the taskbar, so it stays");
                self.give_back();
            }
        }
    }

    fn check_soon(&self) {
        if self.is_active() {
            unsafe { SetTimer(Some(self.window.get()), CHECK_TIMER, CHECK_AFTER_MS, None) };
        }
    }

    /// Without auto-hide Explorer takes its space back, although its taskbars stay hidden, and pushes bars up.
    fn check_auto_hide(&self) {
        unsafe {
            let _ = KillTimer(Some(self.window.get()), CHECK_TIMER);
        }
        if !self.is_active() || self.settling.get() {
            return;
        }
        // An Explorer that is gone or new tells us when it is ready.
        if bars::main().is_none_or(|bar| bars::thread_of(bar) != self.explorer.get()) {
            return;
        }
        if bars::state() & ABS_AUTOHIDE != 0 {
            return;
        }
        let answer = self.losses.borrow_mut().shown(0, self.started.elapsed().as_millis() as u64, false);
        if answer == Answer::GiveUp {
            log!("something keeps switching auto-hide off, so the taskbar stays");
            return self.give_back();
        }
        log!("auto-hide was switched off, setting it again");
        if let Err(e) = self.set_auto_hide() {
            log!("cannot set auto-hide, giving the taskbar back: {e}");
            self.give_back();
        }
    }

    fn hide_later(&self, ms: u32) {
        let timer = unsafe { SetTimer(Some(self.window.get()), TIMER, ms, None) };
        self.waiting.set(timer != 0);
    }

    fn hide_again(&self) {
        // No lock: waiting here would leave the taskbar on screen. `restore` first takes our name off the
        // file and then shows the taskbar, so if our name is still there afterwards, its show comes last.
        if is_ours() {
            bars::all().into_iter().filter(|&b| bars::visible(b)).for_each(bars::hide);
        }
        if !is_ours() {
            log!("the taskbar was restored from outside, leaving it alone");
            self.give_back();
        }
    }

    fn on_timer(&self) {
        unsafe {
            let _ = KillTimer(Some(self.window.get()), TIMER);
        }
        self.waiting.set(false);
        if self.is_active() {
            self.hide_again();
        }
    }

    fn give_back(&self) {
        if !self.is_active() {
            return;
        }
        self.hook.replace(None);
        if let Err(e) = restore() {
            log!("could not restore the taskbar: {e}");
        }
        self.stand_down();
    }

    fn stand_down(&self) {
        WINDOW.store(0, Ordering::Release);
        self.hook.replace(None);
        self.owner.replace(None);
        unsafe {
            let _ = KillTimer(Some(self.window.get()), TIMER);
            let _ = KillTimer(Some(self.window.get()), CHECK_TIMER);
        }
    }
}

/// Whether the state file says that this process hides the taskbar.
fn is_ours() -> bool {
    saved::read(&saved::path()).is_some_and(|s| s.pid == std::process::id())
}

/// True if it is set, or no longer wanted because the taskbar was restored in the meantime.
fn set_auto_hide() -> bool {
    // Without the lock, a restore could finish between our look at the file and the change.
    let Some(_lock) = Lock::take(5_000) else { return false };
    !is_ours() || bars::set_state(bars::state() | ABS_AUTOHIDE)
}

/// Hidden and top-level: broadcasts such as `TaskbarCreated` skip message-only windows.
fn create_window() -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("command-center-taskbar");
        let info = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&info); // fails harmlessly the second time
        CreateWindowExW(WS_EX_TOOLWINDOW, class, None, WS_POPUP, 0, 0, 0, 0, None, None, Some(instance.into()), None)
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    no_panic((), || {
        // Cleared before the Hider is freed, and only used on this thread.
        let Some(hider) = (unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Hider).as_ref() }) else {
            return;
        };
        match message {
            SHOWN => hider.on_shown(HWND(wparam.0 as _)),
            SETTLED if hider.is_active() => hider.on_settled(wparam.0 == 1),
            WM_TIMER if wparam.0 == CHECK_TIMER => hider.check_auto_hide(),
            WM_TIMER => hider.on_timer(),
            WM_DISPLAYCHANGE => {
                hider.stirred.set(Instant::now());
                hider.check_soon();
            }
            WM_SETTINGCHANGE if wparam.0 as u32 == SPI_SETWORKAREA.0 => hider.check_soon(),
            // Windows ends us soon after this, and the auto-hide setting would outlive the reboot.
            WM_ENDSESSION if wparam.0 != 0 => hider.give_back(),
            m if m == hider.taskbar_created => hider.on_taskbar_created(),
            _ => {}
        }
    });
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// Only posts: these arrive in the middle of other calls that pump messages.
unsafe extern "system" fn on_show(_: HWINEVENTHOOK, _: u32, hwnd: HWND, object: i32, child: i32, _: u32, _: u32) {
    no_panic((), || {
        let window = WINDOW.load(Ordering::Acquire);
        if window != 0 && object == OBJID_WINDOW.0 && child == CHILDID_SELF as i32 && bars::is_bar(hwnd) {
            unsafe {
                let _ = PostMessageW(Some(HWND(window as _)), SHOWN, WPARAM(hwnd.0 as usize), LPARAM(0));
            }
        }
    });
}

/// Keeps hiding and restoring apart, also between processes.
struct Lock(Owned<HANDLE>);

impl Lock {
    fn take(wait_ms: u32) -> Option<Lock> {
        unsafe {
            let mutex = Owned::new(CreateMutexW(None, false, w!("Local\\command-center-taskbar")).ok()?);
            let got = WaitForSingleObject(*mutex, wait_ms);
            // Abandoned: the holder died. The state file still says what to do.
            (got == WAIT_OBJECT_0 || got == WAIT_ABANDONED).then_some(Lock(mutex))
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(*self.0);
        }
    }
}
