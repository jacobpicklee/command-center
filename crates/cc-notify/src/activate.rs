//! What a click on a toast does.
//!
//! A `protocol` toast is a link. Any other is handed to the COM class its app registered, with the toast's launch
//! text. Apps that registered none (older desktop apps, and UWP apps that only handle toasts themselves) cannot be
//! told which toast was clicked, so their window comes forward or they are started.

use std::mem::size_of;
use std::path::{Path, PathBuf};

use windows::ApplicationModel::AppInfo;
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HWND, LPARAM};
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_AppUserModel_ToastActivatorCLSID};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CLSIDFromString, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Registry::HKEY_CLASSES_ROOT;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Notifications::INotificationActivationCallback;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    IShellItem, IShellItem2, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHCreateItemFromParsingName, SHELLEXECUTEINFOW,
    ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow, ShowWindowAsync,
};
use windows::core::{BOOL, GUID, HSTRING, IUnknown, PCWSTR, PWSTR, h, w};

use crate::logo::reg_string;
use crate::toast::{attr, children, load};

/// True if an app took it. Can take long, since the app may have to start.
pub fn open(aumid: &str, launch: &str, activation: &str) -> bool {
    let handled = match activation {
        "protocol" => open_link(launch),
        "foreground" | "background" => call_activator(aumid, launch),
        _ => false,
    };
    // Without launch text the app cannot tell which toast was clicked, and may do nothing visible.
    if handled && !launch.is_empty() { true } else { show_app(aumid) || handled }
}

/// The folder a packaged app is installed in.
pub fn install_folder(aumid: &str) -> Option<PathBuf> {
    // The listener's own AppInfo does not implement Package, a fresh one does.
    let package = AppInfo::GetFromAppUserModelId(&HSTRING::from(aumid)).ok()?.Package().ok()?;
    let path = package.InstalledPath().ok()?.to_os_string();
    (!path.is_empty()).then(|| path.into())
}

fn open_link(link: &str) -> bool {
    is_link(link) && shell_open(link)
}

/// A URI with a real scheme. A `file:` URI is a program or share the sender chose, not a link, and one letter is a
/// drive.
fn is_link(link: &str) -> bool {
    let Some((scheme, _)) = link.split_once(':') else { return false };
    scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
        && !scheme.eq_ignore_ascii_case("file")
}

fn shell_open(target: &str) -> bool {
    let target = HSTRING::from(target);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // NOASYNC because this thread ends right after.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(target.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        ShellExecuteExW(&mut info).is_ok()
    }
}

fn call_activator(aumid: &str, launch: &str) -> bool {
    let Some(class) = find_activator(aumid) else { return false };
    let result = unsafe {
        // Only ever out of process, so the app's code does not load into ours.
        CoCreateInstance::<_, INotificationActivationCallback>(&class, None::<&IUnknown>, CLSCTX_LOCAL_SERVER).and_then(
            |activator| {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                activator.Activate(&HSTRING::from(aumid), &HSTRING::from(launch), &[])
            },
        )
    };
    if let Err(e) = &result {
        cc_base::log!("the toast activator of {aumid} failed: {e}");
    }
    result.is_ok()
}

/// Registered in the registry, on the Start menu shortcut, or in the package manifest.
fn find_activator(aumid: &str) -> Option<GUID> {
    if aumid.is_empty() {
        return None;
    }
    let key = HSTRING::from(format!(r"AppUserModelId\{aumid}"));
    reg_string(HKEY_CLASSES_ROOT, PCWSTR(key.as_ptr()), w!("CustomActivator"))
        .and_then(|class| parse_guid(&class))
        .or_else(|| shortcut_activator(aumid))
        .or_else(|| {
            let (_, app) = aumid.split_once('!')?;
            let manifest = std::fs::read_to_string(install_folder(aumid)?.join("AppxManifest.xml")).ok()?;
            manifest_activator(&manifest, app)
        })
}

fn shortcut_activator(aumid: &str) -> Option<GUID> {
    ["APPDATA", "PROGRAMDATA"].into_iter().find_map(|var| {
        let root = PathBuf::from(std::env::var_os(var)?).join(r"Microsoft\Windows\Start Menu\Programs");
        search_shortcuts(&root, aumid, 0)
    })
}

fn search_shortcuts(dir: &Path, aumid: &str, depth: u32) -> Option<GUID> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            return if depth < 8 { search_shortcuts(&path, aumid, depth + 1) } else { None };
        }
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            return None;
        }
        unsafe {
            let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(path.as_path()), None).ok()?;
            let id = take_string(item.GetString(&PKEY_AppUserModel_ID).ok()?);
            if id != aumid {
                return None;
            }
            item.GetCLSID(&PKEY_AppUserModel_ToastActivatorCLSID).ok()
        }
    })
}

/// `<Application Id=..><Extensions><desktop:Extension><desktop:ToastNotificationActivation ToastActivatorCLSID=..>`
fn manifest_activator(manifest: &str, app: &str) -> Option<GUID> {
    let root = load(manifest.trim_start_matches('\u{feff}')).ok()?.DocumentElement().ok()?;
    let named = |name: &'static str| {
        move |e: &windows::Data::Xml::Dom::XmlElement| {
            let tag = e.TagName().unwrap_or_default().to_string_lossy();
            tag.rsplit(':').next() == Some(name)
        }
    };
    let apps = children(&root).find(named("Applications"))?;
    let app = children(&apps).find(|e| named("Application")(e) && attr(e, h!("Id")) == app)?;
    let extensions = children(&app).find(named("Extensions"))?;
    let activation = children(&extensions).flat_map(|e| children(&e)).find(named("ToastNotificationActivation"))?;
    parse_guid(&attr(&activation, h!("ToastActivatorCLSID")))
}

fn parse_guid(text: &str) -> Option<GUID> {
    let text = HSTRING::from(format!("{{{}}}", text.trim().trim_matches(['{', '}'])));
    unsafe { CLSIDFromString(&text) }.ok()
}

fn show_app(aumid: &str) -> bool {
    if aumid.is_empty() {
        return false;
    }
    if let Some(hwnd) = window_of(aumid) {
        return unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd).as_bool()
        };
    }
    let target = format!(r"shell:AppsFolder\{aumid}");
    // Windows opens the folder itself for an app it does not know.
    let known = unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(target.as_str()), None) };
    known.is_ok() && shell_open(&target)
}

fn window_of(aumid: &str) -> Option<HWND> {
    struct Search<'a> {
        aumid: &'a str,
        found: Option<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, search: LPARAM) -> BOOL {
        let search = unsafe { &mut *(search.0 as *mut Search) };
        cc_base::no_panic(true, || {
            if unsafe { IsWindowVisible(hwnd) }.as_bool() && !is_core_window(hwnd) && belongs_to(hwnd, search.aumid) {
                search.found = Some(hwnd);
            }
            search.found.is_none()
        })
        .into()
    }
    let mut search = Search { aumid, found: None };
    // Reports an error when stopped early, which is how a match ends it.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&raw mut search as isize)) };
    search.found
}

/// A minimized Store app leaves this inner window behind; the frame around it is the one to restore.
fn is_core_window(hwnd: HWND) -> bool {
    let mut name = [0u16; 64];
    unsafe { GetClassNameW(hwnd, &mut name) };
    cc_base::from_wide(&name) == "Windows.UI.Core.CoreWindow"
}

fn belongs_to(hwnd: HWND, aumid: &str) -> bool {
    let own = unsafe {
        SHGetPropertyStoreForWindow::<IPropertyStore>(hwnd)
            .and_then(|store| store.GetValue(&PKEY_AppUserModel_ID))
            .map(|value| value.to_string())
            .unwrap_or_default()
    };
    if own.is_empty() { process_aumid(hwnd).as_deref() == Some(aumid) } else { own == aumid }
}

fn process_aumid(hwnd: HWND) -> Option<String> {
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    let status = unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let status = GetApplicationUserModelId(process, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(process);
        status
    };
    (status == ERROR_SUCCESS).then(|| cc_base::from_wide(&buf))
}

unsafe fn take_string(text: PWSTR) -> String {
    let copy = String::from_utf16_lossy(text.as_wide());
    CoTaskMemFree(Some(text.0.cast()));
    copy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links() {
        for link in ["https://example.com", "ms-settings:about", "Discord:x", "a+b.c-d:"] {
            assert!(is_link(link), "{link}");
        }
        for link in ["", "cmd.exe", r"C:\a.exe", "file:///C:/a.exe", "FILE:x", ":x", "1a:x", r"\\s\a:b", "a b:c"] {
            assert!(!is_link(link), "{link}");
        }
    }

    #[test]
    fn manifest() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
            <Package xmlns="urn:a" xmlns:desktop="urn:d" xmlns:com="urn:c"><Applications>
              <Application Id="Other"/>
              <Application Id="App"><Extensions>
                <com:Extension Category="windows.comServer"><com:ComServer/></com:Extension>
                <desktop:Extension Category="windows.toastNotificationActivation">
                  <desktop:ToastNotificationActivation ToastActivatorCLSID="53e31837-6600-4a81-9395-75cffe746f94"/>
                </desktop:Extension></Extensions></Application></Applications></Package>"#;
        let class = GUID::from_u128(0x53e31837_6600_4a81_9395_75cffe746f94);
        assert_eq!(manifest_activator(xml, "App"), Some(class));
        assert_eq!(manifest_activator(&format!("\u{feff}{xml}"), "App"), Some(class));
        assert_eq!(manifest_activator(xml, "Other"), None);
        assert_eq!(manifest_activator(xml, "Missing"), None);
        assert_eq!(manifest_activator("broken", "App"), None);
    }

    #[test]
    fn guids() {
        let class = GUID::from_u128(0x53e31837_6600_4a81_9395_75cffe746f94);
        assert_eq!(parse_guid("{53E31837-6600-4A81-9395-75CFFE746F94}"), Some(class));
        assert_eq!(parse_guid(" 53e31837-6600-4a81-9395-75cffe746f94 "), Some(class));
        assert_eq!(parse_guid(""), None);
        assert_eq!(parse_guid("nonsense"), None);
    }
}
