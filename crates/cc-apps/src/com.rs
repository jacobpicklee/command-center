//! COM setup and the two shell item reads everything else is built from.

use cc_base::wide;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FOLDERID_AppsFolder, IShellItem, IShellItem2, KF_FLAG_DEFAULT, SHCreateItemFromParsingName,
    SHCreateItemInKnownFolder, SIGDN,
};
use windows::core::{PCWSTR, PWSTR, Result};

use crate::{App, AppKind};

/// COM for the current thread while this lives. Declare it before anything holding a COM object.
pub(crate) struct Com(bool);

impl Com {
    pub fn init() -> Com {
        // Failure means the thread already runs COM in another mode, which works as well.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Com(hr.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub(crate) fn item_for_path(path: &str) -> Result<IShellItem2> {
    let path = wide(path);
    unsafe { SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None) }
}

/// The shell object behind an app, whichever kind it is.
pub(crate) fn item_for_app(app: &App) -> Result<IShellItem> {
    let id = wide(&app.id);
    let id = PCWSTR(id.as_ptr());
    unsafe {
        match app.kind {
            // Not "shell:AppsFolder\id": many ids are themselves paths.
            AppKind::Shell => SHCreateItemInKnownFolder(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, id),
            AppKind::Shortcut => SHCreateItemFromParsingName(id, None),
        }
    }
}

pub(crate) fn display_name(item: &IShellItem2, form: SIGDN) -> Option<String> {
    take(unsafe { item.GetDisplayName(form) }.ok()?)
}

/// A string property, empty when the item has none.
pub(crate) fn property(item: &IShellItem2, key: &PROPERTYKEY) -> String {
    unsafe { item.GetString(key) }.ok().and_then(take).unwrap_or_default()
}

/// Copies and frees a string the shell allocated.
fn take(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let owned = String::from_utf16_lossy(unsafe { text.as_wide() });
    unsafe { CoTaskMemFree(Some(text.0.cast_const().cast())) };
    Some(owned)
}
