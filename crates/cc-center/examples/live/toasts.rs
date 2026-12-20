//! A sender of toasts that exists only during the test. As in cc-notify's example.

use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteTreeW, RegSetKeyValueW};
use windows::Win32::UI::Notifications::{
    INotificationActivationCallback, INotificationActivationCallback_Impl, NOTIFICATION_USER_INPUT_DATA,
};
use windows::core::{BOOL, GUID, HSTRING, IUnknown, Interface, PCWSTR, Ref, Result, implement};

pub const AUMID: &str = "CommandCenter.CenterLiveTest";
const ACTIVATOR: u128 = 0x3D0C2C0A_7B43_4B0E_8C50_0C1B1A7E64F1;

/// The launch texts of the toasts that were clicked.
type Clicks = Arc<Mutex<Vec<String>>>;

pub struct TestApp(u32);

impl TestApp {
    pub fn register(clicks: Clicks) -> Result<TestApp> {
        let app = unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let factory: IClassFactory = Factory(clicks).into();
            let class = GUID::from_u128(ACTIVATOR);
            TestApp(CoRegisterClassObject(&class, &factory, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE)?)
        };
        let activator = format!("{{{:?}}}", GUID::from_u128(ACTIVATOR));
        for (name, value) in [("DisplayName", "command-center test"), ("CustomActivator", activator.as_str())] {
            let (key, name) = (HSTRING::from(Self::key()), HSTRING::from(name));
            let data: Vec<u16> = value.encode_utf16().chain([0]).collect();
            let size = (data.len() * 2) as u32;
            let data = Some(data.as_ptr().cast());
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, &name, REG_SZ.0, data, size) }.ok()?;
        }
        Ok(app)
    }

    fn key() -> String {
        format!(r"Software\Classes\AppUserModelId\{AUMID}")
    }

    pub fn show(&self, attributes: &str, content: &str) -> Result<()> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(format!(
            "<toast {attributes}><visual><binding template='ToastGeneric'>{content}</binding></visual></toast>"
        )))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        toast.SetSuppressPopup(true)?;
        ToastNotificationManager::CreateToastNotifierWithId(&AUMID.into())?.Show(&toast)
    }

    /// How many Windows still has.
    pub fn count(&self) -> u32 {
        let history = ToastNotificationManager::History().and_then(|h| h.GetHistoryWithId(&AUMID.into()));
        history.and_then(|h| h.Size()).unwrap_or(u32::MAX)
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        if let Ok(history) = ToastNotificationManager::History() {
            let _ = history.ClearWithId(&AUMID.into());
        }
        // Windows adds the second key when a sender shows its first toast.
        let settings = format!(r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\{AUMID}");
        for key in [Self::key(), settings] {
            let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) };
        }
        let _ = unsafe { CoRevokeClassObject(self.0) };
    }
}

#[implement(IClassFactory)]
struct Factory(Clicks);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, _: Ref<IUnknown>, iid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        let activator: INotificationActivationCallback = Activator(self.0.clone()).into();
        unsafe { activator.query(iid, out).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

#[implement(INotificationActivationCallback)]
struct Activator(Clicks);

impl INotificationActivationCallback_Impl for Activator_Impl {
    fn Activate(&self, _: &PCWSTR, launch: &PCWSTR, _: *const NOTIFICATION_USER_INPUT_DATA, _: u32) -> Result<()> {
        let launch = unsafe { launch.to_string() }.unwrap_or_default();
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(launch);
        Ok(())
    }
}
