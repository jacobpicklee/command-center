//! Runs `reload` now and again whenever the Start menu or AppsFolder changes, until told to stop.

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    FOLDERID_AppsFolder, FOLDERID_CommonPrograms, FOLDERID_Programs, ILFree, SHCNE_CREATE, SHCNE_DELETE, SHCNE_MKDIR,
    SHCNE_RENAMEFOLDER, SHCNE_RENAMEITEM, SHCNE_RMDIR, SHCNE_UPDATEDIR, SHCNE_UPDATEITEM, SHCNRF_InterruptLevel,
    SHCNRF_NewDelivery, SHCNRF_RecursiveInterrupt, SHCNRF_ShellLevel, SHChangeNotification_Lock,
    SHChangeNotification_Unlock, SHChangeNotifyDeregister, SHChangeNotifyEntry, SHChangeNotifyRegister,
    SHGetKnownFolderIDList,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HWND_MESSAGE, KillTimer, MSG,
    MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, RegisterClassW, SetTimer,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_TIMER, WNDCLASSW,
};
use windows::core::{GUID, Result, w};

const WM_APPS_FOLDER: u32 = WM_APP + 1;
const WM_START_MENU: u32 = WM_APP + 2;
const TIMER: usize = 1;
const DEBOUNCE_MS: u32 = 2000;
/// AppsFolder notices a new shortcut 3 to 4 seconds after the file appears. Reading before then
/// would report it twice: first as a bare `.lnk`, then again under its AppsFolder id.
const START_MENU_MS: u32 = 6000;

/// Blocks until `stop` is signalled. The caller has initialised COM.
pub(crate) fn run(stop: HANDLE, mut reload: impl FnMut()) {
    // Watch first, so nothing installed during the first load is missed.
    let watch = Watch::new().map_err(|e| cc_base::log!("watching for new apps: {e}")).ok();
    reload();
    let window = watch.as_ref().map(|w| w.window);
    loop {
        let woke = unsafe { MsgWaitForMultipleObjectsEx(Some(&[stop]), u32::MAX, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        // Anything but "a message arrived" means stop, including a failed wait that would otherwise spin.
        if woke.0 != WAIT_OBJECT_0.0 + 1 {
            return;
        }
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_TIMER && Some(msg.hwnd) == window && msg.wParam.0 == TIMER {
                unsafe {
                    let _ = KillTimer(window, TIMER);
                }
                reload();
            } else {
                unsafe { DispatchMessageW(&msg) };
            }
        }
    }
}

/// A message-only window the shell posts changes to.
struct Watch {
    window: HWND,
    registrations: [u32; 2],
}

impl Watch {
    fn new() -> Result<Watch> {
        let class = w!("cc-apps-watch");
        let instance = unsafe { GetModuleHandleW(None)? }.into();
        let info =
            WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: instance, lpszClassName: class, ..Default::default() };
        // Fails harmlessly when a second catalog registers it again.
        unsafe { RegisterClassW(&info) };
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                None,
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )?
        };
        let registrations = [
            register(window, &[FOLDERID_AppsFolder], false, WM_APPS_FOLDER),
            register(window, &[FOLDERID_Programs, FOLDERID_CommonPrograms], true, WM_START_MENU),
        ];
        if registrations.contains(&0) {
            cc_base::log!("the shell refused change notifications; some new apps show only after a restart");
        }
        Ok(Watch { window, registrations })
    }
}

/// 0 when the shell refuses.
fn register(window: HWND, folders: &[GUID], recursive: bool, message: u32) -> u32 {
    let entries: Vec<SHChangeNotifyEntry> = folders
        .iter()
        .filter_map(|id| {
            let pidl: *mut ITEMIDLIST = unsafe { SHGetKnownFolderIDList(id, 0, None) }.ok()?;
            Some(SHChangeNotifyEntry { pidl, fRecursive: recursive.into() })
        })
        .collect();
    let events = [
        SHCNE_CREATE,
        SHCNE_DELETE,
        SHCNE_MKDIR,
        SHCNE_RMDIR,
        SHCNE_RENAMEITEM,
        SHCNE_RENAMEFOLDER,
        SHCNE_UPDATEDIR,
        SHCNE_UPDATEITEM,
    ]
    .iter()
    .fold(0, |all, e| all | e.0);
    let sources = SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_RecursiveInterrupt | SHCNRF_NewDelivery;
    let registration = unsafe {
        SHChangeNotifyRegister(window, sources, events as i32, message, entries.len() as i32, entries.as_ptr())
    };
    for entry in &entries {
        let pidl = entry.pidl;
        unsafe { ILFree(Some(pidl)) };
    }
    registration
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            for registration in self.registrations.into_iter().filter(|&r| r != 0) {
                let _ = SHChangeNotifyDeregister(registration);
            }
            let _ = DestroyWindow(self.window);
        }
    }
}

unsafe extern "system" fn wndproc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    cc_base::no_panic(LRESULT(0), || {
        let delay = match message {
            WM_APPS_FOLDER => DEBOUNCE_MS,
            WM_START_MENU => START_MENU_MS,
            _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
        };
        // What changed does not matter, but the shell's shared memory has to be released.
        unsafe {
            let lock = SHChangeNotification_Lock(HANDLE(wparam.0 as _), lparam.0 as u32, None, None);
            if !lock.is_invalid() {
                let _ = SHChangeNotification_Unlock(lock);
            }
            // Restarting the timer is the debounce: installers write many files.
            SetTimer(Some(window), TIMER, delay, None);
        }
        LRESULT(0)
    })
}
