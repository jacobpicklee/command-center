//! Writes pictures to look at, into `target\shots`. The assertions catch areas that overlap or fall off.

use super::modules::{FAILED, HEIGHT};
use super::nav::Tab;
use super::rail;
use super::settings::most_scroll;
use super::view::*;
use cc_core::theme::*;
use cc_core::{Bitmap, Canvas, Id, Image, ModuleInfo, Page, PageIcon, Rect, Section, State, Style, shot};

/// A picture icon of our own: a ring.
fn picture() -> PageIcon {
    let n = 40u32;
    let mut bgra = vec![0; (n * n * 4) as usize];
    for (i, p) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let at = |v: u32| v as f32 + 0.5 - n as f32 / 2.0;
        let d = at(i as u32 % n).hypot(at(i as u32 / n));
        if d > 9.0 && d < 19.0 {
            *p = [0x4f, 0xc9, 0xfb, 255];
        }
    }
    PageIcon::Picture(Bitmap::new(&Image { w: n, h: n, bgra }).unwrap())
}

fn entry(section: Section, id: &'static str, title: &str, icon: PageIcon, mark: Option<Color>) -> Entry {
    Entry { section, id, title: title.into(), icon, mark }
}

fn music() -> Entry {
    entry(Section::Program, "music", "Music", PageIcon::Glyph('\u{f001}'), None)
}

fn view(tab: Tab, pages: Vec<Entry>) -> View {
    let module = |id, name, about| ModuleInfo { id, name, about, state: State::On };
    View {
        tab,
        sub: Sub::Main,
        scroll: 0,
        pages,
        modules: vec![
            module("bars", "Bars", "top bar, tray and dock"),
            module("launcher", "Launcher", "search with Ctrl+Tab"),
            module("start", "Start", "Start menu on the Win key"),
            module("center", "Center", "notifications, quick settings"),
            module("music", "Music", "Spotify on the top bar"),
            module("games", "Games", "play and update games"),
            module("discord", "Discord", "friends, messages and servers on the desktop"),
            module("screenshots", "Screenshots", "PrtSc, with Ctrl for an area"),
            module("clipboard", "Clipboard", "what you copied, on Win+V"),
            module("switcher", "Switcher", "open windows, on Alt+Tab"),
            module("widgets", "Widgets", "games, music, Discord and this PC"),
            module("remote", "Remote", "a page for your phone, through Tailscale"),
        ],
        overlay_key: "Ctrl+`".into(),
        launcher_key: "Ctrl+Tab".into(),
        errors: Vec::new(),
        autostart: true,
        hidden: ["example-weather", "example-chat", "a-helper-with-a-rather-long-name-that-does-not-end"]
            .map(String::from)
            .into(),
        memory_mb: 23.6,
    }
}

/// Stands in for what a module would draw.
fn stand_in(v: &View, c: &Canvas) {
    if let Tab::Page(id) = v.tab {
        c.clipped(Page::AREA, |c| c.text(&format!("the page `{id}`"), Page::AREA, Style::new(13.0, OVERLAY0).center()));
    }
}

/// Renders one state and returns its clickable areas, after checking them.
fn draw(name: &str, v: &View, hover: Option<Id>) -> Vec<(Id, Rect)> {
    let (w, h) = Page::OVERLAY;
    let paint = |c: &Canvas| {
        super::view::paint(v, c);
        stand_in(v, c);
    };
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
    std::fs::create_dir_all(&dir).unwrap();
    shot::png(&dir.join(format!("overlay-{name}.png")), w, h, hover, shot::DESKTOP, paint).unwrap();
    let (_, hits) = shot::render(w, h, 1.0, hover, paint).unwrap();

    let rail = Rect::new(0.0, 0.0, rail::WIDTH, h);
    for (i, &(id, r)) in hits.iter().enumerate() {
        let inside = |of: Rect| r.intersect(&of) == r;
        assert!(inside(rail) || inside(Page::AREA), "{name}: {id:#x} at {r:?} falls off");
        assert!(id >= Page::OVERLAY_IDS, "{name}: {id:#x} is not one of ours");
        for &(other, s) in &hits[i + 1..] {
            let both = r.intersect(&s);
            assert!(id == other || both.w * both.h == 0.0, "{name}: {id:#x} and {other:#x} overlap");
        }
    }
    hits
}

fn has(hits: &[(Id, Rect)], ids: &[Id]) {
    for id in ids {
        assert!(hits.iter().any(|(i, _)| i == id), "{id:#x} is missing");
    }
}

fn start_com() {
    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
}

#[test]
fn rail_pictures() {
    start_com();
    let rail_ids = [MODULES_TAB, SETTINGS_TAB, QUIT];
    let hits = draw("no-games", &view(Tab::Modules, vec![music()]), Some(MODULE + 4));
    has(&hits, &rail_ids);
    has(&hits, &[PAGE, MODULE, MODULE + 5]);

    let game = entry(Section::Games, "game", "Corporate Clash", picture(), None);
    let hits = draw("one-game", &view(Tab::Page("game"), vec![music(), game]), Some(PAGE));
    has(&hits, &rail_ids);
    has(&hits, &[PAGE, PAGE + 1]);
    let top = |id| hits.iter().find(|(i, _)| *i == id).unwrap().1.y;
    assert!(top(PAGE + 1) < top(MODULES_TAB), "games come first");
    assert!(top(MODULES_TAB) < top(PAGE) && top(PAGE) < top(SETTINGS_TAB));

    let long = "A game with a name that goes on and on";
    let pages = vec![
        entry(Section::Games, "a", long, PageIcon::Glyph('\u{f11b}'), Some(ACCENT)),
        entry(Section::Games, "b", "Corporate Clash", picture(), Some(GREEN)),
        music(),
    ];
    let hits = draw("long-title", &view(Tab::Page("b"), pages), Some(QUIT));
    has(&hits, &[PAGE, PAGE + 1, PAGE + 2]);

    // More games than there is room for: the program's pages and the bottom line stay.
    let game = |_| entry(Section::Games, "a", "Game", PageIcon::Glyph('\u{f11b}'), None);
    let many = (0..20).map(game).chain([music()]).collect();
    let hits = draw("many-games", &view(Tab::Modules, many), None);
    has(&hits, &[PAGE, PAGE + 20, MODULES_TAB, SETTINGS_TAB, QUIT]);
    assert!(hits.iter().filter(|(_, r)| r.x < rail::WIDTH).all(|(_, r)| r.h >= 30.0), "no squashed rows");
}

#[test]
fn modules_picture() {
    start_com();
    let mut v = view(Tab::Modules, vec![music()]);
    v.modules[0].state = State::Failed("dock: the taskbar could not be hidden".into());
    v.modules[3].state = State::Off;
    v.modules[5].state = State::Failed(
        "games: the folder of the game could not be opened because another program holds it and will not let go".into(),
    );
    let hits = draw("modules-failed", &v, Some(MODULE + 1));
    has(&hits, &[MODULE, MODULE + 3, MODULE + 5]);

    // Even with everything failed, the last row is on the page.
    for m in &mut v.modules {
        m.state = State::Failed("it did not work".into());
    }
    let hits = draw("modules-all-failed", &v, None);
    let last_id = MODULE + v.modules.len() as Id - 1;
    let last = hits.iter().rfind(|(id, _)| *id == last_id).unwrap().1;
    let first_of_last = hits.iter().find(|(id, _)| *id == last_id).unwrap().1;
    assert!(first_of_last.h == HEIGHT + FAILED && last.bottom() <= Page::AREA.bottom(), "{first_of_last:?}");
}

#[test]
fn settings_pictures() {
    start_com();
    let mut v = view(Tab::Settings, vec![music()]);
    let hits = draw("settings", &v, Some(OVERLAY_KEY));
    has(&hits, &[OVERLAY_KEY, LAUNCHER_KEY, AUTOSTART, HIDDEN]);

    v.sub = Sub::Recording(LAUNCHER_KEY);
    v.errors = ["Ctrl+`", "Ctrl+Tab", "PrtSc", "Ctrl+PrtSc", "Alt+PrtSc"]
        .map(|key| format!("{key} is used by another program"))
        .into();
    v.autostart = false;
    has(&draw("recording", &v, None), &[OVERLAY_KEY, LAUNCHER_KEY, AUTOSTART, HIDDEN]);
}

#[test]
fn hidden_icon_pictures() {
    start_com();
    let mut v = view(Tab::Settings, vec![music()]);
    v.sub = Sub::Hidden;
    has(&draw("hidden", &v, Some(ICON + 1)), &[BACK, ICON, ICON + 2]);

    v.hidden.clear();
    let hits = draw("hidden-none", &v, Some(BACK));
    has(&hits, &[BACK]);
    assert!(!hits.iter().any(|(id, _)| *id >= ICON));

    v.hidden = (1..=61).map(|i| format!("program-{i}")).collect();
    let most = most_scroll(v.hidden.len());
    assert_eq!(most, 19);
    let hits = draw("hidden-many", &v, None);
    has(&hits, &[BACK, ICON, ICON + 23]);
    assert!(!hits.iter().any(|(id, _)| *id == ICON + 24), "the rest is further down");

    v.scroll = most;
    let hits = draw("hidden-many-end", &v, None);
    has(&hits, &[ICON + 60, ICON + 38]);
    assert!(!hits.iter().any(|(id, _)| *id == ICON + 37));
}

#[test]
fn a_short_list_does_not_scroll() {
    assert_eq!((most_scroll(0), most_scroll(24), most_scroll(25)), (0, 0, 1));
}
