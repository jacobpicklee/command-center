//! A widget on the desktop with how full and how busy the PC is.
//!
//! Windows does not tell when that changes, so it is asked every two seconds, and only while the widget can be seen.

use cc_core::theme::*;
use cc_core::{Canvas, Ctx, Event, Module, Rect, Result, Style, Widget, WidgetInput};
use cc_sys::load::{self, Load, Reading};
use std::rc::Rc;
use std::time::Duration;

const ID: &str = "pc";
/// Timer: time to ask again.
const ASK: u32 = 1;
const EVERY: Duration = Duration::from_secs(2);
/// After the first reading, as the processor and graphics card need two.
const SOON: Duration = Duration::from_millis(500);

pub const SIZE: (f32, f32) = (340.0, 92.0);
const PAD: f32 = 16.0;
const GAP: f32 = 14.0;
/// From here on memory and storage are red. A busy processor or graphics card is nothing to worry about.
const NEARLY_FULL: u32 = 90;

/// In whole percent, so that nothing is drawn again for less. `None` shows a dash.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    pub storage: Option<u32>,
    pub memory: Option<u32>,
    pub cpu: Option<u32>,
    pub gpu: Option<u32>,
}

impl View {
    fn new(load: Load) -> View {
        let percent = |part: Option<f32>| part.map(|p| (p.clamp(0.0, 1.0) * 100.0).round() as u32);
        View {
            storage: percent(load.disk),
            memory: percent(load.memory),
            cpu: percent(load.cpu),
            gpu: percent(load.gpu),
        }
    }
}

struct Msg {
    round: u32,
    reading: Reading,
}

struct Gauges {
    ctx: Ctx,
    seen: bool,
    /// Counts how often the widget appeared or went. An answer from an earlier round is not wanted any more.
    round: u32,
    before: Option<Reading>,
    view: View,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let gauges = Gauges { ctx: ctx.clone(), seen: false, round: 0, before: None, view: View::default() };
    gauges.show();
    Ok(Box::new(gauges))
}

impl Module for Gauges {
    fn event(&mut self, event: Event) {
        match event {
            Event::Widget(ID, WidgetInput::Shown { .. }) if !self.seen => {
                self.turn(true);
                self.ask();
            }
            Event::Widget(ID, WidgetInput::Hidden) => self.turn(false),
            Event::Timer(ASK) if self.seen => self.ask(),
            Event::Message(m) => {
                if let Ok(m) = m.downcast::<Msg>()
                    && m.round == self.round
                {
                    self.answer(m.reading);
                }
            }
            _ => {}
        }
    }
}

impl Gauges {
    fn turn(&mut self, seen: bool) {
        self.seen = seen;
        self.round = self.round.wrapping_add(1);
        // Or the first numbers would be the average since it was last seen.
        self.before = None;
        self.ctx.cancel(ASK);
    }

    /// On a worker, because the graphics driver may let us wait.
    fn ask(&self) {
        let (round, before) = (self.round, self.before.clone());
        self.ctx.worker(move || Msg { round, reading: before.as_ref().map_or_else(load::read, load::next) });
    }

    /// Only now the next question is due, so there is never more than one.
    fn answer(&mut self, reading: Reading) {
        let view = View::new(reading.since(self.before.as_ref()));
        self.ctx.once(ASK, if self.before.is_none() { SOON } else { EVERY });
        self.before = Some(reading);
        if view != self.view {
            self.view = view;
            self.show();
        }
    }

    fn show(&self) {
        let view = self.view;
        self.ctx.show_widget(Widget {
            id: ID,
            name: "This PC",
            about: "storage, memory, processor and graphics",
            size: SIZE,
            paint: Rc::new(move |c| paint(&view, c)),
        });
    }
}

pub fn paint(view: &View, c: &Canvas) {
    let mut r = Rect::new(0.0, 0.0, SIZE.0, SIZE.1).inset(PAD, 14.0);
    let full = |part: Option<u32>| if part.is_some_and(|p| p >= NEARLY_FULL) { RED } else { ACCENT };
    let parts = [
        ("Storage", view.storage, full(view.storage)),
        ("Memory", view.memory, full(view.memory)),
        ("CPU", view.cpu, ACCENT),
        ("GPU", view.gpu, ACCENT),
    ];
    let w = (r.w - GAP * (parts.len() - 1) as f32) / parts.len() as f32;
    for (name, part, color) in parts {
        let mut column = r.take_left(w);
        r.take_left(GAP);
        c.text(name, column.take_top(18.0), Style::new(12.0, SUBTEXT0));
        let track = column.take_bottom(6.0);
        let number = part.map_or("–".into(), |p| format!("{p}%"));
        c.text(&number, column, Style::new(20.0, if color == RED { RED } else { TEXT }).bold());
        c.fill(track, 3.0, SURFACE1);
        if let Some(part) = part.filter(|p| *p > 0) {
            c.fill(Rect { w: (track.w * part as f32 / 100.0).clamp(6.0, track.w), ..track }, 3.0, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_percent() {
        let load = Load { cpu: Some(0.004), gpu: None, memory: Some(0.996), disk: Some(f32::NAN) };
        assert_eq!(View::new(load), View { storage: Some(0), memory: Some(100), cpu: Some(0), gpu: None });
    }
}
