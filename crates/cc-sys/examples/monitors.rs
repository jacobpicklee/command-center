//! Asks every monitor for its settings, as the Monitors page does. Changes nothing and opens no window.
//!
//! `monitors`              everything that is known, as it arrives
//! `monitors --cycles [n]` starts and drops the service n times, and reports handles and memory

use cc_sys::monitors::{Answer, Depth, Monitor, Monitors};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

fn main() {
    println!("before: {}", usage());
    if std::env::args().nth(1).as_deref() == Some("--cycles") {
        return cycles(std::env::args().nth(2).and_then(|n| n.parse().ok()).unwrap_or(20));
    }
    for depth in [Depth::Brightness, Depth::Everything] {
        let begin = Instant::now();
        let last: Arc<Mutex<Vec<Monitor>>> = Arc::default();
        let (keep, mut reports) = (last.clone(), 0);
        let done = Arc::new(Mutex::new(Vec::new()));
        let times = done.clone();
        let service = Monitors::start(
            depth,
            Arc::new(move |list: Vec<Monitor>| {
                times.lock().unwrap().push(begin.elapsed());
                *keep.lock().unwrap() = list;
            }),
        );
        let ready =
            |m: &Monitor| m.answer == Answer::No || m.complete || depth == Depth::Brightness && !m.levels.is_empty();
        while begin.elapsed() < Duration::from_secs(20) {
            sleep(Duration::from_millis(20));
            let list = last.lock().unwrap();
            if !list.is_empty() && list.iter().all(ready) {
                break;
            }
        }
        reports += done.lock().unwrap().len();
        println!("{depth:?}: {:?} until all was read, {reports} reports, {}", begin.elapsed(), usage());
        drop(service);
        for m in last.lock().unwrap().iter() {
            println!("  {} at {:?}, {:?}, primary {}, turns off {}", m.name, m.at, m.answer, m.primary, m.turns_off);
            let levels: Vec<String> = m.levels.iter().map(|l| format!("{:02x}={}/{}", l.code, l.now, l.most)).collect();
            println!("    {}", levels.join(" "));
            for c in &m.choices {
                println!("    {:02x} is {:02x?} of {:02x?}", c.code, c.now, c.values);
            }
            if let Some(modes) = &m.modes {
                println!("    {:?}, resets {:02x?}", modes.now, m.resets);
                modes.sizes.iter().for_each(|s| println!("      {} x {} at {:?}", s.w, s.h, s.rates));
            }
        }
    }
    sleep(Duration::from_millis(500));
    println!("after: {}", usage());
}

fn cycles(n: u32) {
    for round in 1..=n {
        let service = Monitors::start(Depth::Everything, Arc::new(|_| {})).expect("a thread");
        sleep(Duration::from_millis(if round % 2 == 0 { 700 } else { 30 }));
        let begin = Instant::now();
        drop(service);
        let took = begin.elapsed();
        assert!(took < Duration::from_millis(5), "dropping took {took:?}");
        if round % 10 == 0 {
            // Until every thread has had the answer it was waiting for.
            sleep(Duration::from_millis(4000));
            println!("{round} times: {}", usage());
        }
    }
}

fn usage() -> String {
    let mut handles = 0;
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe {
        let me = GetCurrentProcess();
        let _ = GetProcessHandleCount(me, &mut handles);
        let _ = GetProcessMemoryInfo(me, (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(), size);
    }
    format!("{:.2} MB, {handles} handles", memory.PrivateUsage as f64 / 1048576.0)
}
