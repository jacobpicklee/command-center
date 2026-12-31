//! Looks at the catalog on this machine.
//!
//!     apps                   list every app, then time icons and matching
//!     apps <query>           rank the apps against a query
//!     apps --watch <secs>    report every change the catalog announces
//!     apps --windows         say which app each open window belongs to
//!     apps --sheet <bmp>     draw every icon into one picture
//!     apps --launch <name> [--admin]
//!     apps --apart ...       the same, with a helper that reads the list and the icons, as in the program

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use cc_apps::{App, AppKind, Catalog, Usage, fuzzy, icon, launch};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, PROPERTYKEY};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessHandleCount, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible};
use windows::core::{BOOL, PWSTR};

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == cc_apps::SHELL) {
        std::process::exit(i32::from(cc_apps::serve().is_err()));
    }
    // As in the program: a helper reads the list and the icons.
    if args.first().is_some_and(|a| a == "--apart") {
        args.remove(0);
        cc_apps::open_with(std::env::current_exe().expect("this program's path"));
    }
    let before = memory();
    let (send, changes) = channel();
    let start = Instant::now();
    let catalog = Catalog::start(Arc::new(move |()| {
        let _ = send.send(Instant::now());
    }))
    .expect("start the catalog");
    let returned = start.elapsed();
    changes.recv_timeout(Duration::from_secs(30)).expect("first load");
    let loaded = start.elapsed();
    let apps = catalog.all();
    println!("start returned in {returned:?}; {} apps loaded in {loaded:?}", apps.len());

    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => overview(&apps, before),
        ["--sheet", path] => sheet(&apps, path),
        ["--watch", secs] => watch(&catalog, &changes, secs.parse().unwrap_or(30)),
        ["--windows"] => windows_report(&catalog),
        ["--launch", name, rest @ ..] => {
            // A path to a shortcut is launched as a `Shortcut` app; anything else is looked up.
            let app = if name.ends_with(".lnk") {
                Some(App { id: name.to_string(), name: name.to_string(), exe: None, kind: AppKind::Shortcut })
            } else {
                rank(&apps, name).first().map(|r| r.1.clone())
            };
            let Some(app) = app else { return println!("nothing matches") };
            println!("launching {} ({})", app.name, app.id);
            let start = Instant::now();
            launch(&app, rest.contains(&"--admin")).expect("launch");
            println!("launch returned in {:?}", start.elapsed());
            std::thread::sleep(Duration::from_secs(4));
        }
        query => {
            let query = query.join(" ");
            let start = Instant::now();
            let ranked = rank(&apps, &query);
            println!("{} matches in {:?}", ranked.len(), start.elapsed());
            for (score, app, hits) in ranked.iter().take(10) {
                let marked: String = app
                    .name
                    .chars()
                    .enumerate()
                    .map(|(i, c)| if hits.contains(&i) { format!("[{c}]") } else { c.to_string() })
                    .collect();
                println!("{score:4}  {marked}");
            }
        }
    }
}

/// Match score plus usage boost, best first; equal scores go to the shorter name.
fn rank<'a>(apps: &'a [App], query: &str) -> Vec<(i32, &'a App, Vec<usize>)> {
    let usage = Usage::load();
    let mut ranked: Vec<_> =
        apps.iter().filter_map(|a| fuzzy(query, &a.name).map(|m| (m.score + usage.boost(&a.id), a, m.hits))).collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.name.len().cmp(&b.1.name.len())));
    ranked
}

fn overview(apps: &[App], before: (usize, u32)) {
    for app in apps {
        let exe = app.exe.as_deref().map(|p| p.display().to_string()).unwrap_or_default();
        println!("{:?}\t{}\t{}\t{exe}", app.kind, app.name, app.id);
    }
    report("after load", before);

    for query in ["e", "vsc", "edge", "windows power", "disc", "zzzz"] {
        let start = Instant::now();
        let mut found = 0;
        for _ in 0..100 {
            found = apps.iter().filter(|a| fuzzy(query, &a.name).is_some()).count();
        }
        println!("fuzzy {query:?}: {found} of {} in {:?}", apps.len(), start.elapsed() / 100);
    }

    for px in [32, 48] {
        let start = Instant::now();
        let mut slowest = (Duration::ZERO, "");
        let (mut ok, mut wrong_size, mut not_premultiplied, mut no_alpha) = (0, 0, 0, 0);
        let mut failed = Vec::new();
        for app in apps {
            let one = Instant::now();
            match icon(app, px) {
                Some(image) => {
                    ok += 1;
                    wrong_size += (image.w != px || image.h != px) as u32;
                    let pixels = image.bgra.as_chunks::<4>().0;
                    not_premultiplied += pixels.iter().any(|p| p[0].max(p[1]).max(p[2]) > p[3]) as u32;
                    no_alpha += pixels.iter().all(|p| p[3] == 255) as u32;
                }
                None => failed.push(app.name.as_str()),
            }
            if one.elapsed() > slowest.0 {
                slowest = (one.elapsed(), &app.name);
            }
        }
        println!(
            "icons at {px}px: {ok}/{} in {:?}, slowest {:?} ({}); wrong size {wrong_size}, \
             not premultiplied {not_premultiplied}, fully opaque {no_alpha}, failed {failed:?}",
            apps.len(),
            start.elapsed(),
            slowest.0,
            slowest.1
        );
        report("after icons", before);
    }
}

/// Every icon on a dark ground in one bitmap, to check them by eye.
fn sheet(apps: &[App], path: &str) {
    const PX: usize = 48;
    const CELL: usize = 56;
    const COLUMNS: usize = 20;
    let (width, height) = (COLUMNS * CELL, apps.len().div_ceil(COLUMNS) * CELL);
    let mut canvas = [0x2e, 0x1e, 0x1e, 0xff].repeat(width * height);
    for (n, app) in apps.iter().enumerate() {
        let Some(image) = icon(app, PX as u32) else { continue };
        let (left, top) = (n % COLUMNS * CELL + 4, n / COLUMNS * CELL + 4);
        for (i, source) in image.bgra.as_chunks::<4>().0.iter().enumerate() {
            let at = ((top + i / PX) * width + left + i % PX) * 4;
            for (d, &s) in canvas.iter_mut().skip(at).take(3).zip(source) {
                *d = s.saturating_add((*d as u32 * (255 - source[3] as u32) / 255) as u8);
            }
        }
    }
    // A top-down 32-bit BMP: 14 bytes of file header, 40 of info header, then the pixels.
    let mut file = b"BM".to_vec();
    for value in [54 + canvas.len() as u32, 0, 54, 40, width as u32, (height as i32).wrapping_neg() as u32] {
        file.extend(value.to_le_bytes());
    }
    file.extend([1, 0, 32, 0]);
    file.extend([0u8; 24]);
    file.extend(canvas);
    std::fs::write(path, file).expect("write the sheet");
    println!("{width}x{height} sheet of {} icons at {path}", apps.len());
}

fn watch(catalog: &Catalog, changes: &Receiver<Instant>, secs: u64) {
    let start = Instant::now();
    let end = start + Duration::from_secs(secs);
    let mut known = catalog.all();
    let mut count = 0;
    report("watching", memory());
    println!("ready");
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        let Ok(at) = changes.recv_timeout(left) else { break };
        count += 1;
        let now = catalog.all();
        let names = |from: &[App], other: &[App]| -> Vec<String> {
            from.iter().filter(|a| !other.contains(a)).map(|a| format!("{} ({:?})", a.name, a.kind)).collect()
        };
        println!(
            "change {count} at {:.1}s: added {:?}, removed {:?}",
            (at - start).as_secs_f32(),
            names(&now, &known),
            names(&known, &now)
        );
        known = now;
    }
    println!("{count} changes in {secs}s");
}

fn windows_report(catalog: &Catalog) {
    let mut handles: Vec<HWND> = Vec::new();
    unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> BOOL {
        let list = unsafe { &mut *(list.0 as *mut Vec<HWND>) };
        list.push(window);
        true.into()
    }
    unsafe { EnumWindows(Some(collect), LPARAM((&raw mut handles) as isize)) }.expect("list windows");
    for window in handles {
        let mut title = [0u16; 80];
        let length = unsafe { GetWindowTextW(window, &mut title) };
        if length == 0 || !unsafe { IsWindowVisible(window) }.as_bool() {
            continue;
        }
        let Some(exe) = exe_of(window) else { continue };
        let aumid = aumid_of(window);
        let app = catalog.for_window(&exe, aumid.as_deref()).map(|a| a.name);
        println!(
            "{app:?}\taumid={aumid:?}\t{}\t{}",
            exe.display(),
            String::from_utf16_lossy(&title[..length as usize])
        );
    }
}

fn exe_of(window: HWND) -> Option<PathBuf> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    let read =
        unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut length) };
    unsafe {
        let _ = CloseHandle(process);
    }
    read.ok()?;
    Some(String::from_utf16_lossy(&path[..length as usize]).into())
}

fn aumid_of(window: HWND) -> Option<String> {
    let key: PROPERTYKEY = PKEY_AppUserModel_ID;
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(window) }.ok()?;
    let value = unsafe { store.GetValue(&key) }.ok()?;
    Some(value.to_string()).filter(|s| !s.is_empty())
}

/// Private bytes and handle count.
fn memory() -> (usize, u32) {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let mut handles = 0;
    unsafe {
        let _ = GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        );
        let _ = GetProcessHandleCount(GetCurrentProcess(), &mut handles);
    }
    (counters.PrivateUsage, handles)
}

fn report(when: &str, before: (usize, u32)) {
    let now = memory();
    let mb = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
    println!(
        "memory {when}: {:.1} MB private ({:.1} at start), {} handles ({} at start)",
        mb(now.0),
        mb(before.0),
        now.1,
        before.1
    );
}
