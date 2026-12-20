//! Clicks, menus and tips on the real desktop, with the Windows taskbar left alone. Acts only on windows it
//! opened itself. Hold `target\live-desktop.lock` while it runs, about 30 seconds:
//! `cargo test -p cc-dock --lib -- --ignored --exact live_tests::on_the_desktop --nocapture`

use super::*;
use crate::model::Mark;
use cc_core::{Action, App as Program, Image, ModuleDef, Part, shot};
use std::path::Path;
use std::process::{Child, Command};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

static DONE: AtomicBool = AtomicBool::new(false);
static FAILED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static CHILD: Mutex<Option<Child>> = Mutex::new(None);
static UNLOADED_IN_ORDER: AtomicBool = AtomicBool::new(false);

struct Fake;
impl Taskbar for Fake {
    fn is_hidden(&self) -> bool {
        true
    }
    fn gives_space(&self) -> bool {
        false
    }
}
impl Drop for Fake {
    /// When the taskbar comes back, our bars have to be gone.
    fn drop(&mut self) {
        let mut after = None;
        while let Ok(h) = unsafe { FindWindowExW(None, after, w!("CommandCenterSurface"), None) } {
            if pid(h.0 as isize) == std::process::id() {
                return;
            }
            after = Some(h);
        }
        UNLOADED_IN_ORDER.store(true, SeqCst);
    }
}

fn pid(hwnd: isize) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(HWND(hwnd as _), Some(&mut pid)) };
    pid
}

/// Another program as far as Windows is concerned: three windows, one of which keeps changing its title.
#[test]
#[ignore = "started by on_the_desktop"]
fn window_process() {
    if std::env::var_os("CC_DOCK_WINDOWS").is_none() {
        return;
    }
    unsafe extern "system" fn procedure(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match m {
            WM_TIMER if wp.0 == 1 => {
                let n = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
                let _ = unsafe { SetWindowTextW(h, &HSTRING::from(format!("dock test 1, changing {n}"))) };
            }
            WM_TIMER => std::process::exit(0),
            WM_APP => {
                let size = size_of::<FLASHWINFO>() as u32;
                let flash = FLASHWINFO { cbSize: size, hwnd: h, dwFlags: FLASHW_ALL, uCount: 3, dwTimeout: 0 };
                let _ = unsafe { FlashWindowEx(&flash) };
            }
            _ => return unsafe { DefWindowProcW(h, m, wp, lp) },
        }
        LRESULT(0)
    }
    unsafe {
        let class = w!("cc-dock-test");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            lpszClassName: class,
            hIcon: LoadIconW(None, IDI_SHIELD).unwrap_or_default(),
            ..Default::default()
        });
        let titles =
            ["dock test 1", "dock test 2", "dock test 3 with a title that goes on and on and on, far past any menu"];
        for (i, title) in (0..).zip(titles) {
            let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
            let at = 200 + i * 60;
            let title = HSTRING::from(title);
            let h = CreateWindowExW(Default::default(), class, &title, style, at, at, 360, 160, None, None, None, None);
            if let (0, Ok(h)) = (i, h) {
                SetTimer(Some(h), 1, 50, None);
                SetTimer(Some(h), 2, 45_000, None);
            }
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            DispatchMessageW(&msg);
        }
    }
}

struct Script {
    dock: Dock,
    step: u32,
    waited: u32,
    charmap: String,
    draws: u32,
    was_active: Option<isize>,
    explorer: Vec<isize>,
}

const TICK: u32 = 500;
const MINE: &str = "cc_dock-";

impl Module for Script {
    fn event(&mut self, event: Event) {
        if let Event::Timer(TICK) = event {
            let ctx = self.dock.ctx.clone();
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.tick())).is_err() {
                ctx.quit();
            }
            return;
        }
        self.dock.event(event);
    }
}

impl Script {
    fn check(&self, ok: bool, what: &str) {
        println!("{} {what}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            FAILED.lock().unwrap().push(what.into());
            let (front, mut class) = (unsafe { GetForegroundWindow() }, [0u16; 64]);
            let n = unsafe { GetClassNameW(front, &mut class) } as usize;
            let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
            let _ = unsafe { GetLastInputInfo(&mut last) };
            let idle = unsafe { GetTickCount() }.wrapping_sub(last.dwTime);
            println!(
                "     in front: {} {}, last input {idle} ms ago",
                pid(front.0 as isize),
                String::from_utf16_lossy(&class[..n])
            );
        }
    }

    fn key(&self, test: impl Fn(&Key) -> bool) -> Option<(Id, Key, Vec<isize>)> {
        let (id, key) = self.dock.keys.iter().find(|(_, k)| test(k))?;
        Some((*id, key.clone(), windows_of(&self.dock.groups, key).to_vec()))
    }
    fn mine(&self) -> (Id, Key, Vec<isize>) {
        let child = CHILD.lock().unwrap().as_ref().map_or(0, Child::id);
        let found = self.key(|k| matches!(k, Key::Other(exe) if exe.contains(MINE)));
        let (id, key, windows) = found.unwrap_or((0, Key::Other(String::new()), Vec::new()));
        // Nothing below may touch a window of the user's.
        assert!(windows.iter().all(|&w| pid(w) == child || pid(w) == 0), "not our windows");
        (id, key, windows)
    }
    fn folders(&self) -> Vec<isize> {
        windows_of(&self.dock.groups, &Key::App("Microsoft.Windows.Explorer".into())).to_vec()
    }
    fn map(&self) -> (Id, Key, Vec<isize>) {
        self.key(|k| *k == Key::App(self.charmap.clone())).unwrap_or((0, Key::Other(String::new()), Vec::new()))
    }
    fn press(&mut self, id: Id, button: Button) {
        let surface = self.dock.bars[0].surface.id();
        self.dock.event(Event::Surface(surface, Input::Down { id: Some(id), button, x: 0.0, y: 0.0 }));
        self.dock.event(Event::Surface(surface, Input::Click { id, button, x: 0.0, y: 0.0, double: false }));
    }
    fn pick(&mut self, row: Id) {
        let menu = self.dock.menu.as_ref().map(|m| m.menu.id());
        self.check(menu.is_some(), "the menu is still open");
        if let Some(menu) = menu {
            let click = Input::Click { id: row, button: Button::Left, x: 0.0, y: 0.0, double: false };
            self.dock.event(Event::Surface(menu, click));
        }
    }
    fn mark(&self, id: Id) -> Mark {
        self.dock.items.iter().find(|i| i.id == id).map_or(Mark::Closed, |i| i.mark)
    }

    /// Waits up to 8 seconds for `ready`, then goes on regardless.
    fn when(&mut self, ready: bool) -> bool {
        self.waited += 1;
        ready || self.waited > 20
    }

    fn tick(&mut self) {
        let active = self.dock.tracker.active();
        let next = match self.step {
            0 => {
                let quiet = self.dock.items.iter().all(|i| !matches!(i.icon, view::Icon::Loading));
                let ready = self.when(self.dock.catalog_answered && quiet);
                if ready {
                    self.check(self.waited <= 20, "icons loaded");
                    for ((_, key), item) in self.dock.keys.iter().zip(&self.dock.items) {
                        let n = windows_of(&self.dock.groups, key).len();
                        let icon = matches!(item.icon, view::Icon::Ready(_));
                        println!("     {:?} icon={icon} windows={n} {key:?}", item.mark);
                    }
                    let gone = Key::App("no.such.app".into());
                    self.check(self.key(|k| *k == gone).is_none(), "a pin without its app is not shown");
                    let saved = self.dock.ctx.config().dock_pins.contains(&"no.such.app".to_string());
                    self.check(saved, "and stays in the config");
                    self.check(self.dock.bars.len() == monitors().len(), "one bar for each monitor");
                    picture("dock", &self.dock.bars[0].surface);
                    let me = std::env::current_exe().unwrap();
                    let mut child = Command::new(me);
                    child.args(["--ignored", "--exact", "live_tests::window_process"]).env("CC_DOCK_WINDOWS", "1");
                    *CHILD.lock().unwrap() = child.spawn().ok();
                }
                ready
            }
            1 => {
                let ready = self.mine().2.len() == 3;
                self.when(ready) && {
                    self.check(ready, "three windows make one item");
                    true
                }
            }
            // Four clicks: the first goes to a window that is not active, then on through all of them.
            2..=5 => {
                if self.step > 2 {
                    self.check(active.is_some() && active != self.was_active, "the click went to another window");
                    self.check(self.mark(self.mine().0) == Mark::Active, "marked as active");
                }
                self.was_active = active;
                self.press(self.mine().0, Button::Left);
                true
            }
            6 => {
                self.draws = self.dock.draws;
                true
            }
            // Two seconds of a title changing 20 times a second.
            7..=10 => true,
            11 => {
                let (more, changed) = (self.dock.draws - self.draws, self.dock.tracker.windows());
                self.check(more == 0, &format!("changing titles draw nothing ({more})"));
                self.check(changed.iter().any(|w| w.title.contains("changing")), "the title did change");
                let other = self.mine().2.into_iter().find(|w| Some(*w) != active);
                if let Some(other) = other {
                    let _ = unsafe { PostMessageW(Some(HWND(other as _)), WM_APP, WPARAM(0), LPARAM(0)) };
                }
                true
            }
            12 => {
                let flashing = self.mark(self.mine().0) == Mark::Flashing;
                self.when(flashing) && {
                    self.check(flashing, &format!("a flashing window shows, after {} ticks", self.waited));
                    picture("flashing", &self.dock.bars[0].surface);
                    self.dock.hover = Some((self.dock.bars[0].surface.id(), self.mine().0));
                    self.dock.show_tip();
                    self.check(self.dock.tip.is_some(), "tip opens");
                    true
                }
            }
            13 => {
                picture("tip", &self.dock.bars[0].surface);
                self.press(self.mine().0, Button::Right);
                self.check(self.dock.tip.is_none(), "a press closes the tip");
                true
            }
            14 => {
                picture("menu", &self.dock.bars[0].surface);
                let windows = self.mine().2;
                println!("     closing {windows:x?}");
                self.pick(CLOSE);
                true
            }
            15 => {
                let gone = self.mine().2.is_empty();
                self.when(gone) && {
                    self.check(gone, "all its windows closed and the item is gone");
                    let (id, _, windows) = self.map();
                    assert!(id != 0 && windows.is_empty(), "the user has Character Map open");
                    self.press(id, Button::Left);
                    true
                }
            }
            16 => {
                let (id, _, windows) = self.map();
                self.when(windows.len() == 1 && self.mark(id) == Mark::Active) && {
                    self.check(windows.len() == 1, "a click starts it, under its pin");
                    self.check(self.mark(id) == Mark::Active, "and it is active");
                    self.press(id, Button::Left);
                    true
                }
            }
            17 => {
                let (id, _, windows) = self.map();
                let small = windows.first().is_some_and(|&w| unsafe { IsIconic(HWND(w as _)) }.as_bool());
                self.check(small && self.mark(id) == Mark::Running, "the next click minimizes it");
                self.press(id, Button::Left);
                true
            }
            18 => {
                let (id, _, windows) = self.map();
                self.check(active.is_some() && active == windows.first().copied(), "and another brings it back");
                self.press(id, Button::Middle);
                true
            }
            19 => {
                let (id, _, windows) = self.map();
                self.when(windows.len() == 2) && {
                    self.check(windows.len() == 2, "a middle click opens a second one");
                    self.press(id, Button::Right);
                    true
                }
            }
            20 => {
                self.pick(PIN);
                true
            }
            21 => {
                let (id, ..) = self.map();
                self.check(!self.dock.ctx.config().dock_pins.contains(&self.charmap), "unpinned");
                self.check(id != 0, "still there while it runs");
                self.press(id, Button::Right);
                self.pick(PIN);
                true
            }
            22 => {
                self.check(self.dock.ctx.config().dock_pins.last() == Some(&self.charmap), "pinned again, at the end");
                self.press(self.map().0, Button::Right);
                self.pick(CLOSE);
                true
            }
            23 => {
                let (_, _, windows) = self.map();
                self.when(windows.is_empty()) && {
                    self.check(windows.is_empty(), "both closed from the menu");
                    true
                }
            }
            24 => {
                self.explorer = self.folders();
                let _ = Command::new("explorer.exe").arg(std::env::temp_dir()).spawn();
                true
            }
            25 => {
                let mut new = self.folders();
                new.retain(|w| !self.explorer.contains(w));
                self.when(new.len() == 1) && {
                    self.check(new.len() == 1, "a folder window belongs to the File Explorer pin");
                    let pins =
                        self.dock.keys.iter().filter(|(_, k)| format!("{k:?}").to_lowercase().contains("explorer"));
                    self.check(pins.count() == 1, "and there is no second File Explorer");
                    self.explorer = new;
                    true
                }
            }
            // It ignores a request to close while it is still opening.
            26..=28 => true,
            29 => {
                self.explorer.iter().for_each(|&w| cc_wins::close(w));
                true
            }
            30 => {
                let open = self.folders();
                let gone = !self.explorer.iter().any(|w| open.contains(w));
                self.when(gone) && {
                    self.check(gone, "the folder window closed");
                    true
                }
            }
            _ => {
                DONE.store(true, SeqCst);
                return self.dock.ctx.quit();
            }
        };
        if next {
            self.step += 1;
            self.waited = 0;
        }
    }
}

/// The bar, and what is open above it.
fn picture(name: &str, bar: &Surface) {
    let r = bar.rect();
    let (x, y, w, h) = (r.x - 60, r.y - 330, r.w + 420, r.h + 330);
    let image = unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, w, h);
        let before = SelectObject(dc, bitmap.into());
        let _ = BitBlt(dc, 0, 0, w, h, Some(screen), x, y, SRCCOPY);
        SelectObject(dc, before);
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (w, -h);
        (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        GetDIBits(dc, bitmap, 0, h as u32, Some(bgra.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
        Image { w: w as u32, h: h as u32, bgra }
    };
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/shots/dock-live-{name}.png"));
    shot::write_png(&path, &image).unwrap();
}

fn load_script(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let charmap = ctx.config().dock_pins[1].clone();
    ctx.timer(TICK, Duration::from_millis(450));
    let dock = Dock::new(ctx, Box::new(Fake))?;
    Ok(Box::new(Script { dock, step: 0, waited: 0, charmap, draws: 0, was_active: None, explorer: Vec::new() }))
}

static DEFS: &[ModuleDef] = &[ModuleDef {
    id: "bars",
    name: "Dock",
    about: "",
    listed: true,
    parts: &[Part { name: "dock", load: load_script }],
}];

#[test]
#[ignore = "uses the real desktop"]
fn on_the_desktop() {
    let dir = std::env::temp_dir().join(format!("cc-dock-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let (send, loaded) = std::sync::mpsc::channel();
    let catalog = Catalog::start(std::sync::Arc::new(move |()| send.send(()).unwrap_or_default())).unwrap();
    loaded.recv_timeout(Duration::from_secs(20)).unwrap();
    let is_charmap =
        |a: &&App| a.exe.as_ref().is_some_and(|e| e.to_string_lossy().to_lowercase().ends_with("charmap.exe"));
    let charmap = catalog.all().iter().find(is_charmap).expect("Character Map").id.clone();
    drop(catalog);

    let path = dir.join("config.toml");
    let text = format!(
        "dock_pins = ['Microsoft.Windows.Explorer', '{charmap}', 'no.such.app', 'MSEdge']\n\
         [hotkeys]\noverlay = 'Ctrl+Alt+Shift+F23'\nlauncher = 'Ctrl+Alt+Shift+F22'\n"
    );
    std::fs::write(&path, text).unwrap();
    let program = Program::with_config(DEFS, |_: Action| {}, path).unwrap();
    program.run();
    if let Some(mut child) = CHILD.lock().unwrap().take() {
        let _ = child.kill();
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(DONE.load(SeqCst), "the script did not finish");
    assert!(UNLOADED_IN_ORDER.load(SeqCst), "the taskbar came back before our bars were gone");
    assert_eq!(*FAILED.lock().unwrap(), Vec::<String>::new());
}
