//! Pictures of the panel in `target/shots/launcher-<state>.png`, without opening any window.

use cc_core::{Bitmap, TextField, shot};
use cc_launcher::view::{Picture, ROWS, Row, View, WIDTH, height, paint};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

fn field(text: &str) -> TextField {
    let mut field = TextField::default();
    field.set(text);
    field
}

fn icon(path: &str) -> Picture {
    let image = cc_apps::icon_for_file(path.as_ref(), 32);
    image.and_then(|i| Bitmap::new(&i).ok()).map_or(Picture::Glyph('\u{f2d0}'), Picture::Icon)
}

fn row(picture: Picture, title: &str, hits: &[usize], subtitle: &str) -> Row {
    Row { picture, title: title.into(), hits: hits.to_vec(), subtitle: subtitle.into() }
}

fn view(query: &str, rows: Vec<Row>) -> View {
    let total = rows.len();
    View { field: field(query), selected: (!rows.is_empty()).then_some(0), rows, status: None, scrolled: (0, total) }
}

fn glyph(g: char, title: &str, subtitle: &str) -> Row {
    row(Picture::Glyph(g), title, &[], subtitle)
}

fn google(query: &str) -> Row {
    glyph('\u{f1a0}', &format!("Search Google for “{query}”"), "google.com")
}

fn notepad() -> Picture {
    icon(r"C:\Windows\System32\notepad.exe")
}

fn explorer() -> Picture {
    icon(r"C:\Windows\explorer.exe")
}

fn states() -> Vec<(&'static str, View)> {
    let marks = [0, 1, 2, 3];
    let apps = || {
        vec![
            row(explorer(), "Discord", &marks, "App"),
            row(notepad(), "Discord Phoenix", &marks, "App"),
            row(Picture::Blank, "DiscordBotClient", &marks, "App"),
            google("disc"),
        ]
    };
    let mut hover = view("disc", apps());
    hover.selected = Some(2);
    let mut unsettled = view("quarterly", vec![google("quarterly")]);
    unsettled.selected = None;

    let long = "A very long application name that cannot possibly fit on one line of the launcher panel at all";
    let long_text = view(
        "a very long query that goes on and on until the field has to scroll to keep the caret in view 🚀",
        vec![
            row(notepad(), long, &[0, 7, 8, 9, 10], "App"),
            row(explorer(), "Party 🎉 emoji 👨‍👩‍👧 app", &[0, 1, 2, 3, 4, 6], "App"),
            row(explorer(), "日本語のアプリケーション名 — 中文应用程序名称 한국어", &[0, 1, 2], "App"),
            glyph(
                '\u{f15b}',
                "quarterly report final (2) really final 2026.xlsx",
                r"C:\…\Documents\Work\Projects\Archive\Twenty twenty six\Quarter four",
            ),
            glyph('\u{f120}', "Get-ChildItem -Recurse | Where-Object Length -gt 1MB", "Run in a command window"),
        ],
    );

    let mut full = view(
        "s",
        ["Settings", "Steam", "Snipping Tool", "Services", "Sound Recorder", "ShareX"]
            .map(|n| row(explorer(), n, &[0], "App"))
            .into(),
    );
    full.scrolled = (3, 20);
    full.selected = Some(5);

    let mut loading = view("disc", Vec::new());
    loading.status = Some("Loading apps…".into());
    let mut reading = view("kill zzz", Vec::new());
    reading.status = Some("No matching process".into());

    vec![
        ("normal", view("disc", apps())),
        ("hover", hover),
        ("empty", view("", Vec::new())),
        ("waiting", unsettled),
        ("long", long_text),
        ("full", full),
        ("loading", loading),
        ("nomatch", reading),
        (
            "calc",
            view(
                "(1920*1080)/1024^2",
                vec![glyph('\u{f1ec}', "1.977539", "(1920*1080)/1024^2 · Enter copies"), google("(1920*1080)/1024^2")],
            ),
        ),
        (
            "files",
            view(
                "report",
                vec![
                    row(notepad(), "report.txt", &[], r"C:\Users\someone\Documents"),
                    glyph('\u{f07b}', "reports", r"C:\Users\someone"),
                    glyph('\u{f15b}', "report-2026.pdf", r"C:\Users\someone\Downloads"),
                    google("report"),
                ],
            ),
        ),
        (
            "kill",
            view(
                "kill no",
                vec![
                    row(notepad(), "notepad.exe", &[0, 1], "PID 18232 · 42 MB"),
                    row(explorer(), "node.exe", &[0, 1], "PID 9120 · 1.3 GB"),
                ],
            ),
        ),
        (
            "system",
            view(
                "s",
                vec![
                    glyph('\u{f023}', "Lock", "System"),
                    glyph('\u{f186}', "Sleep", "System"),
                    glyph('\u{f021}', "Restart?", "Press Enter again"),
                    glyph('\u{f011}', "Shut down", "System"),
                    glyph('\u{f08b}', "Sign out", "System"),
                    glyph('\u{f1f8}', "Empty recycle bin", "System"),
                ],
            ),
        ),
        (
            "web",
            view(
                "github.com",
                vec![
                    glyph('\u{f0ac}', "Open github.com", "https://github.com"),
                    glyph('\u{f120}', "Open a command window", "Run in a command window"),
                ],
            ),
        ),
    ]
}

fn main() -> cc_core::Result<()> {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
    std::fs::create_dir_all(&folder).map_err(|_| cc_core_error())?;
    for (name, view) in states() {
        let h = height(&view);
        let path = folder.join(format!("cc-launcher-{name}.png"));
        shot::png(&path, WIDTH, h, None, shot::DESKTOP, |c| paint(&view, c))?;
        let (_, hits) = shot::render(WIDTH, h, 1.0, None, |c| paint(&view, c))?;
        assert_eq!(hits.len(), view.rows.len().min(6), "{name}: a row is not clickable");
        assert!(hits.iter().all(|(id, r)| *id >= ROWS && r.bottom() <= h), "{name}: a row is cut off");
        println!("{name}: {WIDTH} x {h}");
    }
    Ok(())
}

fn cc_core_error() -> windows::core::Error {
    windows::core::Error::from_thread()
}
