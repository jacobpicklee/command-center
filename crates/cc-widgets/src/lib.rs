//! Widgets on the desktop: their windows, places and frames, and the page that turns them on and off. What is inside
//! comes from other modules through `Ctx::show_widget`.

#[doc(hidden)]
pub mod place;
#[doc(hidden)]
pub mod view;

use cc_core::{
    Button, Config, Ctx, Event, Id, Input, Kind, Module, Monitor, Page, PageIcon, PageInput, PxRect, Result, Section,
    Surface, System, Widget, WidgetInput, WidgetPlace, monitors,
};
use place::Wanted;
use std::rc::Rc;
use std::time::Duration;
use view::{Row, View};

const PAGE: &str = "widgets";
/// Everything of a widget that is not clickable. Dragging it moves the widget.
const GRIP: Id = Widget::FRAME_IDS;
/// The pointer has to go this far before a widget moves, so that a click does not shift it.
const SLACK: f32 = 4.0;
/// Timer: bars have settled.
const ARRANGE: u32 = 1;

struct Shown {
    widget: Widget,
    surface: Surface,
    monitor: Monitor,
    /// Something fullscreen is in front of it. Then it is not drawn, and its module has nothing to do for it.
    covered: bool,
    /// What is on the screen is not what it should be, because it was covered.
    stale: bool,
}

/// The widget that is being moved.
struct Drag {
    id: &'static str,
    /// Where it was taken, in its own logical pixels.
    grip: (f32, f32),
    moving: bool,
    monitors: Vec<Monitor>,
}

struct Widgets {
    ctx: Ctx,
    shown: Vec<Shown>,
    drag: Option<Drag>,
    /// As the page was last drawn.
    page: View,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let mut widgets = Widgets { ctx: ctx.clone(), shown: Vec::new(), drag: None, page: View::default() };
    widgets.show_page();
    widgets.follow();
    Ok(Box::new(widgets))
}

/// The modules hear that nobody sees their widgets any more.
impl Drop for Widgets {
    fn drop(&mut self) {
        for shown in &self.shown {
            self.ctx.widget_input(shown.widget.id, WidgetInput::Hidden);
        }
    }
}

impl Module for Widgets {
    fn event(&mut self, event: Event) {
        match event {
            Event::Surface(id, input) => {
                // A widget that was just turned off may still have events waiting.
                if let Some(i) = self.shown.iter().position(|s| s.surface.id() == id) {
                    self.input(i, input);
                }
            }
            Event::System(System::WidgetsChanged | System::ModulesChanged | System::ConfigChanged) => {
                self.follow();
                self.refresh_page();
            }
            Event::System(System::WidgetPicture(picture)) => {
                if let Some(shown) = self.shown.iter_mut().find(|s| s.widget.id == picture.id && !s.covered) {
                    let area = picture.area(shown.surface.scale());
                    let width = shown.surface.rect().w;
                    shown.surface.draw_pixels(area, |to| picture.put(area, to, width));
                }
            }
            Event::System(System::DisplayChanged) => {
                self.drag = None;
                self.arrange();
            }
            Event::System(System::WorkAreaChanged) => self.ctx.once(ARRANGE, Duration::from_millis(300)),
            Event::Timer(ARRANGE) if self.drag.is_none() => self.arrange(),
            Event::Page(PAGE, PageInput::Input(Input::Click { id, .. })) => self.switch(id),
            _ => {}
        }
    }
}

impl Widgets {
    /// Opens, closes and draws again what has changed.
    fn follow(&mut self) {
        let mut wanted = self.ctx.widgets();
        {
            let config = self.ctx.config();
            wanted.retain(|w| !config.widgets.off.iter().any(|off| off == w.id));
        }
        // Without a place of its own, a widget gets the first that is free. The order must not depend on which module
        // was loaded first.
        wanted.sort_by_key(|w| w.id);
        let ctx = &self.ctx;
        self.shown.retain(|s| {
            let stays = wanted.iter().any(|w| w.id == s.widget.id);
            if !stays {
                // Nobody hears it if the module is gone.
                ctx.widget_input(s.widget.id, WidgetInput::Hidden);
            }
            stays
        });
        if self.drag.as_ref().is_some_and(|d| !self.shown.iter().any(|s| s.widget.id == d.id)) {
            self.drag = None;
        }
        let same = |a: &Widget, b: &Widget| a.id == b.id && a.size == b.size;
        if self.shown.len() == wanted.len() && self.shown.iter().zip(&wanted).all(|(s, w)| same(&s.widget, w)) {
            for (shown, widget) in self.shown.iter_mut().zip(wanted) {
                if shown.stale || !Rc::ptr_eq(&shown.widget.paint, &widget.paint) {
                    shown.widget = widget;
                    shown.draw(&self.ctx);
                }
            }
            return;
        }
        self.arrange_as(wanted);
    }

    fn arrange(&mut self) {
        let same = self.shown.iter().map(|s| s.widget.clone()).collect();
        self.arrange_as(same);
    }

    /// Shows these widgets, each in its place.
    fn arrange_as(&mut self, widgets: Vec<Widget>) {
        let monitors = monitors();
        if monitors.is_empty() {
            // For a moment while displays change. `DisplayChanged` follows.
            return;
        }
        let wanted: Vec<Wanted> = {
            let config = self.ctx.config();
            widgets.iter().map(|w| Wanted { at: saved(&config, w.id), size: w.size }).collect()
        };
        let places = place::arrange(&wanted, &monitors);
        let mut before = std::mem::take(&mut self.shown);
        for (widget, (rect, on)) in widgets.into_iter().zip(places) {
            let monitor = monitors[on];
            let old = before.iter().position(|s| s.widget.id == widget.id).map(|i| before.swap_remove(i));
            let moving = self.drag.as_ref().is_some_and(|d| d.moving && d.id == widget.id);
            match old {
                Some(mut shown) => {
                    shown.widget = widget;
                    if moving {
                        shown.fit();
                    } else {
                        shown.move_to(rect, monitor, &self.ctx);
                    }
                    shown.draw(&self.ctx);
                    self.shown.push(shown);
                }
                None => match self.ctx.surface(Kind::Desktop, rect, &monitor) {
                    Ok(surface) => {
                        let mut shown = Shown { widget, surface, monitor, covered: false, stale: false };
                        shown.draw(&self.ctx);
                        shown.tell(&self.ctx);
                        self.shown.push(shown);
                    }
                    Err(e) => return self.ctx.fail(&format!("no window: {e}")),
                },
            }
        }
    }

    fn input(&mut self, i: usize, input: Input) {
        let Some(shown) = self.shown.get_mut(i) else { return };
        let id = shown.widget.id;
        match input {
            Input::Hover(_) => shown.draw(&self.ctx),
            Input::Covered(covered) => {
                shown.covered = covered;
                shown.tell(&self.ctx);
                if !covered {
                    // Drawn once the module has heard it and shown its widget as it is now.
                    self.ctx.broadcast(System::WidgetsChanged);
                }
            }
            Input::Down { id: Some(GRIP), button: Button::Left, x, y } => {
                self.drag = Some(Drag { id, grip: (x, y), moving: false, monitors: monitors() });
            }
            Input::Drag { id: GRIP, x, y } => self.drag_to(i, x, y),
            Input::Dropped { id: GRIP } => self.drop_dragged(),
            Input::Click { id: GRIP.., .. } => self.drag = None,
            Input::Down { id: Some(GRIP..), .. } | Input::Drag { id: GRIP.., .. } | Input::Dropped { id: GRIP.. } => {}
            _ => self.ctx.widget_input(id, WidgetInput::Input(input)),
        }
    }

    fn drag_to(&mut self, i: usize, x: f32, y: f32) {
        let Some(drag) = self.drag.as_mut().filter(|d| self.shown[i].widget.id == d.id) else { return };
        let others = others(&self.shown, i);
        let surface = &mut self.shown[i].surface;
        let (dx, dy) = (x - drag.grip.0, y - drag.grip.1);
        if !drag.moving && dx.hypot(dy) < SLACK {
            return;
        }
        drag.moving = true;
        let (rect, scale) = (surface.rect(), surface.scale());
        let px = |v: f32| (v * scale).round() as i32;
        let on = place::monitor_at(rect.x + px(x), rect.y + px(y), &drag.monitors);
        let Some(monitor) = drag.monitors.get(on) else { return };
        let to = PxRect { x: rect.x + px(dx), y: rect.y + px(dy), ..rect };
        surface.set_rect(place::snap(to, &others, monitor));
    }

    /// Saves where the widget was let go. Those that never had a place of their own keep the one they have now, or they
    /// would move up into the gap.
    fn drop_dragged(&mut self) {
        let Some(drag) = self.drag.take().filter(|d| d.moving) else { return };
        let Some(i) = self.shown.iter().position(|s| s.widget.id == drag.id) else { return };
        let shown = &self.shown[i];
        let rect = shown.surface.rect();
        let on = place::monitor_at(rect.x + rect.w / 2, rect.y + rect.h / 2, &drag.monitors);
        if let Some(monitor) = drag.monitors.get(on) {
            let (w, h) = place::scaled(shown.widget.size, monitor.scale);
            let to = place::drop_at(PxRect { w, h, ..rect }, &others(&self.shown, i), monitor);
            let now: Vec<_> = self.shown.iter().map(|s| (s.widget.id, s.surface.rect())).collect();
            self.ctx.update_config(|config| {
                for (id, at) in now {
                    if id == drag.id {
                        save(config, id, to);
                    } else if saved(config, id).is_none() {
                        save(config, id, at);
                    }
                }
            });
        }
        self.arrange();
    }

    // The page.

    fn switch(&mut self, id: Id) {
        let Some(row) = id.checked_sub(view::SWITCH).and_then(|i| self.page.rows.get(i as usize)) else { return };
        let (id, on) = (row.id, row.on);
        self.ctx.update_config(|config| {
            config.widgets.off.retain(|off| off != id);
            if on {
                config.widgets.off.push(id.into());
            }
        });
    }

    fn view(&self) -> View {
        let config = self.ctx.config();
        let mut widgets = self.ctx.widgets();
        widgets.sort_by_key(|w| w.id);
        let row = |w: &Widget| Row {
            id: w.id,
            name: w.name,
            about: w.about,
            on: !config.widgets.off.iter().any(|off| off == w.id),
        };
        View { rows: widgets.iter().map(row).collect() }
    }

    fn refresh_page(&mut self) {
        if self.view() != self.page {
            self.show_page();
        }
    }

    fn show_page(&mut self) {
        self.page = self.view();
        let view = self.page.clone();
        self.ctx.show_page(Page {
            id: PAGE,
            section: Section::Program,
            title: "Widgets".into(),
            icon: PageIcon::Glyph('\u{f009}'),
            mark: None,
            keeps_esc: false,
            paint: Rc::new(move |c| view::paint(&view, c)),
        });
    }
}

impl Shown {
    fn draw(&mut self, ctx: &Ctx) {
        // The picture from before stays in the window.
        self.stale = self.covered;
        if self.covered {
            return;
        }
        let widget = &self.widget;
        self.surface.draw(|c| {
            c.hit(GRIP, c.bounds());
            Widget::paint_frame(c);
            ctx.paint_widget(widget, c);
        });
    }

    fn tell(&self, ctx: &Ctx) {
        let news = if self.covered { WidgetInput::Hidden } else { WidgetInput::Shown { scale: self.monitor.scale } };
        ctx.widget_input(self.widget.id, news);
    }

    fn move_to(&mut self, rect: PxRect, monitor: Monitor, ctx: &Ctx) {
        let rescaled = monitor.scale != self.monitor.scale;
        self.monitor = monitor;
        self.surface.set_monitor(&monitor);
        self.surface.set_rect(rect);
        if rescaled && !self.covered {
            self.tell(ctx);
        }
    }

    /// Takes the widget's size where it is.
    fn fit(&mut self) {
        let (w, h) = place::scaled(self.widget.size, self.monitor.scale);
        self.surface.set_rect(PxRect { w, h, ..self.surface.rect() });
    }
}

/// Where all but the one at `i` are.
fn others(shown: &[Shown], i: usize) -> Vec<PxRect> {
    shown.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, s)| s.surface.rect()).collect()
}

fn saved(config: &Config, id: &str) -> Option<(i32, i32)> {
    config.widgets.places.iter().find(|p| p.id == id).map(|p| (p.x, p.y))
}

fn save(config: &mut Config, id: &str, rect: PxRect) {
    config.widgets.places.retain(|p| p.id != id);
    config.widgets.places.push(WidgetPlace { id: id.into(), x: rect.x, y: rect.y });
}
