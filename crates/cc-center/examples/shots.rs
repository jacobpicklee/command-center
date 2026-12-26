//! Pictures of every state, with invented data: `cargo run -p cc-center --example shots`

use cc_center::calendar::{Date, Month};
use cc_center::screens::{Bright, page, trial};
use cc_center::{WIDTH, gauges, inbox, locale::Names, notes, quick};
use cc_core::{Canvas, Id, Image, Page, Result, Widget, shot};
use cc_notify::{Access, Note};
use cc_sys::monitors::modes::{Mode, Modes, Size};
use cc_sys::monitors::{Answer, Choice, Level, Monitor, vcp};
use cc_sys::{audio, network};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let _ = std::fs::create_dir_all(dir());
    inbox_shots()?;
    quick_shots()?;
    monitor_shots()?;
    gauge_shots()
}

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots")
}

fn save(name: &str, height: f32, hover: Option<Id>, paint: impl FnOnce(&Canvas)) -> Result<()> {
    let path = dir().join(format!("cc-center-{name}.png"));
    shot::png(&path, WIDTH, height, hover, shot::DESKTOP, paint)
}

fn inbox_shots() -> Result<()> {
    let list = sample();
    let full = view(&list);
    let tall = inbox::height(&full);
    save("inbox", tall, None, |c| inbox::paint(&full, c))?;
    // Keys are handed out in order, starting at 1.
    save("inbox-hover-card", tall, Some(inbox::CARD + 2 * 2), |c| inbox::paint(&full, c))?;
    save("inbox-hover-close", tall, Some(inbox::CARD + 2 * 2 + 1), |c| inbox::paint(&full, c))?;

    let mut many: Vec<Note> = (0..4).flat_map(|_| sample()).collect();
    many.iter_mut().zip(1..).for_each(|(n, id)| n.id = id);
    let mut scrolled = view(&many);
    scrolled.scroll = 130.0;
    scrolled.dnd = Some(true);
    scrolled.access = Access::Failed;
    scrolled.month = scrolled.month.plus(2);
    save("inbox-full", 974.0, Some(inbox::CLEAR), |c| inbox::paint(&scrolled, c))?;

    for (name, access, dnd) in [
        ("empty", Access::Allowed, Some(false)),
        ("denied", Access::Denied, Some(true)),
        ("failed", Access::Failed, None),
        ("pending", Access::Pending, Some(false)),
    ] {
        let v = inbox::View { access, dnd, ..view(&[]) };
        save(&format!("inbox-{name}"), inbox::height(&v), None, |c| inbox::paint(&v, c))?;
    }
    Ok(())
}

fn view(list: &[Note]) -> inbox::View {
    let mut store = notes::Store::default();
    store.update(notes::shorten(list.to_vec()));
    let today = Date { year: 2026, month: 12, day: 20 };
    let names = Names::read();
    inbox::View {
        access: Access::Allowed,
        dnd: Some(false),
        rows: inbox::rows(store.shown(), SystemTime::now(), &names),
        scroll: 0.0,
        month: Month::of(today),
        today,
        names,
    }
}

fn sample() -> Vec<Note> {
    let note = |id, app: &str, title: &str, body: &str, minutes: u64| Note {
        id,
        app: app.into(),
        aumid: String::new(),
        title: title.into(),
        body: body.into(),
        attribution: String::new(),
        time: SystemTime::now() - Duration::from_secs(minutes * 60 + 5),
        logo: None,
    };
    let picture = Image { w: 32, h: 32, bgra: [0x87, 0xb3, 0xfa, 0xff].repeat(32 * 32) };
    vec![
        Note { logo: Some(picture), ..note(1, "Chat", "Robin", "Are we still on for tonight?", 0) },
        note(
            2,
            "Chat",
            "A group with a name that is much too long for one line",
            "This message goes on for quite a while, because some people write everything into one single message, \
             and then they add even more, until nobody reads it to the end any longer.",
            12,
        ),
        Note { attribution: "via example.org".into(), ..note(3, "Browser", "Download done", "report.pdf", 75) },
        note(4, "Backup", "Finished", "", 60 * 26),
        note(5, "", "Restart needed to finish installing updates for this device tonight", "", 60 * 24 * 12),
        note(6, "Größe & Ünïcode 日本", "Zeilen", "eins\nzwei 🎉\ndrei\nvier", 60 * 24 * 40),
    ]
}

fn quick_shots() -> Result<()> {
    let device = |name: &str, default| audio::Device { id: name.into(), name: name.into(), default };
    let normal = quick::View {
        audio: Some(audio::State {
            volume: 0.42,
            muted: false,
            devices: vec![
                device("Speakers (Example Audio)", true),
                device("Headphones", false),
                device("A monitor with a very long name (High Definition Audio Device)", false),
            ],
        }),
        network: Some(network::State { link: network::Link::Ethernet, internet: true }),
        bluetooth: Some(Some(true)),
        dnd: Some(false),
        screens: vec![
            bright("EX220A", Some(0.0)),
            bright("ACME M2700EXA", Some(0.35)),
            bright("ACME P2400EX", Some(0.6)),
        ],
    };
    let mut muted = normal.clone();
    if let Some(audio) = &mut muted.audio {
        (audio.muted, audio.volume) = (true, 1.0);
        audio.devices.truncate(1);
    }
    muted.bluetooth = Some(None);
    muted.dnd = Some(true);
    let link = network::Link::Wifi { ssid: "A network with a long name".into(), bars: 3 };
    muted.network = Some(network::State { link, internet: false });
    muted.screens = vec![
        bright("A monitor with a long name", Some(1.0)),
        Bright { away: true, ..bright("ACME P2400EX", Some(0.6)) },
        bright("Television", None),
        Bright { waiting: true, ..bright("New", None) },
    ];
    let mut silent = normal.clone();
    silent.audio = Some(audio::State::default());
    silent.network = Some(network::State::default());
    silent.screens.truncate(1);
    for (name, view, hover) in [
        ("quick", &normal, None),
        ("quick-hover-slider", &normal, Some(quick::SLIDER)),
        ("quick-hover-device", &normal, Some(quick::DEVICE + 1)),
        ("quick-hover-brightness", &normal, Some(quick::BRIGHT_ALL)),
        ("quick-muted", &muted, Some(quick::DND)),
        ("quick-no-device", &silent, Some(quick::NETWORK)),
        ("quick-unknown", &quick::View::default(), None),
    ] {
        save(name, quick::height(view), hover, |c| quick::paint(view, c))?;
    }
    Ok(())
}

fn gauge_shots() -> Result<()> {
    let view = |storage, memory, cpu, gpu| gauges::View { storage, memory, cpu, gpu };
    for (name, view) in [
        ("widget", view(Some(47), Some(62), Some(8), Some(31))),
        ("widget-full", view(Some(100), Some(93), Some(100), Some(100))),
        ("widget-idle", view(Some(3), Some(20), Some(0), Some(1))),
        ("widget-first", view(Some(47), Some(62), None, None)),
    ] {
        let (w, h) = gauges::SIZE;
        let path = dir().join(format!("cc-center-{name}.png"));
        shot::png(&path, w, h, None, shot::DESKTOP, |c| {
            Widget::paint_frame(c);
            gauges::paint(&view, c);
        })?;
    }
    Ok(())
}

fn bright(name: &str, level: Option<f32>) -> Bright {
    Bright { name: name.into(), level, waiting: false, away: false }
}

fn monitor_shots() -> Result<()> {
    let level = |code, now| Level { code, now, most: 100 };
    let choice = |code, now, values: &[u8]| Choice { code, now, values: values.into() };
    let size = |(w, h, rates): &(u32, u32, &[u32])| Size { w: *w, h: *h, rates: rates.to_vec() };
    let few =
        [(1920, 1080, &[75, 60, 59, 50][..]), (1680, 1050, &[60, 59]), (1280, 720, &[60, 59, 50]), (800, 600, &[60])];
    let left = Monitor {
        id: "left".into(),
        name: "EX220A".into(),
        answer: Answer::Yes,
        complete: true,
        levels: [(vcp::BRIGHTNESS, 0), (vcp::CONTRAST, 50), (vcp::RED, 48), (vcp::GREEN, 50), (vcp::BLUE, 41)]
            .into_iter()
            .chain(vcp::SATURATION.into_iter().chain(vcp::HUE).zip((40..).step_by(3)))
            .map(|(code, now)| level(code, now))
            .collect(),
        choices: vec![choice(vcp::PRESET, Some(0x0B), &[5, 6, 8, 0x0B]), choice(vcp::INPUT, Some(0x11), &[1, 0x11])],
        resets: vec![vcp::RESET_COLORS, vcp::RESET_ALL],
        turns_off: true,
        modes: Some(Modes { now: Mode { w: 1920, h: 1080, hz: 75, turn: 0 }, sizes: few.iter().map(size).collect() }),
        ..Default::default()
    };
    let many = (0..22).map(|n| size(&(2560 - 80 * n, 1440 - 45 * n, &[144, 120, 119, 60, 59, 50]))).collect();
    let main = Monitor {
        id: "main".into(),
        name: "ACME M2700EXA".into(),
        primary: true,
        levels: vec![
            level(vcp::BRIGHTNESS, 35),
            level(vcp::CONTRAST, 75),
            level(vcp::VOLUME, 50),
            level(vcp::RED, 100),
        ],
        choices: vec![
            choice(vcp::PRESET, None, &[5, 8, 0x0B, 0x0C]),
            choice(vcp::INPUT, Some(0x11), &[0x0F, 0x11, 0x12]),
            choice(vcp::PICTURE, Some(0), &[0, 5]),
        ],
        modes: Some(Modes { now: Mode { w: 2560, h: 1440, hz: 144, turn: 0 }, sizes: many }),
        ..left.clone()
    };
    let right = Monitor { id: "right".into(), name: "ACME P2400EX".into(), answer: Answer::No, ..Default::default() };
    let normal = page::View { list: vec![left, main, right], ..Default::default() };
    let on = |monitor: &str, tab| page::View { chosen: Some(monitor.into()), tab, ..normal.clone() };
    let mut reading = on("main", page::Tab::Picture);
    let [_, main, _] = &mut reading.list[..] else { return Ok(()) };
    (main.complete, main.turns_off) = (false, false);
    main.choices.clear();
    main.resets.clear();
    let away = page::View { away: vec!["main".into()], ..on("main", page::Tab::Picture) };
    let armed = page::View {
        armed: Some(vcp::RESET_COLORS),
        note: Some("That did not work. Nothing has changed.".into()),
        ..on("main", page::Tab::Picture)
    };
    for (name, view, hover) in [
        ("picture", on("main", page::Tab::Picture), Some(page::LEVEL + 0x10)),
        ("colors", on("main", page::Tab::Colours), None),
        ("colors-six", on("left", page::Tab::Colours), Some(page::LEVEL + 0x9D)),
        ("screen", on("main", page::Tab::Screen), Some(page::RATE + 60)),
        ("screen-few", on("left", page::Tab::Screen), Some(page::SIZE + 1)),
        ("no-answer", on("right", page::Tab::Picture), None),
        ("reading", reading, None),
        ("away", away, None),
        ("reset", armed, Some(page::TURN_OFF)),
        ("empty", page::View::default(), None),
    ] {
        let (w, h) = Page::OVERLAY;
        let path = dir().join(format!("cc-center-monitors-{name}.png"));
        shot::png(&path, w, h, hover, cc_core::theme::BASE, |c| page::paint(&view, c))?;
    }
    for (name, title, left) in [
        ("trial", "ACME M2700EXA now shows DisplayPort", Some(12)),
        ("trial-mode", "ACME P2400EX: 1920 x 1080 at 60 Hz, portrait, flipped", Some(1)),
        ("trial-stuck", "ACME M2700EXA is off", None),
    ] {
        let view = trial::View { title: title.into(), left };
        let path = dir().join(format!("cc-center-monitors-{name}.png"));
        shot::png(&path, trial::WIDTH, trial::HEIGHT, None, shot::DESKTOP, |c| trial::paint(&view, c))?;
    }
    Ok(())
}
