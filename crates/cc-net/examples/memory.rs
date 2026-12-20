//! What a client costs: private memory before, with one, during and after downloads, and after dropping it.
//! Only talks to a server inside this program, whose threads are part of the numbers.

#[allow(dead_code)]
#[path = "../src/server.rs"]
mod server;

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cc_net::Client;
use server::{Server, head};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

const LENGTH: usize = 100_000_000;

fn private() -> usize {
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of_val(&memory) as u32;
    let to = (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>();
    let _ = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), to, size) };
    memory.PrivateUsage
}

fn print(what: &str, bytes: usize) {
    let mut handles = 0;
    let _ = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut handles) };
    println!("{what:<28}{:>6.2} MB {handles:>5} handles", bytes as f64 / 1048576.0);
}

fn download(client: &Client, url: &str, at_once: usize) {
    let (most, started) = (AtomicUsize::new(0), Instant::now());
    std::thread::scope(|scope| {
        for _ in 0..at_once {
            scope.spawn(|| {
                let (mut got, mut pieces) = (0, 0);
                let result = client.download(url, &AtomicBool::new(false), &mut |piece| {
                    got += piece.len();
                    pieces += 1;
                    if pieces % 64 == 0 {
                        most.fetch_max(private(), Ordering::Relaxed);
                    }
                    Ok(())
                });
                assert_eq!((result, got), (Ok(()), LENGTH));
            });
        }
    });
    print(&format!("most during {at_once} x 100 MB"), most.load(Ordering::Relaxed));
    print(&format!("after, {:.1} s", started.elapsed().as_secs_f32()), private());
}

fn main() {
    let server = Server::start(|_, out| {
        head(out, 200, &format!("Content-Length: {LENGTH}\r\n"));
        let piece = [7; 50_000];
        (0..LENGTH / piece.len()).all(|_| out.write_all(&piece).is_ok())
    });
    let url = server.url("/");
    print("before", private());
    for _ in 0..2 {
        let client = Client::new().expect("a client");
        print("with a client", private());
        download(&client, &url, 1);
        download(&client, &url, 6);
        drop(client);
        std::thread::sleep(Duration::from_secs(1));
        print("client dropped", private());
    }
}
