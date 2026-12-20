use super::*;
use cc_apps::{AppKind, Catalog};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

fn app(name: &str, exe: &str) -> App {
    let exe = (!exe.is_empty()).then(|| format!(r"C:\x\{exe}").into());
    App { id: name.into(), name: name.into(), exe, kind: AppKind::Shell }
}

fn first<'a>(apps: &'a [App], query: &str, boost: &dyn Fn(&str) -> i32) -> &'a str {
    rank(query, apps, boost).first().map_or("", |h| &apps[h.index].name)
}

fn none(_: &str) -> i32 {
    0
}

fn sample() -> Vec<App> {
    [
        ("Calculator", ""),
        ("Command Prompt", "cmd.exe"),
        ("Developer Command Prompt for VS 2022", "cmd.exe"),
        ("Discord", "Discord.exe"),
        ("Discord Phoenix", "sunbird.exe"),
        ("DiscordBotClient", "DiscordBotClient.exe"),
        ("Disk Cleanup", "cleanmgr.exe"),
        ("File Explorer", "explorer.exe"),
        ("Git CMD", "git-cmd.exe"),
        ("Microsoft Edge", "msedge.exe"),
        ("Notepad", ""),
        ("OneNote", "ONENOTE.EXE"),
        ("Sticky Notes", ""),
        ("Steam", "steam.exe"),
        ("Steps Recorder", "psr.exe"),
        ("Terminal", ""),
        ("Listening TigerVNC", "vncviewer.exe"),
        ("Visual Studio Code", "Code.exe"),
        ("Visual Studio Installer", "setup.exe"),
        ("Windows Software Development Kit", "explorer.exe"),
        ("Word", "WINWORD.EXE"),
        ("WordPad Classic", "wordpad.exe"),
    ]
    .map(|(name, exe)| app(name, exe))
    .into()
}

#[test]
fn the_everyday_queries() {
    let apps = sample();
    for (query, expected) in [
        ("disc", "Discord"),
        ("edge", "Microsoft Edge"),
        ("vsc", "Visual Studio Code"),
        ("code", "Visual Studio Code"),
        ("term", "Terminal"),
        ("steam", "Steam"),
        ("calc", "Calculator"),
        ("note", "Notepad"),
        ("word", "Word"),
        ("cmd", "Command Prompt"),
        ("winword", "Word"),
        ("explorer", "File Explorer"),
        ("msedge", "Microsoft Edge"),
        ("  NOTEpad ", "Notepad"),
        ("visual code", "Visual Studio Code"),
        ("phoenix", "Discord Phoenix"),
    ] {
        assert_eq!(first(&apps, query, &none), expected, "{query}");
    }
    assert!(rank("zzzz", &apps, &none).is_empty());
    assert!(rank("   ", &apps, &none).is_empty());
}

#[test]
fn habit_lifts_without_burying_exact_names() {
    let apps = sample();
    let used = |id: &'static str, by: i32| move |other: &str| if other == id { by } else { 0 };
    assert_eq!(first(&apps, "disc", &used("Discord Phoenix", 12)), "Discord Phoenix", "breaks a prefix tie");
    assert_eq!(first(&apps, "note", &used("OneNote", 30)), "Notepad", "light use does not beat a prefix");
    assert_eq!(first(&apps, "note", &used("OneNote", 60)), "OneNote", "heavy use lifts a word inside a name");
    assert_eq!(first(&apps, "word", &used("WordPad Classic", 60)), "Word", "never past an exact name");
    assert_eq!(first(&apps, "vsc", &used("Visual Studio Installer", 60)), "Visual Studio Code", "not a match at all");
}

#[test]
fn marks_the_letters_that_matched() {
    let marks = |q: &str, name: &str| matched(&needle(q), name).map(|m| m.1);
    assert_eq!(marks("ed", "Microsoft Edge"), Some(vec![10, 11]));
    assert_eq!(marks("note", "OneNote"), Some(vec![3, 4, 5, 6]));
    assert_eq!(marks("vsc", "Visual Studio Code"), Some(vec![0, 7, 14]));
    assert_eq!(marks("éco", "École"), Some(vec![0, 1, 2]));
    assert_eq!(marks("x", ""), None);
}

fn catalog() -> Arc<Vec<App>> {
    let (send, receive) = mpsc::channel();
    let catalog = Catalog::start(Arc::new(move |()| {
        let _ = send.send(());
    }))
    .unwrap();
    receive.recv_timeout(Duration::from_secs(30)).expect("the catalog loads");
    catalog.all()
}

/// Common queries, against whatever this PC has installed.
#[test]
fn the_real_catalog() {
    let apps = catalog();
    let has = |name: &str| apps.iter().any(|a| a.name == name);
    for (query, expected) in [
        ("disc", "Discord"),
        ("edge", "Microsoft Edge"),
        ("vsc", "Visual Studio Code"),
        ("term", "Terminal"),
        ("steam", "Steam"),
        ("calc", "Calculator"),
        ("note", "Notepad"),
        ("word", "Word"),
        ("cmd", "Command Prompt"),
        ("chrome", "Google Chrome"),
        ("fire", "Firefox"),
        ("set", "Settings"),
        ("task", "Task Manager"),
        ("explorer", "File Explorer"),
        ("paint", "Paint"),
        ("regedit", "Registry Editor"),
        ("charmap", "Character Map"),
    ] {
        let got = first(&apps, query, &none);
        if has(expected) {
            println!("{query:10} -> {got}");
            assert_eq!(got, expected, "{query}");
        } else {
            println!("{query:10} -> {got:?} ({expected} is not installed)");
        }
    }
}

#[test]
fn quick_with_240_apps() {
    let apps: Vec<App> = (0..240).map(|i| app(&format!("Some Program Number {i} Edition"), "p.exe")).collect();
    let start = Instant::now();
    for query in ["s", "so", "pro", "number", "spn", "zzz"] {
        std::hint::black_box(rank(query, &apps, &none));
    }
    let each = start.elapsed() / 6;
    println!("ranking 240 apps: {each:?}");
    assert!(cfg!(debug_assertions) || each < Duration::from_millis(2), "{each:?}");
}
