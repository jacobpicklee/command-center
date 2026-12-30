# Creating modules

A module is a crate with one function, `load`. It gets a `Ctx`, returns a `Box<dyn Module>`, and receives events until
it is dropped. This page builds one from nothing: **Space**, a small pill in the corner of the main monitor with the
free space of the first drive. A click reads it again.

Copy it, then change it. The finished crate has five files:

```
crates/cc-space/
  Cargo.toml
  src/lib.rs           state and events
  src/view.rs          what it looks like
  examples/shots.rs    pictures of every state
  examples/live.rs     runs only this module
```

## 1. The crate

Everything in `crates/` belongs to the workspace by itself. `crates/cc-space/Cargo.toml`:

```toml
[package]
name = "cc-space"
version.workspace = true
edition.workspace = true
license.workspace = true

[lints]
workspace = true

[dependencies]
cc-core.workspace = true
cc-sys.workspace = true

[dev-dependencies]
windows = { workspace = true, features = ["Win32_System_Com"] }
```

A module may use `cc-core` and the service crates (`cc-apps`, `cc-sys`, `cc-tray`, `cc-notify`, `cc-wins`,
`cc-soloist`, `cc-spotify`, `cc-play`, `cc-discord`, `cc-emerald`, `cc-shell`), but no other module.

## 2. What it looks like

`View` holds plain data, and `paint` turns it into pixels. Nothing here knows about windows or events, so the same
function draws the real thing and the test pictures. `crates/cc-space/src/view.rs`:

```rust
//! What the pill looks like. Plain data in, pixels out.

use cc_core::{Canvas, Id, Style, theme};

pub const WIDTH: f32 = 150.0;
pub const HEIGHT: f32 = 32.0;
pub const PILL: Id = 1;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// Free bytes on the system drive. `None` until it has been read.
    pub free: Option<u64>,
}

pub fn paint(view: &View, c: &Canvas) {
    let mut r = c.bounds();
    c.fill(r, theme::RADIUS, if c.is_hover(PILL) { theme::SURFACE0 } else { theme::BASE });
    c.hit(PILL, r);
    c.glyph('\u{f02ca}', r.take_left(36.0), 16.0, theme::ACCENT);
    c.text(&label(view.free), r, Style::new(13.0, theme::TEXT));
}

fn label(free: Option<u64>) -> String {
    match free {
        Some(bytes) => format!("{} GB free", bytes / (1 << 30)),
        None => "…".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(label(None), "…");
        assert_eq!(label(Some(5 << 30)), "5 GB free");
    }
}
```

`c.hit(ID, rect)` is what makes an area clickable. The numbers are your own and have to be unique only within one
surface.

## 3. State and events

`crates/cc-space/src/lib.rs`:

```rust
//! A pill in the corner of the main monitor with the free space of the first drive. A click reads it again.

#[doc(hidden)]
pub mod view;

use cc_core::{Ctx, Event, Input, Kind, Module, PxRect, Result, Surface, System, primary};
use view::{HEIGHT, View, WIDTH, paint};

/// Everything that reaches the module from other threads.
enum Msg {
    Free(Option<u64>),
}

struct Space {
    ctx: Ctx,
    view: View,
    pill: Option<Surface>,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let mut space = Space { ctx: ctx.clone(), view: View::default(), pill: None };
    space.place()?;
    space.read();
    Ok(Box::new(space))
}

impl Module for Space {
    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) => {
                if let Ok(m) = m.downcast::<Msg>() {
                    let Msg::Free(free) = *m;
                    self.view.free = free;
                    self.draw();
                }
            }
            Event::Surface(_, Input::Hover(_)) => self.draw(),
            Event::Surface(_, Input::Click { id: view::PILL, .. }) => self.read(),
            Event::System(System::DisplayChanged) => {
                if let Err(e) = self.place() {
                    self.ctx.fail(&format!("no window: {e}"));
                }
            }
            _ => {}
        }
    }
}

impl Space {
    /// Opens the window, or opens it again where it belongs now.
    fn place(&mut self) -> Result<()> {
        self.pill = None;
        let Some(monitor) = primary() else { return Ok(()) };
        let px = |logical: f32| (logical * monitor.scale).round() as i32;
        let (w, h, gap) = (px(WIDTH), px(HEIGHT), px(12.0));
        let rect = PxRect::new(monitor.work.x + gap, monitor.work.bottom() - h - gap, w, h);
        self.pill = Some(self.ctx.surface(Kind::Bar, rect, &monitor)?);
        self.draw();
        Ok(())
    }

    /// On a worker, because a sleeping disk takes seconds to answer.
    fn read(&self) {
        self.ctx.worker(|| Msg::Free(cc_sys::disks::list().first().map(|d| d.free)));
    }

    fn draw(&mut self) {
        if let Some(pill) = &mut self.pill {
            pill.draw(|c| paint(&self.view, c));
        }
    }
}
```

The pattern to keep:

1. Something happens and arrives in `event`.
2. The state changes.
3. `draw` runs, because nothing redraws by itself.

There is no code for unloading. Dropping `Space` drops its `Surface`, which closes the window. The same goes for
services: keep them in a field, and dropping the module stops them.

## 4. Look at it

`crates/cc-space/examples/shots.rs`:

```rust
//! Pictures of every state in `target/shots/space-*.png`: `cargo run -p cc-space --example shots`

use cc_core::{Id, Result, shot};
use cc_space::view::{HEIGHT, PILL, View, WIDTH, paint};
use std::path::Path;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    picture("loading", None, None)?;
    picture("normal", Some(512 << 30), None)?;
    picture("hover", Some(512 << 30), Some(PILL))?;
    picture("huge", Some(123_456 << 30), None)
}

fn picture(name: &str, free: Option<u64>, hover: Option<Id>) -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("space-{name}.png"));
    shot::png(&path, WIDTH, HEIGHT, hover, shot::DESKTOP, |c| paint(&View { free }, c))
}
```

```powershell
cargo run -p cc-space --example shots
```

Open the pictures in `target\shots` and fix what looks off before going further.

## 5. Run it alone

`crates/cc-space/examples/live.rs`:

```rust
//! Runs only this module for ten seconds: `cargo run -p cc-space --example live`

use cc_core::{App, Ctx, Event, Module, ModuleDef, Part, Result};
use std::time::Duration;

static MODULES: &[ModuleDef] = &[
    ModuleDef {
        id: "space",
        name: "Space",
        about: "",
        listed: true,
        parts: &[Part { name: "space", load: cc_space::load }],
    },
    ModuleDef { id: "end", name: "", about: "", listed: false, parts: &[Part { name: "end", load: End::load }] },
];

/// Ends the program when its time is up.
struct End(Ctx);

impl End {
    fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
        ctx.once(1, Duration::from_secs(10));
        Ok(Box::new(End(ctx.clone())))
    }
}

impl Module for End {
    fn event(&mut self, event: Event) {
        if let Event::Timer(_) = event {
            self.0.quit();
        }
    }
}

fn main() -> Result<()> {
    // A config of its own, with shortcuts the installed copy does not hold.
    let path = std::env::temp_dir().join("cc-space-live.toml");
    std::fs::write(&path, "[hotkeys]\noverlay = \"Ctrl+Alt+Shift+F23\"\nlauncher = \"Ctrl+Alt+Shift+F24\"\n")?;
    App::with_config(MODULES, |_| {}, path.clone())?.run();
    Ok(std::fs::remove_file(path)?)
}
```

```powershell
cargo run -p cc-space --example live
```

This one is harmless while the installed program runs. A module that claims keys, the tray or the taskbar is not: see
[Testing](testing.md#live-runs).

## 6. Add it to the program

Four small changes. The `id` has to be the same everywhere.

`Cargo.toml` in the root, under `[workspace.dependencies]`:

```toml
cc-space = { path = "crates/cc-space" }
```

`crates/command-center/Cargo.toml`, under `[dependencies]`:

```toml
cc-space.workspace = true
```

`crates/cc-core/src/config.rs`, so that the choice in the overlay is remembered:

```rust
pub struct Modules {
    // ...
    pub space: bool,
}

// In Default: whether it is on for somebody who has never chosen.
Modules { bars: true, /* ... */ clipboard: true, switcher: true, space: true }

// In get:
"space" => self.space,

// In set:
"space" => self.space = on,
```

`crates/command-center/src/main.rs`, in `MODULES`. The overlay lists modules in this order:

```rust
ModuleDef {
    id: "space",
    name: "Space",
    about: "free space of the first drive",
    listed: true,
    parts: &[Part { name: "space", load: cc_space::load }],
},
```

That is all: the overlay now has a switch for it. Run the [checks](development.md#build), add the module to the tables
in the README, in AGENTS.md and in [Architecture](architecture.md), and try it with `tools\install.ps1`.

## The API in short

The signatures are in `crates/cc-core/src`, with a comment on everything that needs one. `cargo doc -p cc-core --open`
shows them as pages.

### Events

| Event | When |
|---|---|
| `Event::Surface(id, input)` | Pointer, keys or text on one of your surfaces |
| `Event::Message(m)` | Something you sent yourself, from a worker or a service. `downcast` it to your type |
| `Event::Timer(id)` | From `ctx.timer` or `ctx.once` |
| `Event::System(System::DisplayChanged)` | Monitors changed. Open your surfaces again |
| `Event::System(System::WorkAreaChanged)` | A bar reserved space or gave it back. Comes several times in a row |
| `Event::System(System::ConfigChanged)` | Read `ctx.config()` again if you use it |
| `Event::System(System::Resumed)` | The PC woke up. Timers may have been late |
| `Event::System(System::TimeChanged)` | The clock or time zone was set |
| `Event::System(System::ExplorerRestarted)` | The taskbar is a new one. Surfaces with `reserve` take care of themselves |
| `Event::System(System::ModulesChanged)` | A module was loaded, unloaded or failed |
| `Event::System(System::Unread(n))` | The number of notifications |
| `Event::System(System::Playing(p))` | What is playing: title, artist, cover. `None` if nothing is |
| `Event::Page(id, input)` | One of your pages in the overlay was opened, closed or used |
| `Event::Widget(id, input)` | One of your widgets is on the desktop, is hidden, or was used |

Inputs are `Hover`, `Down`, `Click`, `Drag`, `Dropped`, `Wheel`, `Key`, `Char`, `Blur` and `Covered`. Positions are logical pixels from the
top left of the surface. After `surface.follow_pointer()` there are also `Move` and `Up`, for dragging over the whole
surface, and no `Hover`, `Click` or `Drag`. After
`surface.await_pointer()` a resting mouse points at nothing until it moves, for surfaces that open below it by
themselves.

### Ctx

| Call | What it does |
|---|---|
| `surface(kind, rect, &monitor)` | Opens a window, hidden until its first `draw` |
| `worker(\|\| Msg::..)` | Runs slow work on another thread and sends you the result |
| `poster().callback(Msg::Audio)` | What a service's `start` wants: turns its news into your messages |
| `timer(id, every)`, `once(id, after)`, `cancel(id)` | Timers, stopped for you on unload |
| `config()`, `update_config(\|c\| ..)` | Reads the config, or changes and saves it. Do not hold on to the first while calling the second |
| `act(action)` | Asks whichever module provides it, such as `Action::Notifications` |
| `broadcast(system)` | Tells every module |
| `show_page(page)`, `hide_page(id)` | Adds, replaces or removes a page in the overlay |
| `show_widget(widget)` | Offers a widget for the desktop, or replaces it |
| `fail(why)` | Gives up: unloads this module and shows the reason in the overlay |

### Surfaces

`Kind::Bar` never takes the keyboard. `bar.reserve(Edge::Top)` keeps other windows out of its space and puts it behind
fullscreen programs; without that, it stays on top of everything.

`draw(|c| ..)` paints everything. `draw_pixels(changed, |bytes| ..)` hands you the window's memory instead, for a
picture that is ready.

`Kind::Panel` takes the keyboard when it is first drawn, and gets `Input::Blur` when the user clicks elsewhere. Close
it by dropping the `Surface`. Windows then gives the keyboard back to the program that had it.

`Kind::Desktop` lies behind all other windows and never takes the keyboard. It is what `cc-widgets` puts widgets on. A
module offers a widget instead of opening one itself.

Build the rectangle in physical pixels: logical size times `monitor.scale`. `popup_rect` places a popup next to
something and keeps it on the monitor. `monitors()`, `primary()` and `at_cursor()` find one.

### Ready-made parts

`Canvas` has `text`, `paragraph`, `glyph`, `bitmap`, `fill`, `outline`, `button`, `switch`, `slider`, `panel`,
`clipped`, `push`, `link`, `tabs`, `progress` and `entry`. `cargo run -p cc-core --example gallery --
target\shots\gallery.png` draws most of them. `Menu`, `Tip` and `TextField` are there for context menus, tooltips and
typing. `TextField::secret()` is for passwords. Look up icon codes on the
[Nerd Fonts](https://www.nerdfonts.com/cheat-sheet) site, and check in a picture that the icon exists.

## Recipes

**A panel that opens and closes.** Keep it in an `Option<Surface>`. Closing also has to let go of everything that was
only needed while it was open.

```rust
fn toggle(&mut self) {
    if self.panel.take().is_some() {
        return;
    }
    // Open a `Kind::Panel` surface, keep it in `self.panel`, and draw it.
}

// In `event`:
Event::Surface(_, Input::Blur | Input::Key { vk: 0x1B, .. }) => self.panel = None, // 0x1B is Esc
Event::System(System::DisplayChanged) => self.panel = None,
```

The overlay, in `crates/command-center/src/overlay.rs`, is a complete one in a single file.

**A page in the overlay.** Good for anything too big for a panel, and for settings. Draw inside `Page::AREA`, and show
the page again after every change:

```rust
fn show(&self) {
    let view = self.view.clone();
    self.ctx.show_page(Page {
        id: "space",
        section: Section::Program,
        title: "Space".into(),
        icon: PageIcon::Glyph('\u{f02ca}'),
        mark: None,
        keeps_esc: false,
        paint: Rc::new(move |c| page::paint(&view, c)),
    });
}

// In `event`:
Event::Page("space", PageInput::Opened) => self.read(),
Event::Page("space", PageInput::Input(Input::Click { id: page::AGAIN, .. })) => self.read(),
Event::Page("space", PageInput::Closed) => self.forget(),
```

Call `show` in `load` too, or the page is not listed. The overlay redraws hover by itself. On `Closed`, let go of
bitmaps and of everything else that only the page needed. `ctx.act(Action::Page("space"))` opens the overlay there.

**A widget on the desktop.** For what people want to see or use without opening anything. Offer it in `load`, and again
after every change. The frame, moving and the switch in the overlay come with it:

```rust
fn show_widget(&mut self) {
    let view = self.view.clone();
    self.ctx.show_widget(Widget {
        id: "space",
        name: "Space",
        about: "free space of the first drive",
        size: (view::WIDTH, view::HEIGHT),
        paint: Rc::new(move |c| view::paint(&view, c)),
    });
}

// In `event`:
Event::Widget("space", WidgetInput::Shown { .. }) => self.read(),
Event::Widget("space", WidgetInput::Input(Input::Click { id: view::PILL, .. })) => self.read(),
Event::Widget("space", WidgetInput::Hidden) => self.forget(),
```

It is visible most of the day, so be strict. Offer it again only if it looks different. Between `Hidden` and `Shown`,
run no timer for it and keep no bitmap. What is not clickable moves the widget, so leave some room. `Shown` has the scale
of the monitor, for making bitmaps in the right size.

If only a picture in it changes, and many times a second, broadcast `System::WidgetPicture(..)` for that instead. It
costs a tenth, and less if only a part of it `changed`. `cc-games/src/emerald` does it.

**A new game.** Copy `crates/cc-play/src/clash.rs`, describe the game in it, and add it to `GAMES` in `lib.rs`.
Accounts, updating and the pages come with it. Let the game say no more than it has to: what another game could
need too belongs in the shared code. Treat every answer of a server as if it were made to do harm, and never put a
token, a password or a user name into an error or the log.

**State from a service.** Start it in `load` and keep it. Its news arrive as messages.

```rust
enum Msg {
    Audio(audio::State),
}

let audio = Audio::start(ctx.poster().callback(Msg::Audio))?;
```

With `?`, the module does not load without the service. If it can do most of its job anyway, log the error, keep
`None` and leave that item out, like the top bar does.

**Something Windows does too.** Take it over in `load`, so that a failure leaves Windows' own version alone, and let
`Drop` give it back. `keys::claim` and `HiddenTaskbar::hide` in `cc-shell` work like that. The fields of a struct are
dropped from top to bottom: put what must be given back last at the end.

**A new global shortcut.** Add an `Action` and a hotkey id in `cc-core/src/app.rs`, a field in `Hotkeys` in
`cc-core/src/config.rs`, a row in the overlay, and an arm in `stock_windows` in `main.rs`. Answer it in your module's
`action`, and return `true`.

**Several parts.** A module can have more than one `Part`, like Bars with the top bar and the dock. They share one
switch, but if one fails, the other keeps going.

## Before it is done

- Switch it off and on in the overlay many times. Memory and handles have to stay level.
- Leave it idle. CPU time must not grow.
- Let `load` fail on purpose. The reason has to show in the overlay, and Windows has to be normal.
- Look at pictures of the empty, loading, long and full states.
- Try it on a monitor with another scale.
