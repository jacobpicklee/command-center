//! How busy this PC is, once a second, how long asking takes, and what it leaves behind. Only reads.
//! `cargo run -p cc-sys --example load -- 10` for 10 seconds.

use cc_sys::load;
use std::time::{Duration, Instant};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

fn main() {
    let seconds = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(5);
    let mut before = load::read();
    for _ in 0..seconds {
        std::thread::sleep(Duration::from_secs(1));
        let start = Instant::now();
        let now = load::next(&before);
        println!("{:?} in {:?}", now.since(Some(&before)), start.elapsed());
        before = now;
    }
    let first = handles();
    let start = Instant::now();
    (0..500).for_each(|_| _ = load::read());
    println!("handles before and after 500 readings: {first}, {}", handles());
    println!("a reading that asks every engine: {:?}", start.elapsed() / 500);
    let start = Instant::now();
    (0..500).for_each(|_| before = load::next(&before));
    println!("a reading after another: {:?}", start.elapsed() / 500);
}

fn handles() -> u32 {
    let mut count = 0;
    let _ = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) };
    count
}
