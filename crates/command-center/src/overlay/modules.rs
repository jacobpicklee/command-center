//! The Modules page: what is on, what is off, and why something failed.

use super::view::*;
use cc_core::theme::RED;
use cc_core::{Canvas, Id, Rect, State};

/// Lower than elsewhere, so that every module fits even if all of them failed.
pub const HEIGHT: f32 = 29.0;
/// More room for the reason.
pub const FAILED: f32 = 11.0;

pub fn paint(v: &View, c: &Canvas, mut r: Rect) {
    header(c, &mut r, "Modules", "Each one loads and unloads on its own");
    for (i, m) in v.modules.iter().enumerate() {
        let id = MODULE + i as Id;
        let why = match &m.state {
            State::Failed(why) => Some(why),
            _ => None,
        };
        let line = row(c, &mut r, id, if why.is_some() { HEIGHT + FAILED } else { HEIGHT });
        let mut top = Rect { h: line.h.min(HEIGHT), ..line };
        c.switch(id, top.take_right(40.0), m.state == State::On);
        c.text(m.name, top.take_left(110.0), NAME);
        c.text(m.about, top, SMALL);
        if let Some(why) = why {
            c.text(why, Rect::new(line.x, line.y + 21.0, line.w, 18.0), SMALL.color(RED));
        }
    }
}
