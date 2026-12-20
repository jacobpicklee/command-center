//! Runs every service like the app would: created on an STA thread that pumps messages.
//!
//! `sys [seconds]`           print states, then drop everything
//! `sys [seconds] --change`  also nudge the volume by 1% and back, and re-apply current settings
//! `sys --cycles [n]`        start and drop everything n times and report handles, threads and memory
//!
//! Never calls `session`, never presses a media button and never turns Bluetooth off.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cc_base::Callback;
use cc_sys::{audio, bluetooth, disks, media, network};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eMultimedia, eRender};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetProcessHandleCount};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage,
};

fn pump(time: Duration) {
    let end = Instant::now() + time;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        unsafe {
            MsgWaitForMultipleObjects(None, false, left.as_millis() as u32, QS_ALLINPUT);
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

fn printer<T: std::fmt::Debug>(name: &'static str, since: Instant) -> Callback<T> {
    Arc::new(move |state: T| println!("{:>8.1} ms  {name}: {state:?}", since.elapsed().as_secs_f64() * 1000.0))
}

fn timed<T>(what: &str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let value = f();
    println!("    {what} took {:.2} ms", start.elapsed().as_secs_f64() * 1000.0);
    value
}

struct Services {
    audio: audio::Audio,
    media: media::Media,
    network: network::Network,
    bluetooth: bluetooth::Bluetooth,
}

fn start(quiet: bool) -> Services {
    let now = Instant::now();
    fn cb<T: std::fmt::Debug + 'static>(quiet: bool, name: &'static str, now: Instant) -> Callback<T> {
        if quiet { Arc::new(|_| {}) } else { printer(name, now) }
    }
    if quiet {
        return Services {
            audio: audio::Audio::start(cb(quiet, "audio", now)).expect("audio"),
            media: media::Media::start(cb(quiet, "media", now)).expect("media"),
            network: network::Network::start(cb(quiet, "network", now)).expect("network"),
            bluetooth: bluetooth::Bluetooth::start(cb(quiet, "bluetooth", now)).expect("bluetooth"),
        };
    }
    Services {
        audio: timed("Audio::start", || audio::Audio::start(cb(quiet, "audio", now)).expect("audio")),
        media: timed("Media::start", || media::Media::start(cb(quiet, "media", now)).expect("media")),
        network: timed("Network::start", || network::Network::start(cb(quiet, "network", now)).expect("network")),
        bluetooth: timed("Bluetooth::start", || {
            bluetooth::Bluetooth::start(cb(quiet, "bluetooth", now)).expect("bluetooth")
        }),
    }
}

/// Puts the volume back even if the test fails half way.
struct RestoreVolume<'a>(&'a audio::Audio, f32);

impl Drop for RestoreVolume<'_> {
    fn drop(&mut self) {
        self.0.set_volume(self.1);
        pump(Duration::from_millis(500));
    }
}

/// Whether the console and multimedia roles name the same device, so re-applying it changes nothing.
fn default_roles_agree() -> bool {
    let id = |role| unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        all.GetDefaultAudioEndpoint(eRender, role).ok()?.GetId().ok()?.to_string().ok()
    };
    id(eConsole).is_some() && id(eConsole) == id(eMultimedia)
}

fn change(services: &Services) {
    let audio = &services.audio;
    let before = audio.state();
    if before.devices.is_empty() {
        println!("no output device; volume not tested");
    } else {
        let step = if before.volume >= 0.01 { -0.01 } else { 0.01 };
        {
            let _restore = RestoreVolume(audio, before.volume);
            timed("set_volume", || audio.set_volume(before.volume + step));
            pump(Duration::from_millis(500));
            println!("volume {} -> {}", before.volume, audio.state().volume);
        }
        println!("volume restored to {} (was {})", audio.state().volume, before.volume);
        timed("set_muted (unchanged)", || audio.set_muted(before.muted));
        if default_roles_agree()
            && let Some(device) = before.devices.iter().find(|d| d.default)
        {
            timed("set_default (unchanged)", || audio.set_default(&device.id));
            pump(Duration::from_millis(1500));
        } else {
            println!("default roles differ; set_default not tested");
        }
        println!("audio state unchanged: {}", audio.state() == before);
    }
}

/// Only ever re-applies "on": a radio that is off stays off.
fn set_bluetooth_on_again(bluetooth: &bluetooth::Bluetooth) {
    let seen = Arc::new(Mutex::new(None));
    let writer = seen.clone();
    let watch = bluetooth::Bluetooth::start(Arc::new(move |on| *writer.lock().unwrap() = on)).expect("bluetooth");
    pump(Duration::from_secs(1));
    let on = *seen.lock().unwrap();
    if on == Some(true) {
        timed("Bluetooth set(true) while on", || bluetooth.set(true));
        pump(Duration::from_secs(2));
        println!("Bluetooth still on: {:?}", *seen.lock().unwrap());
    } else {
        println!("Bluetooth is {on:?}; set not tested");
    }
    drop(watch);
}

#[derive(Clone, Copy)]
struct Usage {
    handles: u32,
    threads: usize,
    private: usize,
}

fn usage() -> Usage {
    let mut handles = 0;
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let mut threads = 0;
    unsafe {
        let _ = GetProcessHandleCount(GetCurrentProcess(), &mut handles);
        let _ = GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        );
        if let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) {
            let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
            let mut more = Thread32First(snapshot, &mut entry).is_ok();
            while more {
                threads += usize::from(entry.th32OwnerProcessID == GetCurrentProcessId());
                more = Thread32Next(snapshot, &mut entry).is_ok();
            }
            let _ = CloseHandle(snapshot);
        }
    }
    Usage { handles, threads, private: memory.PrivateUsage }
}

impl std::fmt::Display for Usage {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mb = self.private as f64 / (1024.0 * 1024.0);
        write!(f, "{} handles, {} threads, {mb:.2} MB private", self.handles, self.threads)
    }
}

fn cycles(n: u32) {
    let one = || {
        let services = start(true);
        pump(Duration::from_millis(250));
        disks::list();
        drop(services);
    };
    println!("before anything:    {}", usage());
    for _ in 0..10 {
        one();
    }
    pump(Duration::from_secs(2));
    println!("after 10 warm-ups:  {}", usage());
    for i in 1..=n {
        one();
        if i % 10 == 0 {
            println!("after {i:>3} cycles:    {}", usage());
        }
    }
    pump(Duration::from_secs(2));
    println!("2 s later:          {}", usage());
}

fn main() {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().expect("COM");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = args.iter().find_map(|a| a.parse::<u32>().ok());
    if args.iter().any(|a| a == "--cycles") {
        return cycles(number.unwrap_or(50));
    }

    println!("before start:       {}", usage());
    let services = start(false);
    pump(Duration::from_secs(2));
    println!("2 s after start:    {}", usage());
    println!("audio.state():   {:?}", services.audio.state());
    println!("network.state(): {:?}", services.network.state());
    for disk in timed("disks::list", disks::list) {
        println!("    {disk:?}");
    }
    if args.iter().any(|a| a == "--change") {
        change(&services);
        set_bluetooth_on_again(&services.bluetooth);
    }
    pump(Duration::from_secs(number.unwrap_or(3).into()));

    let Services { audio, media, network, bluetooth } = services;
    timed("drop Audio", || drop(audio));
    timed("drop Media", || drop(media));
    timed("drop Network", || drop(network));
    timed("drop Bluetooth", || drop(bluetooth));
    println!("after drop:         {}", usage());
}
