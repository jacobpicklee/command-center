//! Everything that reaches outside the panel: starting apps, the power buttons and who the user is.

use crate::nav::Power;
use cc_apps::{App, Usage};
use cc_core::{Result, log};
use cc_sys::session;
use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
use windows::core::PWSTR;

/// What the module does to the PC. Tests and examples put their own functions here.
#[derive(Clone, Copy)]
pub struct Effects {
    /// Every power button ends up here, after its question if it has one.
    pub power: fn(Power) -> Result<()>,
    /// Starts an app, as administrator if asked, and counts it.
    pub open: fn(&App, bool, &mut Usage),
}

impl Default for Effects {
    fn default() -> Effects {
        Effects { power: session_power, open: open_app }
    }
}

fn session_power(power: Power) -> Result<()> {
    match power {
        Power::Lock => session::lock(),
        Power::Sleep => session::sleep(),
        Power::Restart => session::restart(),
        Power::ShutDown => session::shut_down(),
    }
}

fn open_app(app: &App, admin: bool, usage: &mut Usage) {
    // The app starts from another thread after our panel is gone, so hand over the right to the
    // foreground now, while we still have it.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    match cc_apps::launch(app, admin) {
        Ok(()) => usage.record(&app.id),
        Err(e) => log!("start: {}: {e}", app.name),
    }
}

/// The display name, or the account name. Can ask a domain controller, so call it from a worker.
pub fn user_name() -> String {
    let mut name = [0u16; 128];
    let mut len = name.len() as u32;
    let ok = unsafe { GetUserNameExW(NameDisplay, Some(PWSTR(name.as_mut_ptr())), &mut len) } != 0;
    let display = if ok { String::from_utf16_lossy(&name[..(len as usize).min(name.len())]) } else { String::new() };
    match display.trim() {
        "" => std::env::var("USERNAME").unwrap_or_default(),
        name => name.to_owned(),
    }
}

pub fn enter_is_down() -> bool {
    unsafe { GetAsyncKeyState(VK_RETURN.0 as i32) < 0 }
}
