//! Live check. Prints counts, app names and text lengths, never the text of a notification.
//!
//! `notify [seconds]`  show the list and its changes
//! `notify test`       raise own toasts without a banner, remove one, activate one, clean up
//! `notify dnd`        switch do not disturb and put it back

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use cc_notify::{Note, Notifications, dnd};
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoInitializeEx, CoRegisterClassObject, CoRevokeClassObject,
    IClassFactory, IClassFactory_Impl, REGCLS_MULTIPLEUSE,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteTreeW, RegSetKeyValueW};
use windows::Win32::UI::Notifications::{
    INotificationActivationCallback, INotificationActivationCallback_Impl, NOTIFICATION_USER_INPUT_DATA,
};
use windows::core::{BOOL, GUID, HSTRING, IUnknown, Interface, PCWSTR, Ref, Result, implement};

const AUMID: &str = "CommandCenter.NotifyLiveTest";
const ACTIVATOR: &str = "{6A0F1E52-3C0B-4C6B-9D0E-5B7B7C1D2E90}";

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    match std::env::args().nth(1).as_deref() {
        Some("test") => live_test(),
        Some("dnd") => dnd_test(),
        seconds => watch(seconds.and_then(|s| s.parse().ok()).unwrap_or(5)),
    }
}

fn start() -> Result<(Notifications, Receiver<Vec<Note>>)> {
    let (tx, rx) = channel();
    let notifications = Notifications::start(Arc::new(move |notes| drop(tx.send(notes))))?;
    Ok((notifications, rx))
}

fn watch(seconds: u64) -> Result<()> {
    let begin = Instant::now();
    let (notifications, rx) = start()?;
    while let Ok(notes) = rx.recv_timeout(Duration::from_secs(seconds).saturating_sub(begin.elapsed())) {
        println!("{:.2?}: {} notifications, access {:?}", begin.elapsed(), notes.len(), notifications.access());
        for n in &notes {
            println!(
                "  {:>10} {:<24} title {:>3}  body {:>4}  via {:>2}  {:>5} min old  logo {:?}",
                n.id,
                n.app,
                n.title.len(),
                n.body.len(),
                n.attribution.len(),
                n.time.elapsed().map_or(0, |t| t.as_secs() / 60),
                n.logo.as_ref().map(|i| (i.w, i.h)),
            );
        }
    }
    Ok(())
}

fn live_test() -> Result<()> {
    let clicks = Arc::new(Mutex::new(Vec::new()));
    let sender = TestApp::register(clicks.clone())?;
    let (notifications, rx) = start()?;
    let mut latest = Latest { rx, notes: Vec::new() };
    latest.until("first list", |_| true);
    let foreign = |notes: &[Note]| notes.iter().filter(|n| n.aumid != AUMID).map(|n| n.id).collect::<Vec<_>>();
    let before = foreign(&latest.notes);
    println!("{} notifications of other apps, access {:?}", before.len(), notifications.access());

    let logo = format!(r"{}\Web\Wallpaper\Windows\img0.jpg", std::env::var("SystemRoot").unwrap_or_default());
    let begin = Instant::now();
    sender.show("launch='one'", "ToastGeneric", "<text>One</text>")?;
    sender.show(
        "launch='a=1&amp;b=2' displayTimestamp='2026-01-02T03:04:05Z'",
        "ToastGeneric",
        &format!(
            "<text>Three</text><text>first</text><text>second</text><text placement='attribution'>via test</text>\
             <image placement='appLogoOverride' src='{logo}'/>"
        ),
    )?;
    let old = format!("<image id='1' src='{logo}'/><text id='1'>Old</text><text id='2'>template</text>");
    sender.show("launch='old'", "ToastImageAndText02", &old)?;
    sender.show(
        "launch='g'",
        "ToastGeneric",
        "<text>Group</text><group><subgroup><text>inside</text></subgroup></group>",
    )?;
    latest.until("four toasts arrive", |notes| notes.iter().filter(|n| n.aumid == AUMID).count() == 4);
    println!("  {:.0?} after the first was raised", begin.elapsed());

    let find = |notes: &[Note], title: &str| notes.iter().find(|n| n.aumid == AUMID && n.title == title).cloned();
    let one = find(&latest.notes, "One").expect("one line");
    let three = find(&latest.notes, "Three").expect("three lines");
    let group = find(&latest.notes, "Group").expect("group");
    assert_eq!((one.app.as_str(), one.body.as_str(), &one.logo), ("command-center test", "", &None));
    assert!(one.time.elapsed().is_ok_and(|t| t < Duration::from_secs(60)), "arrival time");
    assert_eq!((three.body.as_str(), three.attribution.as_str()), ("first\nsecond", "via test"));
    assert_eq!(three.time, SystemTime::UNIX_EPOCH + Duration::from_secs(1_767_323_045), "time given by the app");
    assert_eq!(three.logo.map(|i| (i.w, i.h)), Some((32, 20)));
    assert_eq!(group.body, "inside");
    let old = find(&latest.notes, "Old").expect("old template");
    assert_eq!((old.body.as_str(), old.logo.is_some()), ("template", true));
    assert!(latest.notes.is_sorted_by_key(|n| std::cmp::Reverse(n.time)), "newest first");

    let begin = Instant::now();
    notifications.remove(one.id);
    latest.until("only the removed one is gone", |notes| {
        find(notes, "One").is_none() && find(notes, "Three").is_some() && find(notes, "Group").is_some()
    });
    println!("  {:.0?}", begin.elapsed());

    notifications.activate(three.id);
    latest.until("the activated one is gone", |notes| find(notes, "Three").is_none());
    assert_eq!(*clicks.lock().unwrap(), [(AUMID.to_string(), "a=1&b=2".to_string())]);
    println!("  its app got the launch text");

    ToastNotificationManager::History()?.ClearWithId(&AUMID.into())?;
    latest.until("a change made elsewhere arrives", |notes| notes.iter().all(|n| n.aumid != AUMID));
    let after = foreign(&latest.notes);
    assert!(before.iter().all(|id| after.contains(id)), "a notification of another app went missing");

    let begin = Instant::now();
    drop(notifications);
    println!("dropped in {:.1?}", begin.elapsed());
    // The worker owns the callback, so the channel closes when it has ended.
    while latest.rx.recv_timeout(Duration::from_secs(5)).is_ok() {}
    println!("worker ended after {:.1?}\nall passed", begin.elapsed());
    Ok(())
}

struct Latest {
    rx: Receiver<Vec<Note>>,
    notes: Vec<Note>,
}

impl Latest {
    fn until(&mut self, what: &str, done: impl Fn(&[Note]) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            self.notes = self.rx.recv_timeout(left).unwrap_or_else(|_| panic!("timed out: {what}"));
            if done(&self.notes) {
                return println!("ok: {what}");
            }
        }
    }
}

/// A sender of toasts that exists only during the test: its name and activator in the registry, its class object here.
struct TestApp(u32);

impl TestApp {
    fn register(clicks: Clicks) -> Result<TestApp> {
        let app = unsafe {
            let factory: IClassFactory = Factory(clicks).into();
            TestApp(CoRegisterClassObject(
                &GUID::from_u128(0x6A0F1E52_3C0B_4C6B_9D0E_5B7B7C1D2E90),
                &factory,
                CLSCTX_LOCAL_SERVER,
                REGCLS_MULTIPLEUSE,
            )?)
        };
        for (name, value) in [("DisplayName", "command-center test"), ("CustomActivator", ACTIVATOR)] {
            let (key, name) = (HSTRING::from(Self::key()), HSTRING::from(name));
            let data = cc_base::wide(value);
            let size = (data.len() * 2) as u32;
            let data = Some(data.as_ptr().cast());
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, &name, REG_SZ.0, data, size) }.ok()?;
        }
        Ok(app)
    }

    fn key() -> String {
        format!(r"Software\Classes\AppUserModelId\{AUMID}")
    }

    fn show(&self, attributes: &str, template: &str, content: &str) -> Result<()> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(format!(
            "<toast {attributes}><visual><binding template='{template}'>{content}</binding></visual></toast>"
        )))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        toast.SetSuppressPopup(true)?;
        ToastNotificationManager::CreateToastNotifierWithId(&AUMID.into())?.Show(&toast)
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

type Clicks = Arc<Mutex<Vec<(String, String)>>>;

#[implement(IClassFactory)]
struct Factory(Clicks);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, _: Ref<IUnknown>, iid: *const GUID, out: *mut *mut std::ffi::c_void) -> Result<()> {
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
    fn Activate(&self, aumid: &PCWSTR, launch: &PCWSTR, _: *const NOTIFICATION_USER_INPUT_DATA, _: u32) -> Result<()> {
        let text = |s: &PCWSTR| unsafe { s.to_string() }.unwrap_or_default();
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push((text(aumid), text(launch)));
        Ok(())
    }
}

fn dnd_test() -> Result<()> {
    let begin = Instant::now();
    let Some(original) = dnd::get() else {
        println!("do not disturb is not available");
        return Ok(());
    };
    println!("do not disturb is {original}, read in {:.1?}", begin.elapsed());
    if original {
        println!("it is on, maybe as alarms only, which could not be put back: not touched");
        return Ok(());
    }
    let (tx, rx) = channel();
    let watch = dnd::watch(Arc::new(move |on| _ = tx.send(on)))?;
    let next = |what: &str| println!("{what}: {:?}", rx.recv_timeout(Duration::from_secs(3)));
    next("watch reports at the start");
    for on in [!original, original] {
        let begin = Instant::now();
        dnd::set(on)?;
        let returned = begin.elapsed();
        next(&format!("set({on}) returned in {returned:.1?}, watch reports"));
        println!("  after {:.1?}, get says {:?}", begin.elapsed(), dnd::get());
    }
    if dnd::get() != Some(original) {
        dnd::set(original)?;
        std::thread::sleep(Duration::from_secs(1));
    }
    drop(watch);
    println!("left as it was: {}", dnd::get() == Some(original));
    Ok(())
}
