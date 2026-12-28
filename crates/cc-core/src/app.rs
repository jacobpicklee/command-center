//! The module system and main loop.

use crate::queue::{self, Owner, Queued};
use crate::{
    Canvas, Config, Hotkey, Input, Kind, Monitor, Page, PageInput, PxRect, Surface, SurfaceId, Widget, WidgetInput,
    WidgetPicture,
};
use cc_base::{Callback, Image, log, no_panic};
use std::any::Any;
use std::cell::{Cell, Ref, RefCell};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

/// Something the user asked for that any module may provide. If none does, stock Windows answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Overlay,
    Launcher,
    Start,
    Notifications,
    QuickSettings,
    /// Opens or closes the player.
    Player,
    /// Pauses what is playing, or goes on with it.
    PlayPause,
    /// Skips to the next track.
    NextTrack,
    /// Opens or closes the clipboard history.
    Clipboard,
    /// Takes a screenshot.
    Capture(Capture),
    /// Opens the overlay at the page with this id.
    Page(&'static str),
}

/// What a screenshot shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capture {
    /// Every monitor.
    All,
    /// What the user picks.
    Region,
    /// The active window.
    Window,
}

/// News for every module.
#[derive(Clone, Debug, PartialEq)]
pub enum System {
    /// Monitors were added, removed or resized: rebuild your surfaces.
    DisplayChanged,
    /// A bar has reserved space on a monitor, or gave it back. Comes several times in a row.
    WorkAreaChanged,
    ExplorerRestarted,
    /// The PC woke up; timers may have been late.
    Resumed,
    /// The clock or the time zone was set.
    TimeChanged,
    ConfigChanged,
    /// A module was loaded, unloaded or failed.
    ModulesChanged,
    /// How many notifications are waiting, or `None` when nobody is counting.
    Unread(Option<u32>),
    /// What is playing, or `None` when nothing is.
    Playing(Option<Playing>),
    /// A page was shown, changed or hidden.
    PagesChanged,
    /// A widget was shown or changed.
    WidgetsChanged,
    /// For `cc-widgets`: only this part of a widget is different.
    WidgetPicture(WidgetPicture),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    /// Never empty.
    pub title: String,
    pub artist: String,
    /// False while paused.
    pub playing: bool,
    /// Square, 64 px.
    pub cover: Option<Arc<Image>>,
}

pub enum Event {
    Surface(SurfaceId, Input),
    /// Sent through this module's own [`Poster`]. `downcast` it to your message type.
    Message(Box<dyn Any + Send>),
    Timer(u32),
    System(System),
    /// Something happened to this module's page with this id.
    Page(&'static str, PageInput),
    /// Something happened to this module's widget with this id.
    Widget(&'static str, WidgetInput),
}

/// One part of the program. Dropping it unloads it, so `Drop` must undo everything it did to Windows.
/// A panic in any method drops the module and marks it failed; the rest of the program goes on.
pub trait Module {
    fn event(&mut self, event: Event);
    /// Returns true if this module did it.
    fn action(&mut self, _action: Action) -> bool {
        false
    }
}

pub struct Part {
    pub name: &'static str,
    pub load: fn(&Ctx) -> Result<Box<dyn Module>>,
}

/// What the overlay lists. Parts load in order and fail one by one.
pub struct ModuleDef {
    /// Matches a field of `config::Modules`.
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub parts: &'static [Part],
    /// False for the overlay itself, which cannot be turned off.
    pub listed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    On,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct ModuleInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub state: State,
}

struct Slot {
    def: usize,
    part: &'static Part,
    owner: Owner,
    state: State,
    module: Option<Box<dyn Module>>,
}

struct Runtime {
    main: HWND,
    defs: &'static [ModuleDef],
    slots: RefCell<Vec<Slot>>,
    config: RefCell<Config>,
    config_path: PathBuf,
    mailbox: Arc<Mailbox>,
    timers: RefCell<HashMap<usize, Timer>>,
    next: Cell<u32>,
    fallback: fn(Action),
    hotkey_errors: RefCell<Vec<String>>,
    hotkeys_paused: Cell<bool>,
    wanted: RefCell<Vec<Wanted>>,
    pages: RefCell<Vec<(Owner, Page)>>,
    widgets: RefCell<Vec<(Owner, Widget)>>,
}

/// Requests a module made while it was running, handled once it returns.
enum Wanted {
    Action(Action),
    Broadcast(System),
    Module(String, bool),
    Fail(Owner, String),
    Page(&'static str, PageInput),
    Widget(&'static str, WidgetInput),
    Quit,
}

struct Timer {
    owner: Owner,
    id: u32,
    once: bool,
}

struct Mailbox {
    main: isize,
    items: Mutex<Vec<(Owner, Box<dyn Any + Send>)>>,
}

impl Mailbox {
    fn items(&self) -> std::sync::MutexGuard<'_, Vec<(Owner, Box<dyn Any + Send>)>> {
        self.items.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Sends messages to one module from any thread. Messages to an unloaded module vanish.
#[derive(Clone)]
pub struct Poster {
    owner: Owner,
    mailbox: Arc<Mailbox>,
}

impl Poster {
    pub fn send<M: Send + 'static>(&self, message: M) {
        let first = {
            let mut items = self.mailbox.items();
            items.push((self.owner, Box::new(message)));
            items.len() == 1
        };
        if first {
            let main = HWND(self.mailbox.main as *mut _);
            let _ = unsafe { PostMessageW(Some(main), WM_WAKE, WPARAM(0), LPARAM(0)) };
        }
    }

    /// For a service's `start`: `poster.callback(Msg::Audio)` turns every state into your message.
    pub fn callback<T: 'static, M: Send + 'static>(
        &self,
        wrap: impl Fn(T) -> M + Send + Sync + 'static,
    ) -> Callback<T> {
        let poster = self.clone();
        Arc::new(move |value| poster.send(wrap(value)))
    }
}

/// A module's access to the rest of the program. Clone it into the module at load.
#[derive(Clone)]
pub struct Ctx {
    runtime: Rc<Runtime>,
    owner: Owner,
}

impl Ctx {
    pub fn poster(&self) -> Poster {
        Poster { owner: self.owner, mailbox: self.runtime.mailbox.clone() }
    }

    /// A hidden window that appears at its first `draw`. `rect` is in physical pixels.
    pub fn surface(&self, kind: Kind, rect: PxRect, monitor: &Monitor) -> Result<Surface> {
        Surface::new(self.owner, self.runtime.number(), kind, rect, monitor.scale)
    }

    /// Calls `Event::Timer(id)` every `every`, replacing a timer with the same id.
    pub fn timer(&self, id: u32, every: Duration) {
        self.runtime.start_timer(self.owner, id, every, false);
    }
    /// Calls `Event::Timer(id)` once.
    pub fn once(&self, id: u32, after: Duration) {
        self.runtime.start_timer(self.owner, id, after, true);
    }
    pub fn cancel(&self, id: u32) {
        self.runtime.stop_timers(|t| t.owner == self.owner && t.id == id);
    }

    /// Runs `job` on a short-lived thread with COM ready, and sends what it returns to this module.
    pub fn worker<M: Send + 'static>(&self, job: impl FnOnce() -> M + Send + 'static) {
        let poster = self.poster();
        let spawned = std::thread::Builder::new().name("worker".into()).stack_size(512 * 1024).spawn(move || {
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            match catch_unwind(AssertUnwindSafe(job)) {
                Ok(message) => poster.send(message),
                Err(_) => log!("worker panicked"),
            }
            if com.is_ok() {
                unsafe { CoUninitialize() };
            }
        });
        if let Err(e) = spawned {
            log!("no worker thread: {e}");
        }
    }

    /// Asks whichever module provides `action`, after the current event is finished.
    pub fn act(&self, action: Action) {
        self.runtime.want(Wanted::Action(action));
    }
    pub fn broadcast(&self, news: System) {
        self.runtime.want(Wanted::Broadcast(news));
    }
    /// Unloads the calling module after the current event, as if it had crashed. The overlay shows `why`.
    pub fn fail(&self, why: &str) {
        self.runtime.want(Wanted::Fail(self.owner, why.to_string()));
    }
    pub fn quit(&self) {
        self.runtime.want(Wanted::Quit);
    }

    /// Adds a page to the overlay, or replaces the one with the same id. It goes when the module is unloaded.
    /// It may be painted before it hears `Opened`.
    pub fn show_page(&self, page: Page) {
        {
            let mut pages = self.runtime.pages.borrow_mut();
            match pages.iter_mut().find(|(_, p)| p.id == page.id) {
                Some(old) => *old = (self.owner, page),
                None => pages.push((self.owner, page)),
            }
        }
        self.broadcast(System::PagesChanged);
    }
    /// Takes a page out of the overlay. If it was open, it does not hear `Closed` any more.
    pub fn hide_page(&self, id: &str) {
        self.runtime.pages.borrow_mut().retain(|(_, p)| p.id != id);
        self.broadcast(System::PagesChanged);
    }
    /// For the overlay: every page, in the order they were first shown.
    pub fn pages(&self) -> Vec<Page> {
        self.runtime.pages.borrow().iter().map(|(_, p)| p.clone()).collect()
    }
    /// For the overlay: tells the module behind a page what happened on it.
    pub fn page_input(&self, id: &'static str, input: PageInput) {
        self.runtime.want(Wanted::Page(id, input));
    }
    /// For the overlay: draws a page. If that panics, the module behind the page is dropped and not the overlay.
    pub fn paint_page(&self, page: &Page, c: &Canvas) {
        let owner = self.runtime.page_owner(page.id);
        self.paint_for(owner, || c.clipped(Page::AREA, |c| (page.paint)(c)));
    }
    /// Draws something that belongs to `owner`, and fails that module if it panics.
    fn paint_for(&self, owner: Option<Owner>, paint: impl FnOnce()) {
        if let Err(panic) = catch_unwind(AssertUnwindSafe(paint)) {
            self.runtime.want(Wanted::Fail(owner.unwrap_or_default(), panic_text(&*panic)));
        }
    }

    /// Offers a widget for the desktop, or replaces the one with the same id. It goes when the module is unloaded.
    /// It may be painted before it hears `Shown`.
    pub fn show_widget(&self, widget: Widget) {
        {
            let mut widgets = self.runtime.widgets.borrow_mut();
            match widgets.iter_mut().find(|(_, w)| w.id == widget.id) {
                Some(old) => *old = (self.owner, widget),
                None => widgets.push((self.owner, widget)),
            }
        }
        self.broadcast(System::WidgetsChanged);
    }
    /// For `cc-widgets`: every widget there is, also those that are turned off.
    pub fn widgets(&self) -> Vec<Widget> {
        self.runtime.widgets.borrow().iter().map(|(_, w)| w.clone()).collect()
    }
    /// For `cc-widgets`: tells the module behind a widget what happened to it.
    pub fn widget_input(&self, id: &'static str, input: WidgetInput) {
        self.runtime.want(Wanted::Widget(id, input));
    }
    /// For `cc-widgets`: draws the inside. If that panics, the module behind the widget is dropped and no other.
    pub fn paint_widget(&self, widget: &Widget, c: &Canvas) {
        let owner = self.runtime.widget_owner(widget.id);
        self.paint_for(owner, || c.clipped(c.bounds(), |c| (widget.paint)(c)));
    }

    /// Do not keep the borrow while calling `update_config`.
    pub fn config(&self) -> Ref<'_, Config> {
        self.runtime.config.borrow()
    }
    /// Changes and saves the config. Every module then gets `System::ConfigChanged`.
    pub fn update_config(&self, change: impl FnOnce(&mut Config)) {
        let before = self.runtime.config.borrow().clone();
        change(&mut self.runtime.config.borrow_mut());
        let after = self.runtime.config.borrow().clone();
        if after != before {
            after.save(&self.runtime.config_path);
            self.broadcast(System::ConfigChanged);
        }
    }

    pub fn modules(&self) -> Vec<ModuleInfo> {
        let rt = &self.runtime;
        let listed = rt.defs.iter().enumerate().filter(|(_, d)| d.listed);
        listed.map(|(i, d)| ModuleInfo { id: d.id, name: d.name, about: d.about, state: rt.state_of(i) }).collect()
    }
    /// Loads or unloads a module and remembers the choice. Turning on a failed module tries again.
    pub fn set_module(&self, id: &str, on: bool) {
        self.runtime.want(Wanted::Module(id.to_string(), on));
    }

    /// Shortcuts another program already holds, as sentences to show.
    pub fn hotkey_errors(&self) -> Vec<String> {
        self.runtime.hotkey_errors.borrow().clone()
    }
    /// Turns our global shortcuts off while the overlay records a new one.
    pub fn pause_hotkeys(&self, paused: bool) {
        if self.runtime.hotkeys_paused.replace(paused) != paused {
            self.runtime.apply_hotkeys();
        }
    }
    /// The program's hidden main window.
    pub fn main_window(&self) -> HWND {
        self.runtime.main
    }
}

pub struct App {
    runtime: Rc<Runtime>,
}

const WM_WAKE: u32 = WM_APP;
const HOTKEY_OVERLAY: i32 = 1;
const HOTKEY_LAUNCHER: i32 = 2;
/// The ids from here on belong to [`CAPTURES`].
const HOTKEY_CAPTURE: i32 = 3;
/// PrtSc alone, with Ctrl and with Alt.
const CAPTURES: [(Hotkey, Capture); 3] = {
    const fn key(ctrl: bool, alt: bool) -> Hotkey {
        Hotkey { ctrl, alt, shift: false, win: false, vk: 0x2C }
    }
    [(key(false, false), Capture::All), (key(true, false), Capture::Region), (key(false, true), Capture::Window)]
};

fn hotkey_action(id: i32) -> Option<Action> {
    match id {
        HOTKEY_OVERLAY => Some(Action::Overlay),
        HOTKEY_LAUNCHER => Some(Action::Launcher),
        _ => CAPTURES.get(usize::try_from(id - HOTKEY_CAPTURE).ok()?).map(|(_, what)| Action::Capture(*what)),
    }
}

thread_local! {
    /// For the main window's procedure.
    static RUNTIME: RefCell<Weak<Runtime>> = const { RefCell::new(Weak::new()) };
}

/// Explorer broadcasts this when its taskbar is (re)created.
pub(crate) fn taskbar_created() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

impl App {
    /// `fallback` triggers what stock Windows does for an action no module handled.
    pub fn new(defs: &'static [ModuleDef], fallback: fn(Action)) -> Result<App> {
        Self::with_config(defs, fallback, cc_base::config_dir().join("config.toml"))
    }

    /// For examples and tests that must not touch the real config.
    pub fn with_config(defs: &'static [ModuleDef], fallback: fn(Action), config_path: PathBuf) -> Result<App> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        // For `Ctx::worker`, whose threads come and go.
        cc_base::keep_mta();
        let main = create_main_window()?;
        let mailbox = Arc::new(Mailbox { main: main.0 as isize, items: Mutex::default() });
        let slots = defs.iter().enumerate().flat_map(|(def, d)| {
            d.parts.iter().map(move |part| Slot { def, part, owner: 0, state: State::Off, module: None })
        });
        let runtime = Rc::new(Runtime {
            main,
            defs,
            slots: RefCell::new(slots.collect()),
            config: RefCell::new(Config::load(&config_path)),
            config_path,
            mailbox,
            timers: RefCell::default(),
            next: Cell::new(1),
            fallback,
            hotkey_errors: RefCell::default(),
            hotkeys_paused: Cell::new(false),
            wanted: RefCell::default(),
            pages: RefCell::default(),
            widgets: RefCell::default(),
        });
        RUNTIME.set(Rc::downgrade(&runtime));
        Ok(App { runtime })
    }

    /// Access for the program itself, outside any module.
    pub fn ctx(&self) -> Ctx {
        Ctx { runtime: self.runtime.clone(), owner: 0 }
    }

    /// Loads the enabled modules and runs until `Ctx::quit`, logoff or shutdown. Unloads everything
    /// before it returns.
    pub fn run(self) {
        let rt = &self.runtime;
        for def in 0..rt.defs.len() {
            if !rt.defs[def].listed || rt.config.borrow().modules.get(rt.defs[def].id) {
                rt.load(def);
            }
        }
        rt.apply_hotkeys();
        let mut msg = MSG::default();
        while rt.drain() && unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        rt.shut_down();
        let _ = unsafe { DestroyWindow(rt.main) };
    }
}

impl Runtime {
    fn number(&self) -> u32 {
        let n = self.next.get();
        self.next.set(n + 1);
        n
    }

    fn want(&self, request: Wanted) {
        self.wanted.borrow_mut().push(request);
        // In case this was not called from inside an event.
        let _ = unsafe { PostMessageW(Some(self.main), WM_WAKE, WPARAM(0), LPARAM(0)) };
    }

    /// Handles everything that is waiting. False means quit.
    fn drain(self: &Rc<Self>) -> bool {
        while let Some(item) = queue::pop() {
            match item {
                Queued::Surface(owner, id, input) => self.send(owner, Event::Surface(id, input)),
                Queued::Message(owner, message) => self.send(owner, Event::Message(message)),
                Queued::Timer(key) => self.timer_fired(key),
                Queued::Hotkey(id) => {
                    if let Some(action) = hotkey_action(id) {
                        self.act(action);
                    }
                }
                Queued::DisplayChanged => self.broadcast(System::DisplayChanged),
                Queued::WorkAreaChanged => self.broadcast(System::WorkAreaChanged),
                Queued::ExplorerRestarted => self.broadcast(System::ExplorerRestarted),
                Queued::Resumed => self.broadcast(System::Resumed),
                Queued::TimeChanged => self.broadcast(System::TimeChanged),
                Queued::Quit => return false,
            }
            if !self.settle() {
                return false;
            }
        }
        self.settle()
    }

    /// Carries out what modules asked for. Bounded, so two modules answering each other cannot hang us.
    fn settle(self: &Rc<Self>) -> bool {
        for _ in 0..100 {
            let requests = std::mem::take(&mut *self.wanted.borrow_mut());
            if requests.is_empty() {
                return true;
            }
            for request in requests {
                match request {
                    Wanted::Action(action) => self.act(action),
                    Wanted::Broadcast(news) => {
                        if news == System::ConfigChanged {
                            self.apply_hotkeys();
                        }
                        self.broadcast(news);
                    }
                    Wanted::Module(id, on) => self.set_module(&id, on),
                    Wanted::Fail(owner, why) => {
                        if let Some(slot) = self.slot_of(owner) {
                            self.failed(slot, &why);
                        }
                    }
                    Wanted::Page(id, input) => {
                        if let Some(owner) = self.page_owner(id) {
                            self.send(owner, Event::Page(id, input));
                        }
                    }
                    Wanted::Widget(id, input) => {
                        if let Some(owner) = self.widget_owner(id) {
                            self.send(owner, Event::Widget(id, input));
                        }
                    }
                    Wanted::Quit => return false,
                }
            }
        }
        log!("modules keep answering each other; dropped the rest");
        self.wanted.borrow_mut().clear();
        true
    }

    /// Unloads everything in reverse order. Safe to call twice.
    fn shut_down(&self) {
        for def in (0..self.defs.len()).rev() {
            self.unload(def);
        }
        self.stop_timers(|_| true);
        for id in HOTKEY_OVERLAY..HOTKEY_CAPTURE + CAPTURES.len() as i32 {
            let _ = unsafe { UnregisterHotKey(Some(self.main), id) };
        }
    }

    fn set_module(self: &Rc<Self>, id: &str, on: bool) {
        let Some(def) = self.defs.iter().position(|d| d.id == id && d.listed) else { return };
        self.unload(def);
        if on {
            self.load(def);
        }
        self.config.borrow_mut().modules.set(id, on);
        self.config.borrow().save(&self.config_path);
        self.apply_hotkeys();
        self.broadcast(System::ModulesChanged);
    }

    fn slots_of(&self, def: usize) -> Vec<usize> {
        let slots = self.slots.borrow();
        (0..slots.len()).filter(|&i| slots[i].def == def).collect()
    }

    fn state_of(&self, def: usize) -> State {
        let slots = self.slots.borrow();
        let mut states = slots.iter().filter(|s| s.def == def).map(|s| &s.state);
        let failed = states.clone().find(|s| matches!(s, State::Failed(_)));
        failed.or(states.next()).cloned().unwrap_or(State::Off)
    }

    fn load(self: &Rc<Self>, def: usize) {
        for i in self.slots_of(def) {
            let owner = self.number();
            let part = self.slots.borrow()[i].part;
            self.slots.borrow_mut()[i].owner = owner;
            let ctx = Ctx { runtime: self.clone(), owner };
            let (state, module) = match catch_unwind(AssertUnwindSafe(|| (part.load)(&ctx))) {
                Ok(Ok(module)) => (State::On, Some(module)),
                Ok(Err(e)) => (State::Failed(format!("{}: {}", part.name, e.message())), None),
                Err(panic) => (State::Failed(format!("{}: {}", part.name, panic_text(&*panic))), None),
            };
            if let State::Failed(why) = &state {
                log!("load failed, {why}");
                self.forget(owner);
            }
            let mut slots = self.slots.borrow_mut();
            slots[i].state = state;
            slots[i].module = module;
        }
    }

    fn unload(&self, def: usize) {
        for i in self.slots_of(def).into_iter().rev() {
            self.take_out(i, State::Off);
        }
    }

    fn take_out(&self, slot: usize, state: State) {
        let (module, owner) = {
            let mut slots = self.slots.borrow_mut();
            slots[slot].state = state;
            (slots[slot].module.take(), std::mem::take(&mut slots[slot].owner))
        };
        self.forget(owner);
        no_panic((), || drop(module));
    }

    /// Stops and removes what the runtime keeps for a module part.
    fn forget(&self, owner: Owner) {
        self.stop_timers(|t| t.owner == owner);
        self.pages.borrow_mut().retain(|(o, _)| *o != owner);
        self.widgets.borrow_mut().retain(|(o, _)| *o != owner);
    }

    fn widget_owner(&self, id: &str) -> Option<Owner> {
        self.widgets.borrow().iter().find(|(_, w)| w.id == id).map(|(owner, _)| *owner)
    }

    fn page_owner(&self, id: &str) -> Option<Owner> {
        self.pages.borrow().iter().find(|(_, p)| p.id == id).map(|(owner, _)| *owner)
    }

    /// Runs `f` on a module. The module is taken out of its slot meanwhile, so nothing stays borrowed.
    fn with<T>(&self, slot: usize, default: T, f: impl FnOnce(&mut dyn Module) -> T) -> T {
        let Some(mut module) = self.slots.borrow_mut()[slot].module.take() else { return default };
        match catch_unwind(AssertUnwindSafe(|| f(&mut *module))) {
            Ok(value) => {
                self.slots.borrow_mut()[slot].module = Some(module);
                value
            }
            Err(panic) => {
                no_panic((), || drop(module));
                self.failed(slot, &panic_text(&*panic));
                default
            }
        }
    }

    fn failed(&self, slot: usize, why: &str) {
        let why = format!("{}: {why}", self.slots.borrow()[slot].part.name);
        log!("module failed, {why}");
        self.take_out(slot, State::Failed(why));
        self.apply_hotkeys();
        self.want(Wanted::Broadcast(System::ModulesChanged));
    }

    fn slot_of(&self, owner: Owner) -> Option<usize> {
        self.slots.borrow().iter().position(|s| s.owner == owner && owner != 0)
    }

    fn send(&self, owner: Owner, event: Event) {
        if let Some(slot) = self.slot_of(owner) {
            self.with(slot, (), |m| m.event(event));
        }
    }

    fn broadcast(&self, news: System) {
        let count = self.slots.borrow().len();
        for slot in 0..count {
            self.with(slot, (), |m| m.event(Event::System(news.clone())));
        }
    }

    fn act(&self, action: Action) {
        let count = self.slots.borrow().len();
        let done = (0..count).any(|slot| self.with(slot, false, |m| m.action(action)));
        if !done {
            (self.fallback)(action);
        }
    }

    /// Shortcuts of a module are only taken while it is loaded, so Ctrl+Tab goes back to other programs when the
    /// launcher is off.
    fn apply_hotkeys(&self) {
        let keys = self.config.borrow().hotkeys.clone();
        let loaded = |id| self.defs.iter().position(|d| d.id == id).is_some_and(|d| self.state_of(d) == State::On);
        let fixed = [(HOTKEY_OVERLAY, keys.overlay, true), (HOTKEY_LAUNCHER, keys.launcher, loaded("launcher"))];
        let capture = loaded("screenshots");
        let captures = CAPTURES.iter().zip(HOTKEY_CAPTURE..).map(|((key, _), id)| (id, *key, capture));
        let mut errors = Vec::new();
        for (id, key, on) in fixed.into_iter().chain(captures) {
            unsafe {
                let _ = UnregisterHotKey(Some(self.main), id);
                if on
                    && !self.hotkeys_paused.get()
                    && RegisterHotKey(Some(self.main), id, key.modifiers(), key.vk as u32).is_err()
                {
                    log!("{key} is taken by another program");
                    errors.push(format!("{key} is used by another program"));
                }
            }
        }
        *self.hotkey_errors.borrow_mut() = errors;
    }

    fn start_timer(&self, owner: Owner, id: u32, after: Duration, once: bool) {
        self.stop_timers(|t| t.owner == owner && t.id == id);
        let key = self.number() as usize;
        self.timers.borrow_mut().insert(key, Timer { owner, id, once });
        unsafe { SetTimer(Some(self.main), key, after.as_millis().min(i32::MAX as u128) as u32, None) };
    }

    fn stop_timers(&self, matches: impl Fn(&Timer) -> bool) {
        self.timers.borrow_mut().retain(|key, timer| {
            let stop = matches(timer);
            if stop {
                let _ = unsafe { KillTimer(Some(self.main), *key) };
            }
            !stop
        });
    }

    fn timer_fired(&self, key: usize) {
        let Some((owner, id, once)) = self.timers.borrow().get(&key).map(|t| (t.owner, t.id, t.once)) else { return };
        if once {
            let _ = unsafe { KillTimer(Some(self.main), key) };
            self.timers.borrow_mut().remove(&key);
        }
        self.send(owner, Event::Timer(id));
    }
}

fn panic_text(panic: &(dyn Any + Send)) -> String {
    let text = panic.downcast_ref::<&str>().map(|s| s.to_string());
    text.or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown error".into())
}

/// Hidden but top-level: message-only windows get no broadcasts.
fn create_main_window() -> Result<HWND> {
    unsafe {
        let module = GetModuleHandleW(None)?;
        let class = w!("CommandCenterMain");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: module.into(),
            lpszClassName: class,
            ..Default::default()
        });
        let title = w!("command-center");
        CreateWindowExW(WS_EX_TOOLWINDOW, class, title, WS_POPUP, 0, 0, 0, 0, None, None, Some(module.into()), None)
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let runtime = || RUNTIME.with_borrow(Weak::upgrade);
    no_panic((), || match msg {
        WM_WAKE => {
            if let Some(rt) = runtime() {
                let items = std::mem::take(&mut *rt.mailbox.items());
                items.into_iter().for_each(|(owner, message)| queue::push(Queued::Message(owner, message)));
            }
        }
        WM_TIMER => queue::push(Queued::Timer(wp.0)),
        WM_HOTKEY => queue::push(Queued::Hotkey(wp.0 as i32)),
        WM_DISPLAYCHANGE | WM_DPICHANGED => queue::push(Queued::DisplayChanged),
        WM_SETTINGCHANGE if wp.0 as u32 == SPI_SETWORKAREA.0 => queue::push(Queued::WorkAreaChanged),
        WM_POWERBROADCAST if wp.0 as u32 == PBT_APMRESUMEAUTOMATIC => queue::push(Queued::Resumed),
        WM_TIMECHANGE => queue::push(Queued::TimeChanged),
        WM_CLOSE => queue::push(Queued::Quit),
        // Logoff: Windows may end the process as soon as this returns, so undo everything here.
        WM_ENDSESSION if wp.0 != 0 => {
            if let Some(rt) = runtime() {
                rt.shut_down();
            }
        }
        _ if msg == taskbar_created() => queue::push(Queued::ExplorerRestarted),
        _ => {}
    });
    match msg {
        WM_CLOSE | WM_ENDSESSION => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};

    static DROPS: AtomicU32 = AtomicU32::new(0);
    static FALLBACKS: AtomicU32 = AtomicU32::new(0);
    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn saw(s: impl Into<String>) {
        SEEN.lock().unwrap().push(s.into());
    }

    struct Good(Ctx);
    impl Module for Good {
        fn event(&mut self, event: Event) {
            match event {
                Event::Message(m) => {
                    saw(*m.downcast::<String>().unwrap());
                    self.0.act(Action::Launcher);
                    self.0.act(Action::Start);
                }
                Event::Timer(7) => {
                    saw("timer");
                    self.0.set_module("launcher", false);
                    self.0.quit();
                }
                Event::System(System::ModulesChanged) => {
                    saw("modules changed");
                    let quitter = self.0.modules()[0].state.clone();
                    assert_eq!(quitter, State::Failed("quitter: had enough".into()));
                }
                _ => {}
            }
        }
        fn action(&mut self, action: Action) -> bool {
            action == Action::Launcher && {
                saw("launcher action");
                true
            }
        }
    }
    impl Drop for Good {
        fn drop(&mut self) {
            DROPS.fetch_add(1, SeqCst);
        }
    }

    /// Panics at the first action it is asked about.
    struct Bad;
    impl Module for Bad {
        fn event(&mut self, _: Event) {}
        fn action(&mut self, _: Action) -> bool {
            panic!("expected in test")
        }
    }
    impl Drop for Bad {
        fn drop(&mut self) {
            DROPS.fetch_add(1, SeqCst);
        }
    }

    fn load_good(ctx: &Ctx) -> Result<Box<dyn Module>> {
        ctx.worker(|| "from a worker".to_string());
        ctx.once(7, Duration::from_millis(300));
        Ok(Box::new(Good(ctx.clone())))
    }
    fn load_giving_up(ctx: &Ctx) -> Result<Box<dyn Module>> {
        ctx.fail("had enough");
        Ok(Box::new(Bad))
    }
    static DEFS: &[ModuleDef] = &[
        ModuleDef {
            id: "start",
            name: "Gives up",
            about: "",
            listed: true,
            parts: &[Part { name: "quitter", load: load_giving_up }],
        },
        ModuleDef {
            id: "bars",
            name: "Bad",
            about: "",
            listed: true,
            parts: &[
                Part { name: "bad", load: |_| Ok(Box::new(Bad)) },
                Part { name: "broken", load: |_| Err(windows::core::Error::empty()) },
            ],
        },
        ModuleDef {
            id: "launcher",
            name: "Good",
            about: "",
            listed: true,
            parts: &[Part { name: "good", load: load_good }],
        },
    ];

    #[test]
    fn failing_modules_are_dropped_and_the_rest_goes_on() {
        let path = std::env::temp_dir().join(format!("cc-core-test-{}.toml", std::process::id()));
        let config = Config {
            // Not the real shortcuts, which may be in use while the tests run.
            hotkeys: crate::Hotkeys {
                overlay: "Ctrl+Alt+Shift+F23".parse().unwrap(),
                launcher: "Ctrl+Alt+Shift+F24".parse().unwrap(),
            },
            ..Default::default()
        };
        config.save(&path);
        let count = |_| {
            FALLBACKS.fetch_add(1, SeqCst);
        };
        let app = App::with_config(DEFS, count, path.clone()).unwrap();
        let ctx = app.ctx();
        app.run();

        assert_eq!(DROPS.load(SeqCst), 3, "every module dropped exactly once");
        assert_eq!(FALLBACKS.load(SeqCst), 1, "only Start fell back to Windows");
        let seen = SEEN.lock().unwrap().join(", ");
        assert!(seen.contains("from a worker, launcher action"), "{seen}");
        assert_eq!(seen.matches("modules changed").count(), 2, "one gave up, one panicked: {seen}");
        assert!(seen.ends_with("timer"), "{seen}");
        assert!(!Config::load(&path).modules.launcher, "turning a module off is remembered");
        assert_eq!(ctx.modules()[2].state, State::Off);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn every_shortcut_has_an_action() {
        let actions: Vec<_> = (0..8).map(hotkey_action).collect();
        let capture = |what| Some(Action::Capture(what));
        assert_eq!(actions[1..3], [Some(Action::Overlay), Some(Action::Launcher)]);
        assert_eq!(actions[3..6], [capture(Capture::All), capture(Capture::Region), capture(Capture::Window)]);
        assert_eq!((actions[0], actions[6], actions[7]), (None, None, None));
        assert_eq!(CAPTURES.map(|(key, _)| key.to_string()), ["PrtSc", "Ctrl+PrtSc", "Alt+PrtSc"]);
    }

    /// What the pages' modules heard, kept apart from the other test's list.
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

    struct Shows(&'static str);
    impl Module for Shows {
        fn event(&mut self, event: Event) {
            if let Event::Page(id, input) = event {
                HEARD.lock().unwrap().push(format!("{} {id} {input:?}", self.0));
            }
        }
    }
    fn page(id: &'static str, paint: impl Fn(&Canvas) + 'static) -> Page {
        let icon = crate::PageIcon::Glyph('x');
        let section = crate::Section::Games;
        Page { id, section, title: id.into(), icon, mark: None, keeps_esc: false, paint: Rc::new(paint) }
    }

    /// Stands in for the overlay.
    struct Frame(Ctx);
    impl Module for Frame {
        fn event(&mut self, event: Event) {
            let ids = |ctx: &Ctx| ctx.pages().iter().map(|p| p.id).collect::<Vec<_>>();
            match event {
                Event::Timer(1) => {
                    assert_eq!(ids(&self.0), ["fine", "broken"]);
                    self.0.page_input("fine", PageInput::Opened);
                    self.0.page_input("nobody's", PageInput::Opened);
                    for page in self.0.pages() {
                        let drawn = crate::shot::render(10.0, 10.0, 1.0, None, |c| self.0.paint_page(&page, c));
                        assert!(drawn.is_ok(), "{}: {drawn:?}", page.id);
                    }
                    self.0.once(2, Duration::from_millis(1));
                }
                Event::Timer(2) => {
                    assert_eq!(ids(&self.0), ["fine"], "the page that panicked is gone with its module");
                    assert!(matches!(&self.0.modules()[1].state, State::Failed(why) if why.contains("cannot paint")));
                    self.0.set_module("launcher", false);
                    self.0.once(3, Duration::from_millis(1));
                }
                Event::Timer(3) => {
                    assert!(ids(&self.0).is_empty(), "a page goes when its module is turned off");
                    HEARD.lock().unwrap().push("end".into());
                    self.0.quit();
                }
                _ => {}
            }
        }
    }
    static PAGES: &[ModuleDef] = &[
        ModuleDef {
            id: "launcher",
            name: "",
            about: "",
            listed: true,
            parts: &[Part {
                name: "fine",
                load: |ctx| {
                    ctx.show_page(page("fine", |_| panic!("replaced, so never drawn")));
                    ctx.show_page(page("fine", |_| {}));
                    Ok(Box::new(Shows("fine module")))
                },
            }],
        },
        ModuleDef {
            id: "start",
            name: "",
            about: "",
            listed: true,
            parts: &[Part {
                name: "broken",
                load: |ctx| {
                    ctx.show_page(page("broken", |c| c.clipped(c.bounds(), |_| panic!("cannot paint"))));
                    Ok(Box::new(Shows("broken module")))
                },
            }],
        },
        ModuleDef {
            id: "overlay",
            name: "",
            about: "",
            listed: false,
            parts: &[Part {
                name: "frame",
                load: |ctx| {
                    ctx.once(1, Duration::from_millis(1));
                    Ok(Box::new(Frame(ctx.clone())))
                },
            }],
        },
    ];

    /// What the widgets' modules heard.
    static WIDGETS_HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

    struct Offers(&'static str);
    impl Module for Offers {
        fn event(&mut self, event: Event) {
            if let Event::Widget(id, input) = event {
                WIDGETS_HEARD.lock().unwrap().push(format!("{} {id} {input:?}", self.0));
            }
        }
    }
    fn widget(id: &'static str, paint: impl Fn(&Canvas) + 'static) -> Widget {
        Widget { id, name: id, about: "", size: (10.0, 10.0), paint: Rc::new(paint) }
    }

    /// Stands in for `cc-widgets`.
    struct Desk(Ctx);
    impl Module for Desk {
        fn event(&mut self, event: Event) {
            let ids = |ctx: &Ctx| ctx.widgets().iter().map(|w| w.id).collect::<Vec<_>>();
            match event {
                Event::Timer(1) => {
                    assert_eq!(ids(&self.0), ["fine", "broken"]);
                    self.0.widget_input("fine", WidgetInput::Shown { scale: 1.0 });
                    self.0.widget_input("nobody's", WidgetInput::Hidden);
                    for widget in self.0.widgets() {
                        let drawn = crate::shot::render(10.0, 10.0, 1.0, None, |c| self.0.paint_widget(&widget, c));
                        assert!(drawn.is_ok(), "{}: {drawn:?}", widget.id);
                    }
                    self.0.once(2, Duration::from_millis(1));
                }
                Event::Timer(2) => {
                    assert_eq!(ids(&self.0), ["fine"], "the widget that panicked is gone with its module");
                    assert!(matches!(self.0.modules()[1].state, State::Failed(_)));
                    self.0.set_module("music", false);
                    self.0.once(3, Duration::from_millis(1));
                }
                Event::Timer(3) => {
                    assert!(ids(&self.0).is_empty(), "a widget goes when its module is turned off");
                    WIDGETS_HEARD.lock().unwrap().push("end".into());
                    self.0.quit();
                }
                _ => {}
            }
        }
    }
    static WIDGETS: &[ModuleDef] = &[
        ModuleDef {
            id: "music",
            name: "",
            about: "",
            listed: true,
            parts: &[Part {
                name: "fine",
                load: |ctx| {
                    ctx.show_widget(widget("fine", |_| panic!("replaced, so never drawn")));
                    ctx.show_widget(widget("fine", |_| {}));
                    Ok(Box::new(Offers("fine module")))
                },
            }],
        },
        ModuleDef {
            id: "games",
            name: "",
            about: "",
            listed: true,
            parts: &[Part {
                name: "broken",
                load: |ctx| {
                    ctx.show_widget(widget("broken", |_| panic!("cannot paint")));
                    Ok(Box::new(Offers("broken module")))
                },
            }],
        },
        ModuleDef {
            id: "desk",
            name: "",
            about: "",
            listed: false,
            parts: &[Part {
                name: "desk",
                load: |ctx| {
                    ctx.once(1, Duration::from_millis(1));
                    Ok(Box::new(Desk(ctx.clone())))
                },
            }],
        },
    ];

    #[test]
    fn widgets_belong_to_their_module() {
        let path = std::env::temp_dir().join(format!("cc-core-widgets-{}.toml", std::process::id()));
        let config = Config {
            hotkeys: crate::Hotkeys {
                overlay: "Ctrl+Alt+Shift+F19".parse().unwrap(),
                launcher: "Ctrl+Alt+Shift+F20".parse().unwrap(),
            },
            ..Default::default()
        };
        config.save(&path);
        App::with_config(WIDGETS, |_| {}, path.clone()).unwrap().run();
        let _ = std::fs::remove_file(&path);
        assert_eq!(*WIDGETS_HEARD.lock().unwrap(), ["fine module fine Shown { scale: 1.0 }", "end"]);
    }

    #[test]
    fn pages_belong_to_their_module() {
        let path = std::env::temp_dir().join(format!("cc-core-pages-{}.toml", std::process::id()));
        let config = Config {
            hotkeys: crate::Hotkeys {
                overlay: "Ctrl+Alt+Shift+F21".parse().unwrap(),
                launcher: "Ctrl+Alt+Shift+F22".parse().unwrap(),
            },
            ..Default::default()
        };
        config.save(&path);
        App::with_config(PAGES, |_| {}, path.clone()).unwrap().run();
        let _ = std::fs::remove_file(&path);
        assert_eq!(*HEARD.lock().unwrap(), ["fine module fine Opened", "end"]);
    }
}
