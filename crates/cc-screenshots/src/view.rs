//! What the confirmation and the size label look like. Plain data in, pixels out.

use cc_core::theme::*;
use cc_core::{Bitmap, Canvas, Id, Rect, Style, measure};

pub const NOTE: Id = 1;
pub const NOTE_W: f32 = 330.0;
pub const NOTE_H: f32 = 76.0;
/// The small picture gets at most this much room.
pub const THUMB_W: f32 = 92.0;
pub const THUMB_H: f32 = 56.0;

const LABEL: Style = Style::new(12.0, TEXT).center();
pub const LABEL_H: f32 = 24.0;

#[derive(Clone, Default)]
pub struct Note {
    /// The picture with its size in logical pixels.
    pub thumb: Option<(Bitmap, f32, f32)>,
    pub title: String,
    pub detail: String,
    pub failed: bool,
}

pub fn note(v: &Note, c: &Canvas) {
    let mut r = c.bounds();
    c.hit(NOTE, r);
    c.fill(r, RADIUS, if c.is_hover(NOTE) { SURFACE0 } else { BASE });
    c.outline(r, RADIUS, SURFACE1);
    r = r.inset(10.0, 10.0);
    let picture = r.take_left(THUMB_W);
    match &v.thumb {
        Some((bitmap, w, h)) => {
            let place = picture.center(*w, *h);
            c.bitmap(bitmap, place, 1.0);
            c.outline(place, 0.0, SURFACE2);
        }
        None => c.glyph(if v.failed { '\u{f071}' } else { '\u{f030}' }, picture, 24.0, OVERLAY1),
    }
    r.take_left(12.0);
    let mut lines = r.center(r.w, 42.0);
    c.text(&v.title, lines.take_top(23.0), Style::new(14.0, if v.failed { RED } else { TEXT }).bold());
    c.text(&v.detail, lines, Style::new(12.0, SUBTEXT0));
}

/// The size of the area while it is dragged.
pub fn label(text: &str, c: &Canvas) {
    let r: Rect = c.bounds();
    c.fill(r, RADIUS_SMALL, CRUST);
    c.outline(r, RADIUS_SMALL, BORDER);
    c.text(text, r, LABEL);
}

pub fn label_width(text: &str) -> f32 {
    measure(text, &LABEL) + 20.0
}

pub fn size(w: i32, h: i32) -> String {
    format!("{w} × {h}")
}
