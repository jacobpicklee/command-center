//! Do not disturb, through the shell's undocumented quiet hours object.

use std::sync::Mutex;

use cc_base::Callback;
use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::core::{Error, GUID, HRESULT, HSTRING, IUnknown, PCWSTR, PWSTR, Result};
use windows_core::interface;

use crate::com::Com;
use crate::wnf;

const SETTINGS: GUID = GUID::from_u128(0xF53321FA_34F8_4B7F_B9A3_361877CB94CF);
const OFF: &str = "Microsoft.QuietHoursProfile.Unrestricted";
const PRIORITY_ONLY: &str = "Microsoft.QuietHoursProfile.PriorityOnly";
const ALARMS_ONLY: &str = "Microsoft.QuietHoursProfile.AlarmsOnly";

#[interface("6BFF4732-81EC-4FFB-AE67-B6C1BC29631F")]
unsafe trait IQuietHoursSettings: IUnknown {
    fn get_user_selected_profile(&self, id: *mut PWSTR) -> HRESULT;
    fn put_user_selected_profile(&self, id: PCWSTR) -> HRESULT;
}

/// Stops the callbacks when dropped. One that is already running may still arrive.
pub struct Watch {
    _changes: wnf::Subscription,
}

/// `None` if Windows does not say. Asks another process, which can block: on the UI thread use `watch`.
pub fn get() -> Option<bool> {
    let _com = Com::mta();
    is_on(&read().ok()?)
}

/// Returns at once and applies the change on a short-lived thread. `watch` reports it once it is done. A failure
/// is only logged, so show what `watch` says rather than what was asked for.
pub fn set(on: bool) -> Result<()> {
    std::thread::Builder::new().name("cc-dnd".into()).spawn(move || {
        if let Err(e) = write(on) {
            cc_base::log!("do not disturb could not be changed: {e}");
        }
    })?;
    Ok(())
}

/// Reports the current state soon after the call, and then every change.
pub fn watch(on_change: Callback<bool>) -> Result<Watch> {
    let last = Mutex::new(None);
    let changed = move || {
        // Held while reading, so two changes in a row cannot be reported in the wrong order.
        let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
        let now = get();
        if let Some(on) = now
            && *last != now
        {
            *last = now;
            on_change(on);
        }
    };
    match wnf::subscribe(wnf::QUIET_HOURS_PROFILE, changed) {
        Some(changes) => Ok(Watch { _changes: changes }),
        None => Err(Error::new(E_NOTIMPL, "Windows sends no do not disturb events")),
    }
}

fn is_on(profile: &str) -> Option<bool> {
    match profile {
        OFF => Some(false),
        PRIORITY_ONLY | ALARMS_ONLY => Some(true),
        _ => None,
    }
}

fn settings() -> Result<IQuietHoursSettings> {
    unsafe { CoCreateInstance(&SETTINGS, None::<&IUnknown>, CLSCTX_LOCAL_SERVER) }
}

fn read() -> Result<String> {
    let mut id = PWSTR::null();
    unsafe {
        settings()?.get_user_selected_profile(&mut id).ok()?;
        if id.is_null() {
            return Ok(String::new());
        }
        let text = String::from_utf16_lossy(id.as_wide());
        CoTaskMemFree(Some(id.0.cast()));
        Ok(text)
    }
}

fn write(on: bool) -> Result<()> {
    let _com = Com::mta();
    let id = HSTRING::from(if on { PRIORITY_ONLY } else { OFF });
    unsafe { settings()?.put_user_selected_profile(PCWSTR(id.as_ptr())).ok() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_profiles() {
        assert_eq!(is_on(OFF), Some(false));
        assert_eq!(is_on(PRIORITY_ONLY), Some(true));
        assert_eq!(is_on(ALARMS_ONLY), Some(true));
        assert_eq!(is_on(""), None);
        assert_eq!(is_on("Microsoft.QuietHoursProfile.New"), None);
    }
}
