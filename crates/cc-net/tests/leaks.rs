//! Calls that end in every way, over and over. Alone in its process, so nothing else changes the numbers.

#[allow(dead_code)]
#[path = "../src/server.rs"]
mod server;

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cc_net::{Client, Error};
use server::{Server, answer, head};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

/// Private bytes and handles.
fn usage() -> (usize, u32) {
    // Threads that are ending still have theirs.
    std::thread::sleep(Duration::from_millis(1500));
    let (mut memory, mut handles) = (PROCESS_MEMORY_COUNTERS_EX::default(), 0);
    let size = size_of_val(&memory) as u32;
    unsafe {
        GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(), size).unwrap();
        GetProcessHandleCount(GetCurrentProcess(), &mut handles).unwrap();
    }
    (memory.PrivateUsage, handles)
}

fn cycle(server: &Server) {
    let client = Client::new().unwrap();
    let none = AtomicBool::new(false);
    let get = |path| client.get(&server.url(path), &[("Authorization", "x")], 100_000);
    assert_eq!(get("/fine").unwrap().status, 200);
    assert_eq!(client.post(&server.url("/fine"), &[], &[1; 10_000], 100_000).unwrap().status, 200);
    assert!(get("/long").is_err_and(|e| e == Error::TooLong));
    assert!(get("/cut").is_err());
    assert!(client.get("http://example.com/", &[], 1).is_err());
    assert!(client.size(&server.url("/fine")).is_ok());
    client.download(&server.url("/fine"), &none, &mut |_| Ok(())).unwrap();
    let refused = client.download(&server.url("/long"), &none, &mut |_| Err("no".into()));
    assert_eq!(refused, Err(Error::Refused("no".into())));
    // Gives up while WinHTTP is waiting for the rest.
    let stop = AtomicBool::new(false);
    let stopped = client.download(&server.url("/silent"), &stop, &mut |_| {
        stop.store(true, Ordering::Relaxed);
        Ok(())
    });
    assert_eq!(stopped, Err(Error::Stopped));
}

#[test]
fn nothing_is_left_behind() {
    let server = Server::start(|asked, out| match (asked.method.as_str(), asked.path.as_str()) {
        ("HEAD", _) => head(out, 200, "Content-Length: 50000\r\n"),
        (_, "/fine") => answer(out, 200, "", &[1; 50_000]),
        (_, "/long") => answer(out, 200, "", &[1; 1_000_000]),
        (_, "/silent") => {
            head(out, 200, "Content-Length: 100\r\n");
            let _ = out.write_all(b"half");
            // Until the other side is gone.
            true
        }
        _ => false,
    });
    let cycles = |n: usize| {
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| (0..n).for_each(|_| cycle(&server)));
            }
        });
        server.forget();
        usage()
    };
    // Windows' heap and thread pool grow for the first 100 or so, along with the server's, and then hardly any more.
    let before = cycles(200);
    let after = cycles(200);
    println!("{before:?} {after:?}");
    assert!(after.1 <= before.1 + 20, "handles: {} and {}", before.1, after.1);
    assert!(after.0 <= before.0 + 12_000_000, "bytes: {} and {}", before.0, after.0);
}
