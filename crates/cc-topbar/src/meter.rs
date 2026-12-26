//! The small window that shows the volume while its keys are pressed.

use crate::view::Sign;
use cc_core::theme::*;
use cc_core::{Canvas, Ctx, Kind, Monitor, PxRect, Rect, Style, Surface, at_cursor, log};

pub const WIDTH: f32 = 250.0;
pub const HEIGHT: f32 = 48.0;
/// From the lower edge of the free space.
const GAP: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub sign: Sign,
    /// 0 to 1.
    pub volume: f32,
    pub muted: bool,
}

pub fn paint(v: &View, c: &Canvas) {
    c.panel();
    let mut r = c.bounds().inset(16.0, 0.0);
    c.glyph(v.sign.glyph, r.take_left(22.0), 17.0, v.sign.color);
    r.take_left(12.0);
    let percent = format!("{}", (v.volume * 100.0).round() as u32);
    c.text(&percent, r.take_right(34.0), Style::new(14.0, if v.muted { OVERLAY1 } else { TEXT }).right());
    let track = r.center(r.w, 6.0);
    c.fill(track, 3.0, SURFACE1);
    let filled = Rect { w: track.w * v.volume.clamp(0.0, 1.0), ..track };
    if filled.w >= 1.0 {
        c.fill(filled, 3.0_f32.min(filled.w / 2.0), if v.muted { OVERLAY0 } else { ACCENT });
    }
}

#[derive(Default)]
pub struct Meter {
    surface: Option<Surface>,
    shown: Option<View>,
}

impl Meter {
    /// On the monitor with the pointer.
    pub fn show(&mut self, ctx: &Ctx, view: View) {
        let Some(monitor) = at_cursor() else { return };
        let rect = place(&monitor);
        let surface = match &mut self.surface {
            Some(surface) => surface,
            none => match ctx.surface(Kind::Bar, rect, &monitor) {
                Ok(surface) => none.insert(surface),
                Err(e) => return log!("no window for the volume: {e}"),
            },
        };
        surface.set_monitor(&monitor);
        surface.set_rect(rect);
        surface.draw(|c| paint(&view, c));
        self.shown = Some(view);
    }

    /// If it is there: what was reported may differ from what was asked for.
    pub fn update(&mut self, view: View) {
        if let Some(surface) = &mut self.surface
            && self.shown != Some(view)
        {
            surface.draw(|c| paint(&view, c));
            self.shown = Some(view);
        }
    }

    pub fn close(&mut self) {
        *self = Meter::default();
    }
}

fn place(monitor: &Monitor) -> PxRect {
    let px = |v: f32| (v * monitor.scale).round() as i32;
    let (w, h, work) = (px(WIDTH), px(HEIGHT), monitor.work);
    PxRect::new(work.x + (work.w - w) / 2, work.bottom() - h - px(GAP), w, h)
}
