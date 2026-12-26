//! Draws the bar and the disk popup in many states: `cargo run -p cc-topbar --example shots`.
//! The pictures go to `target/shots/topbar-*.png`.

use cc_core::{Id, Image, Result, shot};
use cc_sys::disks::Disk;
use cc_sys::network::{self, Link};
use cc_topbar::view::*;
use cc_topbar::{BAR, Icon, disks, meter};
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

const WIDE: f32 = 2560.0;
const FULL_HD: f32 = 1920.0;
const PORTRAIT: f32 = 1080.0;

const LONG_TITLE: &str = "The Slow Tide Comes Back Around (Remastered Anniversary Edition, Live at the Harbor)";
const LONG_ARTIST: &str = "Paper Lanterns and the Northern Lighthouse Orchestra featuring Harbor Lights";

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
    let _ = std::fs::create_dir_all(&dir);
    let shots = Shots { dir, icons: icons() };
    let normal = shots.normal();
    let playing = |title: &str, artist: &str| View { media: Some(media(title, artist, 1.0)), ..normal.clone() };

    for (name, width) in [("2560", WIDE), ("1920", FULL_HD), ("1080", PORTRAIT)] {
        shots.bar(&format!("normal-{name}"), width, None, &normal)?;
        let long = playing(LONG_TITLE, LONG_ARTIST);
        shots.bar(&format!("long-{name}"), width, None, &long)?;
        shots.bar(&format!("expanded-{name}"), width, Some(TRAY + 3), &View { tray: shots.tray(17, 6), ..long })?;
    }

    let bar = |name: &str, hover, view: View| shots.bar(name, PORTRAIT, hover, &view);
    bar("hover-media", Some(MEDIA), normal.clone())?;
    bar("hover-tray", Some(TRAY + 2), normal.clone())?;
    bar("hover-clock", Some(CLOCK), normal.clone())?;
    bar("hover-bell", Some(BELL), normal.clone())?;
    let paused = Media { playing: false, ..media("Paper Lanterns", "Harbor Lights", 1.0) };
    bar("paused", None, View { media: Some(paused.clone()), ..normal.clone() })?;
    let bare = Media { cover: Icon::default(), ..media("Paper Lanterns", "Harbor Lights", 1.0) };
    bar("no-cover", None, View { media: Some(bare.clone()), ..normal.clone() })?;
    bar("no-cover-paused", None, View { media: Some(Media { playing: false, ..bare }), ..normal.clone() })?;
    bar("no-artist", None, playing("A video in a browser", ""))?;
    bar("short", None, playing("Go", "Ox"))?;
    bar("long-title", None, playing(LONG_TITLE, "Harbor Lights"))?;
    bar("long-artist", None, playing("Paper Lanterns", LONG_ARTIST))?;
    bar("nothing-playing", None, View { media: None, ..normal.clone() })?;
    // Everything that takes room, on the narrowest monitor.
    let crowded = View {
        clock: "Wednesday, 30 September 2026".into(),
        tray: shots.tray(17, 14),
        ..playing(LONG_TITLE, LONG_ARTIST)
    };
    bar("crowded", None, crowded)?;

    for (name, volume, muted) in
        [("0", 0.0, false), ("3", 0.03, false), ("46", 0.46, false), ("100", 1.0, false), ("muted", 0.46, true)]
    {
        let view = meter::View { sign: Sign::volume(volume, muted, true), volume, muted };
        let path = shots.dir.join(format!("topbar-meter-{name}.png"));
        shot::png(&path, meter::WIDTH, meter::HEIGHT, None, shot::DESKTOP, |c| meter::paint(&view, c))?;
    }

    // The cover is made for each scale.
    for percent in [125, 150, 200] {
        let scale = percent as f32 / 100.0;
        let view = View { media: Some(media("Paper Lanterns", "Harbor Lights", scale)), ..normal.clone() };
        let (image, _) = shot::render(FULL_HD / 2.0, BAR, scale, None, |c| {
            c.fill(c.bounds(), 0.0, shot::DESKTOP);
            paint(&view, c);
        })?;
        shot::write_png(&shots.path(&format!("scale-{percent}")), &image)?;
    }

    let muted = Volume { sign: Sign::volume(0.4, true, true), percent: None };
    bar("muted", None, View { volume: Some(muted), ..normal.clone() })?;
    for percent in [5, 40, 100] {
        let sign = Sign::volume(percent as f32 / 100.0, false, true);
        bar(
            &format!("volume-{percent}"),
            None,
            View { volume: Some(Volume { sign, percent: None }), ..normal.clone() },
        )?;
        let wheel = Volume { sign, percent: Some(percent) };
        bar(&format!("wheel-{percent}"), Some(VOLUME), View { volume: Some(wheel), ..normal.clone() })?;
    }
    let net = |link, internet| Some(Sign::network(&network::State { link, internet }));
    bar("offline", None, View { network: net(Link::None, false), ..normal.clone() })?;
    bar("no-internet", None, View { network: net(Link::Ethernet, false), ..normal.clone() })?;
    for bars in 0..=4 {
        let wifi = net(Link::Wifi { ssid: "home".into(), bars }, true);
        bar(&format!("wifi-{bars}"), None, View { network: wifi, ..normal.clone() })?;
    }
    bar("unread", None, View { unread: true, disks: true, ..normal.clone() })?;
    bar("long-date", None, View { clock: "Wednesday, 30 September 2026".into(), ..normal.clone() })?;
    bar("all-hidden", None, View { tray: shots.tray_collapsed(0), ..normal.clone() })?;
    let mut tray = shots.tray(2, 5);
    for item in tray.iter_mut().flat_map(|t| t.icons.iter_mut()).step_by(2) {
        item.icon = Icon::new(&white(), 16);
    }
    bar("white-icons", Some(TRAY + 4), View { tray, ..normal.clone() })?;
    // No service started, nothing is playing.
    bar("empty", None, View { clock: normal.clock.clone(), ..View::default() })?;

    let gb = 1u64 << 30;
    let disk = |root: &str, label: &str, total, free| Disk {
        root: root.into(),
        label: label.into(),
        total: total * gb,
        free: free * gb,
    };
    let drives = [
        disk("C:\\", "Windows", 1863, 991),
        disk("D:\\", "", 931, 12),
        disk("F:\\", "A drive with a very long name", 3726, 3700),
    ];
    for (name, list) in [
        ("disks", Some(&drives[..])),
        ("disks-one", Some(&drives[..1])),
        ("disks-none", Some(&[][..])),
        ("disks-reading", None),
    ] {
        let path = shots.path(name);
        shot::png(&path, disks::WIDTH, disks::height(list), Some(1), shot::DESKTOP, |c| disks::paint(list, c))?;
    }
    println!("written to {}", shots.dir.display());
    Ok(())
}

struct Shots {
    dir: PathBuf,
    icons: Vec<Image>,
}

impl Shots {
    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("topbar-{name}.png"))
    }

    fn bar(&self, name: &str, width: f32, hover: Option<Id>, view: &View) -> Result<()> {
        shot::png(&self.path(name), width, BAR, hover, shot::DESKTOP, |c| paint(view, c))
    }

    fn normal(&self) -> View {
        View {
            media: Some(media("Paper Lanterns", "Harbor Lights", 1.0)),
            clock: "Dec 20, 03:45".into(),
            tray: self.tray_collapsed(5),
            network: Some(Sign::network(&network::State { link: Link::Ethernet, internet: true })),
            volume: Some(Volume { sign: Sign::volume(0.7, false, true), percent: None }),
            ..View::default()
        }
    }

    fn icon(&self, n: usize) -> Icon {
        self.icons.get(n % self.icons.len().max(1)).map(|i| Icon::new(i, 16)).unwrap_or_default()
    }

    fn tray_collapsed(&self, visible: usize) -> Option<Tray> {
        Some(Tray { expanded: false, ..self.tray(0, visible)? })
    }

    fn tray(&self, hidden: usize, visible: usize) -> Option<Tray> {
        let item = |n| TrayItem { key: n as u64, icon: self.icon(n), hidden: n < hidden };
        Some(Tray { chevron: true, expanded: true, icons: (0..hidden + visible).map(item).collect() })
    }
}

fn media(title: &str, artist: &str, scale: f32) -> Media {
    Media { title: title.into(), artist: artist.into(), playing: true, cover: cover(&sunset(), scale), scale }
}

/// An invented album cover, the size players get: a sun setting into the sea.
fn sunset() -> Image {
    const SKY: [u32; 4] = [0x3b2a5a, 0x6b3a6e, 0xa8506e, 0xe07a5f];
    let color = |x: i32, y: i32| -> u32 {
        if y < 40 {
            let in_sun = (x - 32).pow(2) + (y - 30).pow(2) <= 16 * 16;
            if in_sun { 0xffd28a } else { SKY[(y / 10) as usize] }
        } else if y % 6 < 3 && (x - 32).abs() < 18 - (y - 40) / 2 {
            0xf2a66a
        } else {
            0x1f3a5f
        }
    };
    let bgra = (0..64).flat_map(|y| (0..64).flat_map(move |x| (0xff00_0000 | color(x, y)).to_le_bytes())).collect();
    Image { w: 64, h: 64, bgra }
}

/// A white ring, for the many apps with a white icon.
fn white() -> Image {
    let ring = |x: i32, y: i32| (30..200).contains(&((x * 2 - 31).pow(2) + (y * 2 - 31).pow(2)).div_euclid(4));
    let bgra = (0..32).flat_map(|y| (0..32).flat_map(move |x| [if ring(x, y) { 255 } else { 0 }; 4])).collect();
    Image { w: 32, h: 32, bgra }
}

/// Icons every Windows has, in the sizes that tray apps send.
fn icons() -> Vec<Image> {
    let files =
        ["notepad.exe", "cmd.exe", "taskmgr.exe", "mmc.exe", "SnippingTool.exe", "mspaint.exe", "..\\explorer.exe"];
    let load = |(i, f): (usize, &&str)| {
        let path = PathBuf::from(r"C:\Windows\System32").join(f);
        cc_apps::icon_for_file(&path, [16, 20, 24, 32, 48, 64][i % 6])
    };
    files.iter().enumerate().filter_map(load).collect()
}
