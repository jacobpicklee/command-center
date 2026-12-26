//! The monitors, their own settings and how Windows drives them.
//!
//! A monitor cannot tell us that something changed, so it is only asked while somebody looks: from
//! [`Monitors::start`] until that is dropped. Answers take 60 ms each, so every monitor has a thread of its own and
//! the state fills up bit by bit.

mod ddc;
mod known;
pub mod modes;
pub mod vcp;

use cc_base::{Callback, from_wide, keep_mta, log, no_panic, wide};
use ddc::{Ddc, Reply};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};
use vcp::{Code, Listed};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{ERROR_SUCCESS, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::core::{BOOL, PCWSTR, Result};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Answer {
    #[default]
    Waiting,
    Yes,
    /// It has no DDC/CI, or that is turned off in its menu.
    No,
}

/// A setting between 0 and `most`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    pub code: Code,
    pub now: u16,
    /// Never 0.
    pub most: u16,
}

impl Level {
    /// 0.0 to 1.0
    pub fn share(&self) -> f32 {
        self.now as f32 / self.most as f32
    }

    /// The value for a share, in whole percent.
    pub fn at(&self, share: f32) -> u16 {
        ((share.clamp(0.0, 1.0) * 100.0).round() / 100.0 * self.most as f32).round() as u16
    }
}

/// A setting that is one of a few values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub code: Code,
    /// `None` if the monitor's answer makes no sense.
    pub now: Option<u8>,
    pub values: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Monitor {
    /// The same as long as it stays in its socket.
    pub id: String,
    pub name: String,
    /// What Windows calls its place, such as `\\.\DISPLAY1`.
    pub device: String,
    pub primary: bool,
    /// Top left corner on the desktop.
    pub at: (i32, i32),
    pub answer: Answer,
    /// Everything it has was read once. Never true with [`Depth::Brightness`].
    pub complete: bool,
    pub levels: Vec<Level>,
    pub choices: Vec<Choice>,
    /// Which of the `vcp::RESET_..` it has.
    pub resets: Vec<Code>,
    pub turns_off: bool,
    pub modes: Option<modes::Modes>,
}

impl Monitor {
    pub fn level(&self, code: Code) -> Option<&Level> {
        self.levels.iter().find(|l| l.code == code)
    }
    pub fn choice(&self, code: Code) -> Option<&Choice> {
        self.choices.iter().find(|c| c.code == code)
    }
}

/// How much to ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    Brightness,
    Everything,
}

/// Dropping it ends the threads: each still writes what it was asked to, without anybody waiting for that.
pub struct Monitors {
    shared: Arc<Shared>,
}

struct Shared {
    inner: Mutex<Inner>,
    on_change: Callback<Vec<Monitor>>,
}

#[derive(Default)]
struct Inner {
    slots: Vec<Slot>,
    closed: bool,
}

struct Slot {
    monitor: Monitor,
    /// Not sent to the monitor yet. At most one value for each code.
    wanted: Vec<(Code, u16)>,
    /// Wakes the thread. Without it, the thread ends.
    wake: Option<Sender<()>>,
}

impl Shared {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Reports while the lock is held, so that reports arrive in order. The callback only queues a message.
    fn report(&self, inner: &Inner) {
        if !inner.closed {
            let list = inner.slots.iter().map(|s| s.monitor.clone()).collect();
            no_panic((), || (self.on_change)(list));
        }
    }

    fn change(&self, slot: usize, change: impl FnOnce(&mut Slot)) {
        let mut inner = self.inner();
        if let Some(slot) = inner.slots.get_mut(slot) {
            let before = slot.monitor.clone();
            change(slot);
            if slot.monitor != before {
                self.report(&inner);
            }
        }
    }
}

impl Monitors {
    /// Calls back with all monitors, from the left to the right, and again whenever more is known about one.
    pub fn start(depth: Depth, on_change: Callback<Vec<Monitor>>) -> Result<Monitors> {
        let shared = Arc::new(Shared { inner: Mutex::default(), on_change });
        let own = shared.clone();
        spawn(move || {
            let found = find();
            let mut inner = own.inner();
            if inner.closed {
                return;
            }
            for (slot, Found { monitor, source }) in found.into_iter().enumerate() {
                let (wake, woken) = channel();
                let (shared, id, device) = (own.clone(), monitor.id.clone(), monitor.device.clone());
                inner.slots.push(Slot { monitor, wanted: Vec::new(), wake: Some(wake) });
                let run = move || {
                    if depth == Depth::Everything {
                        let modes = modes::read(&device);
                        shared.change(slot, |s| s.monitor.modes = modes);
                    }
                    serve(&shared, slot, &id, source, depth, &woken);
                };
                if let Err(e) = spawn(run) {
                    log!("no thread for a monitor: {e}");
                }
            }
            own.report(&inner);
        })?;
        Ok(Monitors { shared })
    }

    /// Changes a setting. The state has the new value at once, and the monitor follows.
    pub fn set(&self, id: &str, code: Code, value: u16) {
        let mut inner = self.shared.inner();
        let Some(slot) = inner.slots.iter_mut().find(|s| s.monitor.id == id) else { return };
        if let Some(level) = slot.monitor.levels.iter_mut().find(|l| l.code == code) {
            level.now = value.min(level.most);
        }
        if let Some(choice) = slot.monitor.choices.iter_mut().find(|c| c.code == code) {
            choice.now = Some(value as u8);
        }
        slot.wanted.retain(|(c, _)| *c != code);
        slot.wanted.push((code, value));
        if let Some(wake) = &slot.wake {
            let _ = wake.send(());
        }
        self.shared.report(&inner);
    }
}

impl Drop for Monitors {
    /// Does not wait for the threads: one may be in the middle of a question, and this is the UI thread.
    fn drop(&mut self) {
        let mut inner = self.shared.inner();
        inner.closed = true;
        inner.slots.iter_mut().for_each(|s| s.wake = None);
    }
}

/// Changes one setting without anything open. Tries for `patience`, as a monitor that wakes up is deaf at first.
/// False if the monitor did not take it.
pub fn set_once(id: &str, code: Code, value: u16, patience: Duration) -> bool {
    let begin = Instant::now();
    loop {
        let found = find().into_iter().find(|f| f.monitor.id == id);
        let ddc = found.and_then(|f| Ddc::open(f.source.0, f.source.1).ok()).filter(|ddc| ddc.write(code, value));
        if let Some(ddc) = ddc {
            sleep(SETTLED);
            // It may have been busy and forgotten it. One that is slow to say so gets the same value twice.
            if ddc.read(code).is_some_and(|reply| reply.now as u8 != value as u8) {
                ddc.write(code, value);
            }
            return true;
        }
        if begin.elapsed() >= patience {
            return false;
        }
        sleep(Duration::from_secs(1));
    }
}

fn spawn(run: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    let thread = std::thread::Builder::new().name("cc-monitor".into()).stack_size(256 * 1024);
    thread
        .spawn(move || {
            keep_mta();
            no_panic((), run);
        })
        .map(drop)
}

/// Asks and sets until nobody needs the monitor any more.
fn serve(shared: &Shared, slot: usize, id: &str, source: Source, depth: Depth, woken: &Receiver<()>) {
    let ddc = Ddc::open(source.0, source.1).inspect_err(|e| log!("cannot open a monitor: {e}")).ok();
    let Some(link) = ddc.map(|ddc| Link { shared, slot, ddc }) else {
        return shared.change(slot, |s| s.monitor.answer = Answer::No);
    };
    let mut last = None;
    let answers = link.ask(vcp::BRIGHTNESS, &[], &mut last);
    shared.change(slot, |s| s.monitor.answer = if answers { Answer::Yes } else { Answer::No });
    if !answers {
        return;
    }
    // Nearly every monitor has the basics, so they need not wait for the list of what it has.
    let mut listed = Listed::default();
    let (mut todo, mut ready): (VecDeque<Code>, bool) = match depth {
        Depth::Brightness => (VecDeque::new(), true),
        Depth::Everything => (BASICS.into(), false),
    };
    // When to look at everything again, because a preset or a reset moves other settings along.
    let mut again: Option<Instant> = None;
    // What was sent, and when to see whether the monitor has it.
    let (mut sent, mut check): (Vec<Sent>, Option<Instant>) = (Vec::new(), None);
    loop {
        let go_on = if !todo.is_empty() || !ready {
            woken.try_recv() != Err(TryRecvError::Disconnected)
        } else if let Some(at) = again.into_iter().chain(check).min() {
            let wait = at.saturating_duration_since(Instant::now());
            woken.recv_timeout(wait) != Err(RecvTimeoutError::Disconnected)
        } else {
            woken.recv().is_ok()
        };
        let due = |at: &mut Option<Instant>| at.take_if(|at| *at <= Instant::now()).is_some();
        if due(&mut again) {
            todo.extend(vcp::plan(&listed));
        }
        // Also at the end: the last move of a slider may still be waiting.
        for (code, value) in link.wanted() {
            if !link.ddc.write(code, value) {
                log!("a monitor did not take setting {code:02x}");
            }
            let reset = matches!(code, vcp::RESET_ALL | vcp::RESET_COLORS);
            if vcp::moves_others(code) {
                again = Some(Instant::now() + Duration::from_millis(if reset { 2500 } else { 800 }));
            }
            sent.retain(|s| s.code != code);
            if !reset {
                sent.push(Sent { code, value, tries: 3 });
                check = Some(Instant::now() + SETTLED);
            }
        }
        if !go_on {
            while !sent.is_empty() {
                sleep(SETTLED);
                link.check(&mut sent, &listed, &mut last);
            }
            return;
        }
        if due(&mut check) && link.check(&mut sent, &listed, &mut last) {
            check = Some(Instant::now() + SETTLED);
            again = again.map(|at| at.max(Instant::now() + 2 * SETTLED));
        }
        if let Some(code) = todo.pop_front() {
            link.ask(code, listed.values(code).unwrap_or_default(), &mut last);
        } else if !ready {
            ready = true;
            listed = link.listed(id);
            todo.extend(vcp::plan(&listed).into_iter().filter(|code| !BASICS.contains(code)));
        }
        if depth == Depth::Everything && ready && todo.is_empty() && again.is_none() {
            shared.change(slot, |s| s.monitor.complete = true);
        }
    }
}

/// While a monitor switches its preset or mode, it says yes to other settings and forgets them.
const SETTLED: Duration = Duration::from_millis(400);

struct Sent {
    code: Code,
    value: u16,
    /// How often to send it again.
    tries: u8,
}

const BASICS: [Code; 4] = [vcp::CONTRAST, vcp::RED, vcp::GREEN, vcp::BLUE];

struct Link<'a> {
    shared: &'a Shared,
    slot: usize,
    ddc: Ddc,
}

impl Link<'_> {
    /// Every setting the monitor has.
    fn listed(&self, id: &str) -> Listed {
        let said = known::recall(id).or_else(|| {
            let said = self.ddc.capabilities()?;
            known::remember(id, &said);
            Some(said)
        });
        let listed = Listed::parse(&said.unwrap_or_default());
        let power = listed.values(vcp::POWER).unwrap_or_default();
        self.shared.change(self.slot, |s| {
            let has = |code: &Code| listed.values(*code).is_some();
            s.monitor.resets = [vcp::RESET_COLORS, vcp::RESET_ALL].into_iter().filter(has).collect();
            s.monitor.turns_off = [vcp::POWER_ON, vcp::POWER_OFF].iter().all(|v| power.contains(v));
        });
        listed
    }

    fn wanted(&self) -> Vec<(Code, u16)> {
        self.shared.inner().slots.get_mut(self.slot).map(|s| std::mem::take(&mut s.wanted)).unwrap_or_default()
    }

    /// Sends again what the monitor did not keep, and in the end shows what it has instead. True if something was sent.
    fn check(&self, sent: &mut Vec<Sent>, listed: &Listed, last: &mut Option<Reply>) -> bool {
        sent.retain_mut(|s| {
            let values = listed.values(s.code).unwrap_or_default();
            let reply = self.ddc.read(s.code);
            let before = std::mem::replace(last, reply);
            let now = match reply {
                Some(reply) if vcp::is_choice(s.code) => chosen(reply, before, values).map(u16::from),
                reply => reply.map(|r| r.now),
            };
            if now.is_none_or(|now| now == s.value) {
                return false;
            }
            if s.tries == 0 {
                self.ask(s.code, values, last);
                return false;
            }
            s.tries -= 1;
            self.ddc.write(s.code, s.value);
            true
        });
        !sent.is_empty()
    }

    /// Reads one setting into the state. `last` is the answer to the question before.
    fn ask(&self, code: Code, values: &[u8], last: &mut Option<Reply>) -> bool {
        let reply = self.ddc.read(code);
        let before = std::mem::replace(last, reply);
        let Some(reply) = reply else { return false };
        self.shared.change(self.slot, |s| {
            // The user may have been faster than the monitor.
            let wanted = s.wanted.iter().find(|(c, _)| *c == code).map(|(_, value)| *value);
            if vcp::is_choice(code) {
                let now = wanted.map(|v| v as u8).or_else(|| chosen(reply, before, values));
                match s.monitor.choices.iter_mut().find(|c| c.code == code) {
                    Some(choice) => choice.now = now,
                    None => s.monitor.choices.push(Choice { code, now, values: values.into() }),
                }
            } else if reply.most > 0 {
                let level = Level { code, now: wanted.unwrap_or(reply.now).min(reply.most), most: reply.most };
                match s.monitor.levels.iter_mut().find(|l| l.code == code) {
                    Some(old) => *old = level,
                    None => s.monitor.levels.push(level),
                }
            }
        });
        true
    }
}

/// Only the low byte counts. Asked for a preset that is not in use, some monitors repeat their answer to the question
/// before, which could be mistaken for one of the values.
fn chosen(reply: Reply, before: Option<Reply>, values: &[u8]) -> Option<u8> {
    let now = reply.now as u8;
    (Some(reply) != before && values.contains(&now)).then_some(now)
}

/// An `HMONITOR`, and which one of the monitors that show the same picture there.
type Source = (isize, usize);

struct Found {
    monitor: Monitor,
    source: Source,
}

fn find() -> Vec<Found> {
    let names = names();
    let mut list = Vec::new();
    for (handle, info) in screens() {
        let device = from_wide(&info.szDevice);
        let r = info.monitorInfo.rcMonitor;
        for (nth, id) in ids(&device).into_iter().enumerate() {
            let name = names.iter().find(|(i, _)| i.eq_ignore_ascii_case(&id)).map(|(_, name)| name.clone());
            let monitor = Monitor {
                name: name.filter(|n| !n.is_empty()).unwrap_or_else(|| "Monitor".into()),
                id,
                device: device.clone(),
                primary: info.monitorInfo.dwFlags & PRIMARY != 0,
                at: (r.left, r.top),
                ..Default::default()
            };
            list.push(Found { monitor, source: (handle, nth) });
        }
    }
    list.sort_by_key(|f| f.monitor.at);
    list
}

/// `MONITORINFOF_PRIMARY`
const PRIMARY: u32 = 1;

fn screens() -> Vec<(isize, MONITORINFOEXW)> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        no_panic(true.into(), || {
            // SAFETY: the list below, alive for the whole call of EnumDisplayMonitors.
            let list = unsafe { &mut *(list.0 as *mut Vec<(isize, MONITORINFOEXW)>) };
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if unsafe { GetMonitorInfoW(m, (&raw mut info).cast()) }.as_bool() {
                list.push((m.0 as isize, info));
            }
            true.into()
        })
    }
    let mut list: Vec<(isize, MONITORINFOEXW)> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut list as isize)) };
    list
}

/// The device paths of the monitors that show what `device` shows.
fn ids(device: &str) -> Vec<String> {
    const INTERFACE_NAME: u32 = 1;
    let device = wide(device);
    let monitor = |n| {
        let mut d = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        let found = unsafe { EnumDisplayDevicesW(PCWSTR(device.as_ptr()), n, &mut d, INTERFACE_NAME) };
        found.as_bool().then_some(d)
    };
    let active = |d: &DISPLAY_DEVICEW| d.StateFlags.0 & DISPLAY_DEVICE_ACTIVE.0 != 0;
    (0..).map_while(monitor).filter(active).map(|d| from_wide(&d.DeviceID)).collect()
}

/// Device paths with the names the monitors have for themselves.
fn names() -> Vec<(String, String)> {
    let (mut count, mut modes) = (0, 0);
    let flags = QDC_ONLY_ACTIVE_PATHS;
    if unsafe { GetDisplayConfigBufferSizes(flags, &mut count, &mut modes) } != ERROR_SUCCESS {
        return Vec::new();
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); count as usize];
    let mut infos = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
    let done =
        unsafe { QueryDisplayConfig(flags, &mut count, paths.as_mut_ptr(), &mut modes, infos.as_mut_ptr(), None) };
    if done != ERROR_SUCCESS {
        return Vec::new();
    }
    paths.truncate(count as usize);
    let name = |path: &DISPLAYCONFIG_PATH_INFO| {
        let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            },
            ..Default::default()
        };
        let ok = unsafe { DisplayConfigGetDeviceInfo(&mut target.header) } == 0;
        ok.then(|| (from_wide(&target.monitorDevicePath), from_wide(&target.monitorFriendlyDeviceName)))
    };
    paths.iter().filter_map(name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_in_percent() {
        let level = Level { code: vcp::BRIGHTNESS, now: 64, most: 255 };
        assert_eq!(level.at(level.share()), 64);
        assert_eq!((level.at(-1.0), level.at(0.5), level.at(7.0), level.at(f32::NAN)), (0, 128, 255, 0));
        assert_eq!(Level { most: 100, ..level }.at(0.05), 5);
    }

    #[test]
    fn a_choice_the_monitor_does_not_have() {
        let reply = |now, most| Reply { now, most };
        let presets = [5, 8, 0x0B];
        assert_eq!(chosen(reply(5, 0x0C), Some(reply(100, 100)), &presets), Some(5));
        assert_eq!(chosen(reply(0x4B, 100), None, &presets), None, "not one of its values");
        assert_eq!(chosen(reply(5, 100), Some(reply(5, 100)), &presets), None, "the brightness once more");
        assert_eq!(chosen(reply(0x1111, 0x1212), None, &[0x0F, 0x11]), Some(0x11), "an input, twice");
    }

    #[test]
    fn a_setting_moved_twice_is_sent_once() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let on_change: Callback<Vec<Monitor>> = Arc::new(move |list| log.lock().unwrap().push(list));
        let shared = Arc::new(Shared { inner: Mutex::default(), on_change });
        let level = Level { code: vcp::BRIGHTNESS, now: 5, most: 100 };
        let monitor = Monitor { id: "a".into(), levels: vec![level], ..Default::default() };
        let (wake, woken) = channel();
        shared.inner().slots.push(Slot { monitor, wanted: Vec::new(), wake: Some(wake) });
        let monitors = Monitors { shared: shared.clone() };
        monitors.set("a", vcp::BRIGHTNESS, 6);
        monitors.set("a", vcp::CONTRAST, 1);
        monitors.set("a", vcp::BRIGHTNESS, 7000);
        monitors.set("somebody else", vcp::BRIGHTNESS, 9);
        assert_eq!(shared.inner().slots[0].wanted, [(vcp::CONTRAST, 1), (vcp::BRIGHTNESS, 7000)]);
        assert_eq!(seen.lock().unwrap().last().unwrap()[0].levels[0].now, 100);
        let reports = seen.lock().unwrap().len();

        drop(monitors);
        assert_eq!(woken.try_iter().count(), 3);
        assert_eq!(woken.try_recv(), Err(TryRecvError::Disconnected), "so the thread ends");
        assert_eq!(shared.inner().slots[0].wanted.len(), 2, "after it has sent these");
        shared.change(0, |s| s.monitor.primary = true);
        assert_eq!(seen.lock().unwrap().len(), reports, "nobody hears about it any more");
    }
}
