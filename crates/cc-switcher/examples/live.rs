//! Alt+Tab with real keys, between windows of its own: `cargo run --release -p cc-switcher --example live`
//!
//! Takes under a minute and holds the desktop lock meanwhile. The switcher runs in one child process and knows only
//! the windows of the other one. No key is sent unless one of those windows is in front, and it stops as soon as
//! something else is. With `hand [seconds]`, it only runs the switcher, with all windows, to try it. With
//! `toggle`, it turns the switcher off and on and shows what that leaves behind.
//!
//! Prints counts and whether things worked, and never the title of any other window. Leaves a picture of the panel in
//! `target/shots/switcher-live.png`.

#[path = "live/app.rs"]
mod app;
#[path = "live/desk.rs"]
mod desk;
#[path = "live/windows.rs"]
mod windows_of_ours;

use cc_core::{Monitor, at_cursor};
use cc_switcher::layout::{Layout, Room, preview_height};
use desk::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows_of_ours::{COLORS, title};

type Outcome<T = ()> = Result<T, String>;

const ALT: u16 = 0x12;
const TAB: u16 = 0x09;
const SHIFT: u16 = 0x10;
const ESC: u16 = 0x1B;
const DELETE: u16 = 0x2E;
const ROUNDS: usize = 40;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str);
    let done = match arg(0) {
        Some("--app") => app::run(PathBuf::from(arg(1).unwrap_or_default()), arg(2) == Some("all")),
        Some("--windows") => windows_of_ours::run(),
        Some("hand") => locked(|config| {
            let _app = Child::start(&["--app", config, "all"])?;
            println!("Alt+Tab is ours now");
            wait(1000 * arg(1).and_then(|s| s.parse().ok()).unwrap_or(50));
            Ok(())
        }),
        Some("toggle") => locked(|config| toggle(&mut Child::start(&["--app", config])?)),
        _ => locked(test),
    };
    if let Err(why) = done {
        println!("FAILED: {why}");
        std::process::exit(1);
    }
}

/// With the desktop lock and a config of its own, both gone afterwards.
fn locked(run: impl FnOnce(&str) -> Outcome) -> Outcome {
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir(&self.0);
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let lock = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/live-desktop.lock");
    std::fs::create_dir(&lock).map_err(|_| "somebody else holds target\\live-desktop.lock")?;
    let _lock = Gone(lock);
    let config = Gone(std::env::temp_dir().join(format!("cc-switcher-live-{}.toml", std::process::id())));
    let hotkeys = "[hotkeys]\noverlay = \"Ctrl+Alt+Shift+F23\"\nlauncher = \"Ctrl+Alt+Shift+F24\"\n";
    std::fs::write(&config.0, hotkeys).map_err(|e| e.to_string())?;
    see_real_pixels();
    run(&config.0.to_string_lossy())
}

/// Off and on again. Nothing may stay behind.
fn toggle(app: &mut Child) -> Outcome {
    for _ in 0..4 {
        println!("       before 10 rounds: {}", usage(app));
        app.tell("toggle 10")?;
        app.wait_for("toggled", 20_000)?;
        wait(700);
    }
    println!("       off and on, 40 times: {}", usage(app));
    Ok(())
}

struct Test {
    app: Child,
    windows: Child,
    failed: usize,
}

/// Whatever happens, no key stays down.
impl Drop for Test {
    fn drop(&mut self) {
        for vk in [TAB, ESC, SHIFT, ALT] {
            if is_down(vk) {
                key(vk, false);
            }
        }
    }
}

fn test(config: &str) -> Outcome {
    if cc_core::fullscreen_in_front() {
        return Err("something is fullscreen, so not now".into());
    }
    watch_for_people();
    let home = Home::here();
    let windows = Child::start(&["--windows"])?;
    let app = Child::start(&["--app", config])?;
    let mut t = Test { app, windows, failed: 0 };
    let done = t.all();
    let failed = t.failed;
    drop(t);
    drop(home);
    done?;
    if failed == 0 { Ok(()) } else { Err(format!("{failed} checks")) }
}

impl Test {
    fn check(&mut self, what: &str, ok: bool) {
        println!("{} {what}", if ok { "ok    " } else { "WRONG " });
        self.failed += usize::from(!ok);
    }

    fn all(&mut self) -> Outcome {
        wait(500);
        let before = usage(&self.app);
        self.quick()?;
        self.held()?;
        self.closing()?;
        self.mouse()?;
        self.minimized()?;
        self.unseen()?;
        self.stock()?;
        self.many()?;
        println!("before the first panel: {before}");
        self.rounds()
    }

    /// Red is in front, then green, then blue, then yellow.
    fn arrange(&mut self) -> Outcome {
        for name in COLORS.iter().rev() {
            self.windows.tell(&format!("front {name}"))?;
            let there = until(1000, || self.front().as_deref() == Some(*name));
            if !there {
                return Err(format!("{name} did not come to the front"));
            }
        }
        wait(60);
        self.windows.said();
        Ok(())
    }

    /// The window of ours that is in front, by its colour.
    fn front(&self) -> Option<String> {
        let hwnd = in_front();
        let name = COLORS.iter().chain(&["asleep"]).find(|c| find(&title(c)) == Some(hwnd))?;
        Some((*name).to_owned())
    }

    fn down(&self, vk: u16) -> Outcome {
        if people() > 0 {
            return Err(format!("somebody uses the PC ({} events), so no more keys", people()));
        }
        if pid_of(in_front()) != self.windows.pid() {
            let class = class_of(in_front());
            return Err(format!("another program is in front ({class}), so no more keys"));
        }
        key(vk, true);
        wait(15);
        Ok(())
    }

    fn up(&self, vk: u16) {
        key(vk, false);
        wait(15);
    }

    fn press(&self, vk: u16) -> Outcome {
        self.down(vk)?;
        self.up(vk);
        Ok(())
    }

    fn panel(&self) -> Option<Px> {
        panel_of(self.app.pid())
    }

    fn open(&mut self) -> Outcome {
        self.down(ALT)?;
        self.press(TAB)?;
        if until(1500, || self.panel().is_some()) { Ok(()) } else { Err("no panel".into()) }
    }

    /// Lets go of Alt and looks at everything that should be true then.
    fn commit(&mut self, what: &str, expected: &str) {
        self.up(ALT);
        let there = until(700, || self.front().as_deref() == Some(expected));
        let gone = until(300, || self.panel().is_none());
        wait(60);
        let stuck = [ALT, TAB, SHIFT, ESC, DELETE].iter().any(|&k| is_down(k));
        // A letter or a menu in a window means that it got what was meant for the panel.
        let leaked: Vec<String> = self.windows.said().into_iter().filter(|l| !l.starts_with("closed")).collect();
        let ok = there && gone && !stuck && leaked.is_empty();
        self.check(what, ok);
        if !ok {
            println!("       in front {:?}, panel gone {gone}, stuck {stuck}, leaked {leaked:?}", self.front());
        }
    }

    fn quick(&mut self) -> Outcome {
        self.arrange()?;
        let mut seen = false;
        for expected in ["green", "red", "green"] {
            self.down(ALT)?;
            self.press(TAB)?;
            seen |= self.panel().is_some();
            self.commit(&format!("quick, to {expected}"), expected);
        }
        self.check("no panel was shown", !seen);
        self.arrange()?;
        self.down(ALT)?;
        self.press(TAB)?;
        self.press(TAB)?;
        self.commit("quick, two back", "blue");
        Ok(())
    }

    fn held(&mut self) -> Outcome {
        for (what, keys, expected) in [
            ("held", &[][..], "green"),
            ("Tab", &[TAB], "blue"),
            ("arrows", &[0x27, 0x27, 0x25], "blue"),
            ("arrow down and up", &[0x28, 0x26], "green"),
            ("typing yel", &[0x59, 0x45, 0x4C], "yellow"),
            ("typing and Backspace", &[0x59, 0x08], "green"),
        ] {
            self.arrange()?;
            self.open()?;
            for &vk in keys {
                self.press(vk)?;
            }
            self.commit(what, expected);
        }
        self.arrange()?;
        self.open()?;
        self.down(SHIFT)?;
        self.press(TAB)?;
        self.up(SHIFT);
        self.commit("Shift+Tab", "red");
        self.arrange()?;
        self.open()?;
        self.press(0x34)?;
        self.commit("4 jumps to the fourth", "yellow");
        self.arrange()?;
        self.open()?;
        self.press(ESC)?;
        let gone = until(300, || self.panel().is_none());
        self.check("Esc closes the panel while Alt is held", gone);
        self.commit("and stays where it was", "red");
        Ok(())
    }

    fn closing(&mut self) -> Outcome {
        self.windows.tell("spare")?;
        until(1000, || find(&title("spare")).is_some());
        self.arrange()?;
        self.windows.tell("front spare")?;
        until(1000, || find(&title("spare")) == Some(in_front()));
        self.windows.tell("front red")?;
        until(1000, || self.front().as_deref() == Some("red"));
        wait(100);
        self.open()?;
        self.press(DELETE)?;
        let closed = until(1000, || find(&title("spare")).is_none());
        self.check("Delete closed the selected window", closed && self.panel().is_some());
        self.check("and only that one", COLORS.iter().all(|c| find(&title(c)).is_some()));
        wait(100);
        self.commit("the next one is selected", "green");
        Ok(())
    }

    /// Where the tile at this place is, on the screen. Our windows are in `order`.
    fn tile(&self, order: &[&str], place: usize) -> Outcome<(i32, i32)> {
        let panel = self.panel().ok_or("no panel")?;
        let monitor: Monitor = at_cursor().ok_or("no monitor")?;
        let aspects: Vec<f32> = order.iter().filter_map(|c| aspect(find(&title(c))?)).collect();
        let room = Room::on((monitor.work.w as f32 / monitor.scale, monitor.work.h as f32 / monitor.scale));
        let layout = Layout::new(&aspects, preview_height(&aspects, room), false, room, 1, 0);
        if (layout.size.0 * monitor.scale - panel.w as f32).abs() > 2.0 {
            return Err(format!("the panel is {} wide, not {:.0}", panel.w, layout.size.0 * monitor.scale));
        }
        let tile = layout.visible(place).ok_or("no such tile")?;
        let at = |from: i32, by: f32| from + (by * monitor.scale) as i32;
        Ok((at(panel.x, tile.x + tile.w / 2.0), at(panel.y, tile.y + tile.h / 2.0)))
    }

    fn mouse(&mut self) -> Outcome {
        self.arrange()?;
        self.open()?;
        wait(200);
        let picture = self.panel().ok_or("no panel")?;
        save_picture(picture, "switcher-live")?;
        let yellow = self.tile(&COLORS, 3)?;
        self.press(ESC)?;
        self.commit("(looked where the tiles are)", "red");

        self.arrange()?;
        move_to(yellow);
        self.open()?;
        wait(200);
        self.commit("a resting pointer selects nothing", "green");

        self.arrange()?;
        self.open()?;
        wait(150);
        move_to((yellow.0 + 6, yellow.1));
        wait(150);
        self.commit("a moved one does", "yellow");

        self.arrange()?;
        self.open()?;
        let blue = self.tile(&COLORS, 2)?;
        move_to(blue);
        wait(100);
        click();
        let there = until(700, || self.front().as_deref() == Some("blue"));
        self.check("a click switches while Alt is held", there && self.panel().is_none());
        self.commit("and letting go changes nothing", "blue");

        self.arrange()?;
        self.open()?;
        let red = find(&title("red")).and_then(corner).ok_or("no red window")?;
        if pid_of(under(red)) == self.windows.pid() {
            move_to(red);
            click();
            let gone = until(500, || self.panel().is_none());
            self.check("a click beside the panel closes it", gone);
        } else {
            println!("skip   a click beside the panel: something covers our window");
            self.press(ESC)?;
        }
        self.commit("and nothing is switched", "red");
        Ok(())
    }

    fn minimized(&mut self) -> Outcome {
        self.arrange()?;
        self.windows.tell("minimize green")?;
        until(1000, || find(&title("green")).is_some_and(is_minimized));
        self.windows.tell("asleep")?;
        until(1000, || find(&title("asleep")).is_some());
        self.windows.tell("front red")?;
        wait(400);
        self.windows.said();
        self.open()?;
        wait(400);
        save_picture(self.panel().ok_or("no panel")?, "switcher-live-minimized")?;
        for letter in [0x47, 0x52, 0x45] {
            self.press(letter)?;
        }
        self.commit("a minimized window opens", "green");
        self.check("it is not minimized any more", !find(&title("green")).is_some_and(is_minimized));
        self.windows.tell("close asleep")?;
        until(1000, || find(&title("asleep")).is_none());
        Ok(())
    }

    /// Alt goes up where our hook cannot see it, as on the lock screen.
    fn unseen(&mut self) -> Outcome {
        self.arrange()?;
        self.open()?;
        key_unseen(ALT, false);
        let gone = until(400, || self.panel().is_none());
        self.check("Alt let go unseen closes the panel", gone);
        self.commit("and switches nothing", "red");
        self.down(ALT)?;
        self.press(TAB)?;
        self.commit("the next Alt+Tab works", "green");
        Ok(())
    }

    /// Where Windows' own Alt+Tab has to open.
    fn stock(&mut self) -> Outcome {
        self.arrange()?;
        self.windows.tell("fullscreen red")?;
        wait(400);
        self.windows_own("with a fullscreen window in front")?;
        self.windows.tell("restore red")?;
        wait(300);

        self.arrange()?;
        self.app.tell("hang 9000")?;
        // Windows says after five seconds that a window hangs.
        wait(6000);
        self.windows_own("while the program hangs")?;
        self.app.wait_for("awake", 6000)?;
        self.arrange()?;
        self.open()?;
        self.commit("ours again afterwards", "green");
        Ok(())
    }

    /// Holds Alt+Tab until Windows' own is there, and cancels it.
    fn windows_own(&mut self, when: &str) -> Outcome {
        self.down(ALT)?;
        self.press(TAB)?;
        let there = until(1500, || class_of(in_front()) == "XamlExplorerHostIslandWindow");
        let ours = self.panel().is_some();
        key(ESC, true);
        key(ESC, false);
        wait(200);
        self.up(ALT);
        self.check(&format!("Windows' own {when}"), there && !ours);
        let back = until(1000, || pid_of(in_front()) == self.windows.pid());
        if back { Ok(()) } else { Err("Windows' own did not go away".into()) }
    }

    fn many(&mut self) -> Outcome {
        self.arrange()?;
        self.windows.tell("many 36")?;
        self.windows.wait_for("many", 3000)?;
        self.arrange()?;
        wait(300);
        let began = Instant::now();
        self.open()?;
        println!("       40 windows: panel after {} ms, 150 of them on purpose", began.elapsed().as_millis());
        wait(400);
        save_picture(self.panel().ok_or("no panel")?, "switcher-live-many")?;
        println!("       open with 40 windows: {}", usage(&self.app));
        self.commit("with 40 windows", "green");
        self.windows.tell("few")?;
        self.windows.wait_for("few", 3000)
    }

    fn rounds(&mut self) -> Outcome {
        self.arrange()?;
        let mut times = Vec::new();
        for round in 1..=ROUNDS {
            self.down(ALT)?;
            let began = Instant::now();
            self.press(TAB)?;
            if !until(1000, || self.panel().is_some()) {
                let front = class_of(in_front());
                let (alt, people) = (is_down(ALT), people());
                return Err(format!("no panel in round {round}: front {front}, Alt {alt}, {people} other events"));
            }
            times.push(began.elapsed().as_millis());
            wait(40);
            if round == 1 || round.is_multiple_of(10) {
                println!("       open, round {round}: {}", usage(&self.app));
            }
            self.press(ESC)?;
            self.up(ALT);
            until(500, || self.panel().is_none());
        }
        times.sort_unstable();
        println!("       panel after {:?} ms (median), {:?} at worst", times.get(ROUNDS / 2), times.last());
        wait(500);
        println!("       closed: {}", usage(&self.app));
        self.commit("after all rounds", "red");
        Ok(())
    }
}

fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn until(ms: u64, done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while !done() {
        if Instant::now() > end {
            return false;
        }
        wait(2);
    }
    true
}
