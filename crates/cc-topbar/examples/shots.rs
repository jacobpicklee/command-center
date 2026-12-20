//! Draws the bar and the disk popup in many states: `cargo run -p cc-topbar --example shots`.
//! The pictures go to `target/shots/topbar-*.png`.

use cc_core::{Id, Image, Result, shot};
use cc_sys::disks::Disk;
use cc_sys::network::{self, Link};
use cc_topbar::view::*;
use cc_topbar::{BAR, Icon, disks};
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

const WIDE: f32 = 2560.0;
const FULL_HD: f32 = 1920.0;
const PORTRAIT: f32 = 1080.0;

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
    let _ = std::fs::create_dir_all(&dir);
    let shots = Shots { dir, icons: icons() };
    let normal = shots.normal();

    for (name, width) in [("2560", WIDE), ("1920", FULL_HD), ("1080", PORTRAIT)] {
        shots.bar(&format!("normal-{name}"), width, None, &normal)?;
        let long = View {
            media: Some(media("Wonderwall - Remastered 2…", true)),
            window: Some(shots.window("WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW…")),
            ..normal.clone()
        };
        shots.bar(&format!("long-{name}"), width, None, &long)?;
        shots.bar(&format!("expanded-{name}"), width, Some(TRAY + 3), &View { tray: shots.tray(17, 6), ..long })?;
    }

    let bar = |name: &str, hover, view: View| shots.bar(name, PORTRAIT, hover, &view);
    bar("hover-play", Some(PLAY), normal.clone())?;
    bar("hover-tray", Some(TRAY + 2), normal.clone())?;
    bar("hover-clock", Some(CLOCK), normal.clone())?;
    bar("hover-bell", Some(BELL), normal.clone())?;
    let paused = Media { can_prev: false, can_next: false, ..media("One session, paused", false) };
    bar("paused", None, View { media: Some(paused), ..normal.clone() })?;
    bar("nothing-playing", None, View { media: None, ..normal.clone() })?;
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
    // No service started, nothing is open.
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
            media: Some(media("Teardrop", true)),
            window: Some(self.window("lib.rs - command-center - Visual Stu…")),
            clock: "Dec 20, 03:45".into(),
            tray: self.tray_collapsed(5),
            network: Some(Sign::network(&network::State { link: Link::Ethernet, internet: true })),
            volume: Some(Volume { sign: Sign::volume(0.7, false, true), percent: None }),
            ..View::default()
        }
    }

    fn window(&self, title: &str) -> Window {
        Window { title: title.into(), icon: self.icon(0) }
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

fn media(title: &str, playing: bool) -> Media {
    Media { title: title.into(), playing, can_prev: true, can_next: true }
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
