//! Pictures of the panel in its states, in `target/shots/cc-start-<state>.png`.
//! `cargo run -p cc-start --example shots`

use cc_apps::{Catalog, icon, icon_for_file};
use cc_core::{Bitmap, Id, Result, TextField, shot};
use cc_start::Power;
use cc_start::preview::{Entry, Focus, HEIGHT, View, WIDTH, height, id_of, paint, search_again, sort};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

const NAMES: [&str; 34] = [
    "Affinity Designer 2",
    "Battle.net",
    "Blender 4.3",
    "Calculator",
    "Calendar",
    "Camera",
    "Claude",
    "Clock",
    "Discord",
    "Excel",
    "File Explorer",
    "Firefox",
    "Git Bash",
    "League of Legends",
    "Microsoft Edge",
    "Notepad",
    "OBS Studio",
    "Obsidian",
    "Paint",
    "Phone Link",
    "PowerShell 7 (x64)",
    "Settings",
    "Signal",
    "Snipping Tool",
    "Spotify",
    "Steam",
    "Task Manager",
    "Terminal",
    "Visual Studio Code",
    "VLC media player",
    "WinDirStat",
    "Windows Security",
    "Xbox",
    "7-Zip File Manager",
];

const ODD: [&str; 8] = [
    "Visual Studio Installer for Very Long Enterprise Workloads Preview Edition",
    "Supercalifragilisticexpialidocious",
    "メモ帳と日本語の入力ツール",
    "微信开发者工具",
    "🚀 Rocket League",
    "Éditeur de configuration",
    "x86 Native Tools Command Prompt for VS 2022",
    "A",
];

/// Icons of programs every Windows has, so the pictures show some real ones among the letter tiles.
fn sample_icon(i: usize, px: u32) -> Option<Bitmap> {
    let files = ["notepad.exe", "explorer.exe", "mspaint.exe", "cmd.exe", "regedit.exe", "control.exe"];
    let file = files.get(i % 9)?;
    let windows = Path::new(r"C:\Windows");
    let path = [windows.join("System32").join(file), windows.join(file)].into_iter().find(|p| p.exists())?;
    Bitmap::new(&icon_for_file(&path, px)?).ok()
}

fn apps(names: &[&str]) -> Vec<Entry> {
    let mut apps: Vec<Entry> = names.iter().map(|n| Entry::new(*n, *n)).collect();
    sort(&mut apps);
    for (i, app) in apps.iter_mut().enumerate() {
        app.large = sample_icon(i, 32);
        app.small = sample_icon(i, 24);
    }
    apps
}

fn find(apps: &[Entry], names: &[&str]) -> Vec<usize> {
    names.iter().filter_map(|n| apps.iter().position(|a| a.name == *n)).collect()
}

fn view(names: &[&str], pins: &[&str]) -> View {
    let apps = apps(names);
    let pins = find(&apps, pins);
    View { width: WIDTH, height: HEIGHT, apps, pins, user: "Sam".into(), ..Default::default() }
}

fn normal() -> View {
    let pins =
        ["Firefox", "Visual Studio Code", "Discord", "Spotify", "Steam", "Terminal", "File Explorer", "Obsidian"];
    view(&NAMES, &pins)
}

fn searched(mut v: View, query: &str) -> View {
    let mut field = TextField::default();
    field.set(query);
    v.query = field;
    search_again(&mut v, &|_| 0);
    v
}

/// The apps of this PC with their real icons.
fn real() -> Option<View> {
    let (send, receive) = mpsc::channel();
    let catalog = Catalog::start(Arc::new(move |()| {
        let _ = send.send(());
    }))
    .ok()?;
    receive.recv_timeout(Duration::from_secs(30)).ok()?;
    let all = catalog.all();
    let mut apps: Vec<Entry> = all.iter().map(|a| Entry::new(&a.id, &a.name)).collect();
    sort(&mut apps);
    let wanted = [
        "File Explorer",
        "Settings",
        "Notepad",
        "Calculator",
        "Paint",
        "Terminal",
        "Microsoft Edge",
        "Task Manager",
        "Snipping Tool",
        "Clock",
        "Photos",
        "Visual Studio Code",
    ];
    let pins = find(&apps, &wanted);
    let shown = apps.iter().enumerate().map(|(i, a)| (i, 24, a.id.clone())).take(10);
    let pinned = pins.iter().filter_map(|&i| apps.get(i).map(|a| (i, 32, a.id.clone())));
    let jobs: Vec<(usize, u32, String)> = shown.chain(pinned).collect();
    for (i, px, id) in jobs {
        let bitmap = all.iter().find(|a| a.id == id).and_then(|a| icon(a, px)).and_then(|i| Bitmap::new(&i).ok());
        if let Some(app) = apps.get_mut(i) {
            if px == 32 { app.large = bitmap } else { app.small = bitmap }
        }
    }
    Some(View { width: WIDTH, height: HEIGHT, apps, pins, user: cc_user(), ..Default::default() })
}

fn cc_user() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

fn main() -> Result<()> {
    // On a thread of its own: cc-core releases its drawing objects as the thread ends, and doing that while
    // the process exits (on the main thread) crashes.
    std::thread::spawn(pictures).join().unwrap_or_else(|_| std::process::exit(1))
}

fn pictures() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
    let _ = std::fs::create_dir_all(&dir);
    let save = |name: &str, v: &View, hover: Option<Id>| {
        let path = dir.join(format!("cc-start-{name}.png"));
        shot::png(&path, v.width, v.height, hover, shot::DESKTOP, |c| paint(v, c))
    };

    save("normal", &normal(), None)?;

    let mut v = normal();
    v.focus = Some(Focus::Pinned(1));
    save("hover", &v, Some(id_of(Focus::Row(2))))?;

    let mut pins: Vec<&str> = NAMES[..18].to_vec();
    pins.reverse();
    let mut v = view(&NAMES, &pins);
    v.focus = Some(Focus::Row(17));
    v.reveal();
    save("full", &v, None)?;

    save("search", &searched(normal(), "s"), None)?;
    save("search-word", &searched(normal(), "code"), None)?;
    save("empty", &searched(normal(), "qwxz blorp"), None)?;

    let all: Vec<&str> = NAMES.iter().chain(&ODD).copied().collect();
    let mut v = view(&all, &ODD);
    v.user = "Maximiliana Theodora Wolfeschlegelsteinhausen-Bergerdorff".into();
    save("long", &v, None)?;
    v.focus = Some(Focus::Row(v.apps.len() - 1));
    v.reveal();
    save("long-end", &v, None)?;
    save("long-search", &searched(v, "to"), None)?;

    let loading = View { width: WIDTH, height: HEIGHT, loading: true, user: "Sam".into(), ..Default::default() };
    save("loading", &loading, None)?;

    let mut v = normal();
    v.confirm = Some(Power::Restart);
    v.focus = Some(Focus::Button(Power::Restart));
    save("restart", &v, None)?;
    v.confirm = Some(Power::ShutDown);
    v.focus = None;
    save("shutdown", &v, Some(id_of(Focus::Button(Power::ShutDown))))?;
    v.confirm = None;
    v.focus = Some(Focus::Button(Power::Sleep));
    save("footer", &v, None)?;

    save("nopins", &view(&NAMES, &[]), None)?;

    let mut v = view(&NAMES, &NAMES[..18]);
    v.height = height(430.0);
    save("short", &v, None)?;

    let mut v = normal();
    v.width = 420.0;
    save("narrow", &v, None)?;

    // At 150%, to see that nothing depends on the scale being 1.
    let v = normal();
    let (image, _) = shot::render(v.width, v.height, 1.5, None, |c| paint(&v, c))?;
    shot::write_png(&dir.join("cc-start-150.png"), &image)?;

    if let Some(v) = real() {
        save("real", &v, None)?;
    }
    println!("pictures are in {}", dir.display());
    Ok(())
}
