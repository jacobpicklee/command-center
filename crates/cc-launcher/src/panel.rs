//! The open panel: what it holds, and what keys and late answers do to it.

use crate::answer::{Mode, Sources, Sys, Target, answer};
use crate::files::{self, FileHit, Found, Index};
use crate::icons::{Icons, Source};
use crate::list::{List, VISIBLE};
use crate::procs::{self, Proc};
use crate::view::{self, ROWS, Row, View, WIDTH};
use crate::{Launcher, Msg, SEARCH, run, worker};
use cc_apps::Usage;
use cc_core::{Button, Id, Input, Kind, Monitor, PxRect, Surface, SurfaceId, TextField, at_cursor, log, primary};
use cc_sys::session;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::time::Duration;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, GetCursorPos};

/// How long typing has to pause before the index is asked.
const PAUSE: Duration = Duration::from_millis(120);
const ESCAPE: u16 = 0x1B;
const ENTER: u16 = 0x0D;
const TAB: u16 = 0x09;
const UP: u16 = 0x26;
const DOWN: u16 = 0x28;
const DIGIT_1: u16 = 0x31;
const DIGIT_6: u16 = 0x36;

/// A number and the text to search for.
type FileJob = (u64, String);

pub(crate) struct Panel {
    surface: Surface,
    monitor: Monitor,
    field: TextField,
    list: List,
    status: Option<&'static str>,
    found: Found,
    file_jobs: Option<Sender<Vec<FileJob>>>,
    processes: Option<Vec<Proc>>,
    reading_processes: bool,
    confirm: Option<Sys>,
    icons: Icons,
    /// The visible row under the pointer.
    hover: Option<usize>,
    /// Where the pointer was last seen, to tell a moved mouse from a panel appearing under it.
    pointer: (i32, i32),
    /// Parts of a wheel notch not used yet.
    wheel: f32,
}

impl Panel {
    pub(crate) fn id(&self) -> SurfaceId {
        self.surface.id()
    }
}

fn pointer() -> (i32, i32) {
    let mut at = POINT::default();
    let _ = unsafe { GetCursorPos(&mut at) };
    (at.x, at.y)
}

/// Centred, a quarter of the way down.
fn place(monitor: &Monitor, height: f32) -> PxRect {
    let (w, h) = ((WIDTH * monitor.scale).round() as i32, (height * monitor.scale).round() as i32);
    PxRect::new(monitor.rect.x + (monitor.rect.w - w) / 2, monitor.rect.y + monitor.rect.h / 4, w, h)
}

/// Lets what we are about to start come to the front.
fn hand_over_foreground() {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

impl Launcher {
    pub(crate) fn open(&mut self) {
        let Some(monitor) = at_cursor().or_else(primary) else { return };
        let rect = place(&monitor, view::height(&View::default()));
        let surface = match self.ctx.surface(Kind::Panel, rect, &monitor) {
            Ok(surface) => surface,
            Err(e) => return log!("launcher: {e}"),
        };
        // The dock and Start menu record launches too.
        self.usage = Usage::load();
        let poster = self.ctx.poster();
        let px = (32.0 * monitor.scale).round() as u32;
        let icons = Icons::new(px, move |loaded| poster.send(Msg::Icon(loaded)));
        self.panel = Some(Box::new(Panel {
            surface,
            monitor,
            field: TextField::default(),
            list: List::default(),
            status: None,
            found: Found::default(),
            file_jobs: None,
            processes: None,
            reading_processes: false,
            confirm: None,
            icons,
            hover: None,
            pointer: pointer(),
            wheel: 0.0,
        }));
        self.query += 1;
        self.rebuild(true);
    }

    /// Frees everything the panel holds. Windows returns the keyboard to where it was.
    pub(crate) fn close(&mut self) {
        if self.panel.take().is_some() {
            self.ctx.cancel(SEARCH);
            self.query += 1;
        }
    }

    /// Works out the rows again and draws them. `fresh` starts over at the top, for a new query.
    fn rebuild(&mut self, fresh: bool) {
        let Some(p) = &mut self.panel else { return };
        let text = p.field.text();
        let (files, waiting) = match Mode::of(&text) {
            Mode::Search(search) => p.found.view(search),
            _ => Default::default(),
        };
        // More than are shown, as some may be uninstalled by now.
        let top = if Mode::of(&text) == Mode::Empty { self.usage.top(30) } else { Vec::new() };
        let apps = self.catalog.all();
        let usage = &self.usage;
        let result = answer(
            &text,
            &Sources {
                apps: &apps,
                loaded: self.loaded,
                boost: &|id| usage.boost(id),
                top: &top,
                files: &files,
                waiting,
                processes: p.processes.as_deref(),
                confirm: p.confirm,
            },
        );
        p.status = result.status;
        if fresh {
            p.list.reset(result.items, result.settled);
        } else {
            p.list.update(result.items, result.settled, p.hover);
        }
        self.draw();
    }

    fn draw(&mut self) {
        let Some(p) = &mut self.panel else { return };
        let rows = p.list.visible().iter().map(|item| Row {
            picture: p.icons.picture(&item.target),
            title: item.title.clone(),
            hits: item.hits.clone(),
            subtitle: item.subtitle.clone(),
        });
        let view = View {
            field: p.field.clone(),
            rows: rows.collect(),
            selected: p.list.settled.then(|| p.list.selected.saturating_sub(p.list.scroll)),
            status: p.status.map(String::from),
            scrolled: (p.list.scroll, p.list.items.len()),
        };
        p.surface.set_rect(place(&p.monitor, view::height(&view)));
        p.surface.draw(|c| view::paint(&view, c));
        p.icons.want(p.list.visible().iter().filter_map(|item| Source::of(&item.target)));
    }

    /// The text changed.
    fn typed(&mut self) {
        let Some(p) = &mut self.panel else { return };
        self.query += 1;
        p.confirm = None;
        let text = p.field.text();
        let mode = Mode::of(&text);
        if matches!(mode, Mode::Kill(_)) {
            if p.processes.is_none() && !p.reading_processes {
                p.reading_processes = true;
                self.ctx.worker(|| Msg::Processes(procs::list()));
            }
        } else {
            // The next `kill` reads them afresh.
            p.processes = None;
        }
        match mode {
            Mode::Search(search) if files::wanted(search) => self.ctx.once(SEARCH, PAUSE),
            _ => self.ctx.cancel(SEARCH),
        }
        self.rebuild(true);
    }

    pub(crate) fn search_files(&mut self) {
        let Some(p) = &mut self.panel else { return };
        let text = p.field.text();
        let Mode::Search(search) = Mode::of(&text) else { return };
        if p.file_jobs.is_none() {
            p.file_jobs = file_worker(self.ctx.poster());
        }
        if let Some(jobs) = &p.file_jobs {
            let _ = jobs.send(vec![(self.query, search.to_string())]);
        }
    }

    pub(crate) fn message(&mut self, message: Msg) {
        match message {
            Msg::Apps => {
                self.loaded = true;
                self.rebuild(false);
            }
            Msg::Icon(loaded) => {
                if let Some(p) = &mut self.panel {
                    p.icons.put(loaded);
                    self.draw();
                }
            }
            Msg::Files(query, mut hits) => {
                let Some(p) = &mut self.panel else { return };
                let text = p.field.text();
                let Mode::Search(search) = Mode::of(&text) else { return };
                if query == self.query {
                    files::order(&mut hits, search);
                    p.found.answer(search, hits);
                    self.rebuild(false);
                }
            }
            Msg::Processes(processes) => {
                let Some(p) = &mut self.panel else { return };
                p.reading_processes = false;
                if matches!(Mode::of(&p.field.text()), Mode::Kill(_)) {
                    p.processes = Some(processes);
                    self.rebuild(false);
                }
            }
        }
    }

    pub(crate) fn input(&mut self, input: Input) {
        let Some(p) = &mut self.panel else { return };
        match input {
            Input::Blur => self.close(),
            Input::Key { vk: ESCAPE, .. } => self.close(),
            Input::Key { vk: ENTER, ctrl, alt: false, .. } => {
                let selected = p.list.selected;
                self.activate(selected, ctrl);
            }
            Input::Key { vk: DOWN, .. } | Input::Key { vk: TAB, shift: false, ctrl: false, .. } => self.step(true),
            Input::Key { vk: UP, .. } | Input::Key { vk: TAB, shift: true, ctrl: false, .. } => self.step(false),
            // Ctrl with Alt is AltGr, which types characters.
            Input::Key { vk: vk @ DIGIT_1..=DIGIT_6, ctrl: false, alt: true, .. } => {
                let index = p.list.scroll + usize::from(vk - DIGIT_1);
                self.activate(index, false);
            }
            Input::Key { .. } | Input::Char(_) => {
                let before = p.field.text();
                if p.field.input(&input) {
                    if p.field.text() == before { self.draw() } else { self.typed() }
                }
            }
            Input::Hover(id) => self.hover(id),
            // Not the second half of a double click, which would answer "Restart?" by accident.
            Input::Click { id, button: Button::Left, double: false, .. } => {
                if let Some(row) = row_of(id) {
                    let index = p.list.scroll + row;
                    self.activate(index, false);
                }
            }
            Input::Wheel { delta, .. } => {
                p.wheel += delta;
                let notches = p.wheel.trunc();
                p.wheel -= notches;
                if notches != 0.0 {
                    p.list.scroll_by(-notches as i32, p.hover);
                    self.moved();
                }
            }
            _ => {}
        }
    }

    fn step(&mut self, down: bool) {
        if let Some(p) = &mut self.panel {
            p.list.step(down);
            self.moved();
        }
    }

    /// The highlight moved: a question asked about the row left behind is off.
    fn moved(&mut self) {
        let Some(p) = &mut self.panel else { return };
        if p.confirm.take().is_some() { self.rebuild(false) } else { self.draw() }
    }

    fn hover(&mut self, id: Option<Id>) {
        let Some(p) = &mut self.panel else { return };
        p.hover = id.and_then(row_of);
        let now = pointer();
        let Some(row) = p.hover else { return };
        // The panel appearing or scrolling under a resting mouse chooses nothing.
        if now == p.pointer {
            return;
        }
        p.pointer = now;
        if !p.list.settled || p.list.selected != p.list.scroll + row {
            p.list.select(row);
            self.moved();
        }
    }

    fn activate(&mut self, index: usize, admin: bool) {
        let Some(p) = &mut self.panel else { return };
        let Some(item) = p.list.items.get(index) else { return };
        match item.target.clone() {
            Target::App(app) => {
                hand_over_foreground();
                if let Err(e) = cc_apps::launch(&app, admin) {
                    log!("starting {}: {e}", app.name);
                }
                self.close();
                self.usage.record(&app.id);
            }
            Target::System(sys) if sys.asks_first() && p.confirm != Some(sys) => {
                p.confirm = Some(sys);
                p.list.select(index.saturating_sub(p.list.scroll));
                self.rebuild(false);
            }
            Target::System(sys) => {
                self.close();
                system(sys);
            }
            Target::Calc(result) => {
                cc_core::copy_text(&result);
                self.close();
            }
            Target::File(file) => {
                hand_over_foreground();
                if admin {
                    cc_apps::show_in_folder(std::path::Path::new(&file.path))
                } else {
                    run::open(&file.path)
                }
                self.close();
            }
            Target::Command(command) => {
                hand_over_foreground();
                run::command(&command, admin);
                self.close();
            }
            Target::Process(process) => match procs::end(&process) {
                Ok(()) => self.close(),
                Err(e) => {
                    log!("ending {}: {e}", process.name);
                    p.status = Some("Windows did not let that process be ended");
                    self.draw();
                }
            },
            Target::Url(url) | Target::Search(url) => {
                hand_over_foreground();
                run::open(&url);
                self.close();
            }
        }
    }
}

fn row_of(id: Id) -> Option<usize> {
    id.checked_sub(ROWS).map(|r| r as usize).filter(|&r| r < VISIBLE)
}

fn system(sys: Sys) {
    let done = match sys {
        Sys::Lock => session::lock(),
        Sys::Sleep => session::sleep(),
        Sys::Restart => session::restart(),
        Sys::ShutDown => session::shut_down(),
        Sys::SignOut => session::sign_out(),
        Sys::EmptyBin => session::empty_recycle_bin(),
    };
    if let Err(e) = done {
        log!("{}: {e}", sys.title());
    }
}

/// Keeps a connection to the index while the panel is open.
fn file_worker(poster: cc_core::Poster) -> Option<Sender<Vec<FileJob>>> {
    static TOLD: AtomicBool = AtomicBool::new(false);
    worker::start("cc-files", move |index: &mut Option<Index>, (number, text): FileJob| {
        let found = match index {
            Some(index) => index.search(&text),
            None => Index::open().and_then(|opened| index.insert(opened).search(&text)),
        };
        let hits: Vec<FileHit> = found.unwrap_or_else(|e| {
            // Without Windows Search there are no file results, and the log says why once.
            if !TOLD.swap(true, Relaxed) {
                log!("file search: {e}");
            }
            *index = None;
            Vec::new()
        });
        poster.send(Msg::Files(number, hits));
    })
}
