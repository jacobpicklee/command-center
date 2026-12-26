//! Starting an app, the way Explorer would.

use std::path::Path;

use windows::Win32::Foundation::ERROR_CANCELLED;
use windows::Win32::UI::Shell::{
    ILFree, SEE_MASK_INVOKEIDLIST, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHGetIDListFromObject,
    SHOpenFolderAndSelectItems, SHParseDisplayName, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{Error, HSTRING, PCWSTR, Result, w};

use crate::App;
use crate::com::{Com, item_for_app};

/// Returns at once: the shell can take seconds, and a UAC prompt as long as the user likes, so the
/// work happens on its own thread and its failures go to the log. `admin` asks to run elevated.
pub fn launch(app: &App, admin: bool) -> Result<()> {
    let app = app.clone();
    on_thread(format!("starting {}", app.name), move || run(&app, admin))
}

/// Opens the folder a file or folder is in, with that one selected. Returns at once, like `launch`.
pub fn show_in_folder(path: &Path) {
    let (what, path) = (format!("showing {}", path.display()), HSTRING::from(path));
    let started = on_thread(what, move || {
        let _com = Com::init();
        let mut item = std::ptr::null_mut();
        unsafe {
            SHParseDisplayName(&path, None, &mut item, 0, None)?;
            let shown = SHOpenFolderAndSelectItems(item, None, 0);
            ILFree(Some(item));
            shown
        }
    });
    if let Err(e) = started {
        cc_base::log!("no thread to show a file with: {e}");
    }
}

fn on_thread(what: String, job: impl FnOnce() -> Result<()> + Send + 'static) -> Result<()> {
    let job = move || match job() {
        // Saying no to the UAC prompt is an answer, not an error.
        Err(e) if e.code() != ERROR_CANCELLED.to_hresult() => cc_base::log!("{what}: {e}"),
        _ => {}
    };
    let spawned = std::thread::Builder::new().name("cc-launch".into()).spawn(|| cc_base::no_panic((), job));
    spawned.map(drop).map_err(|_| Error::from_thread())
}

fn run(app: &App, admin: bool) -> Result<()> {
    let _com = Com::init();
    let item = item_for_app(app)?;
    let pidl = unsafe { SHGetIDListFromObject(&item)? };
    // No inherited handles, and nothing ties the new process's life to ours.
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // NOASYNC: this thread ends as soon as the call returns.
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_NOASYNC,
        lpVerb: if admin { w!("runas") } else { PCWSTR::null() },
        lpIDList: pidl.cast(),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    let result = unsafe { ShellExecuteExW(&mut info) };
    unsafe { ILFree(Some(pidl)) };
    result
}
