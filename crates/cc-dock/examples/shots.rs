//! Pictures of the dock in `target/shots/dock-*.png`, with real icons from this PC.

use cc_core::{Bitmap, Id, Image, Result, shot};
use cc_dock::model::Mark;
use cc_dock::view::{HEIGHT, Icon, Item, View, layout, paint};
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let windows = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_default();
    let system = windows.join("System32");
    let exes = ["notepad", "mspaint", "cmd", "taskmgr", "mmc", "charmap", "msinfo32", "control", "perfmon", "calc"];
    let mut paths: Vec<PathBuf> = exes.iter().map(|e| system.join(format!("{e}.exe"))).collect();
    paths.insert(0, windows.join("explorer.exe"));
    paths.insert(1, r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".into());
    let image = |path: &PathBuf| -> Option<Image> { cc_apps::icon_for_file(path, 24) };
    let icons: Vec<Icon> =
        paths.iter().filter_map(image).map(|i| Bitmap::new(&i).map_or(Icon::Absent, Icon::Ready)).collect();
    assert!(icons.len() > 4, "only {} icons", icons.len());

    use Mark::*;
    let item = |(i, mark): (usize, &Mark)| Item { id: i as Id + 1, icon: icons[i % icons.len()].clone(), mark: *mark };
    let items = |marks: &[Mark]| marks.iter().enumerate().map(item).collect::<Vec<Item>>();

    picture("idle", items(&[Closed, Closed, Closed, Closed]), None, 2560.0)?;
    picture("normal", items(&[Running, Active, Closed, Closed, Running, Running]), None, 2560.0)?;
    picture("hover", items(&[Running, Active, Closed, Closed, Running, Running]), Some(2), 2560.0)?;
    picture("hover-off", items(&[Running, Active, Closed, Closed]), Some(3), 2560.0)?;
    picture("flashing", items(&[Closed, Active, Closed, Flashing, Running]), None, 2560.0)?;
    let mut loading = items(&[Closed, Closed, Closed, Running, Active, Running]);
    loading.iter_mut().take(4).for_each(|i| i.icon = Icon::Loading);
    loading[5].icon = Icon::Absent;
    picture("loading", loading, None, 2560.0)?;
    let many: Vec<Mark> = (0..25).map(|i| [Running, Running, Active, Closed][if i == 9 { 2 } else { i % 2 }]).collect();
    picture("25-on-1080", items(&many), Some(12), 1080.0)?;
    picture("60-on-1080", items(&[Running; 60]), None, 1080.0)?;
    Ok(())
}

fn picture(name: &str, items: Vec<Item>, hover: Option<Id>, room: f32) -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
    std::fs::create_dir_all(&dir).expect("target/shots");
    let view = View { layout: layout(items.len(), room), items: &items };
    shot::png(&dir.join(format!("dock-{name}.png")), view.layout.width, HEIGHT, hover, shot::DESKTOP, |c| {
        paint(&view, c)
    })
}
