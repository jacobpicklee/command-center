//! Pictures of every state, with invented data: `cargo run -p cc-center --example shots`

use cc_center::calendar::{Date, Month};
use cc_center::{WIDTH, inbox, locale::Names, notes, quick};
use cc_core::{Canvas, Id, Image, Result, shot};
use cc_notify::{Access, Note};
use cc_sys::{audio, network};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let _ = std::fs::create_dir_all(dir());
    inbox_shots()?;
    quick_shots()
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
    let mut silent = normal.clone();
    silent.audio = Some(audio::State::default());
    silent.network = Some(network::State::default());
    for (name, view, hover) in [
        ("quick", &normal, None),
        ("quick-hover-slider", &normal, Some(quick::SLIDER)),
        ("quick-hover-device", &normal, Some(quick::DEVICE + 1)),
        ("quick-muted", &muted, Some(quick::DND)),
        ("quick-no-device", &silent, Some(quick::NETWORK)),
        ("quick-unknown", &quick::View::default(), None),
    ] {
        save(name, quick::height(view), hover, |c| quick::paint(view, c))?;
    }
    Ok(())
}
