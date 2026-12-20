//! Larger pieces that pages and panels share, so every module matches.

use crate::theme::{ACCENT, CRUST, MANTLE, OVERLAY0, OVERLAY1, RADIUS_SMALL, SUBTEXT0, SURFACE0, SURFACE1, TEXT};
use crate::{Canvas, Id, Rect, Style, TextField};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// What most people want here. At most one per page.
    Primary,
    Plain,
    /// Cannot be clicked right now.
    Off,
}

impl Canvas<'_> {
    /// A filled button with an icon and a word or two.
    pub fn push(&self, id: Id, r: Rect, glyph: char, text: &str, look: Look) {
        let (back, front) = match look {
            Look::Primary => (if self.is_hover(id) { ACCENT.alpha(0.85) } else { ACCENT }, CRUST),
            Look::Plain => (if self.is_hover(id) { SURFACE1 } else { SURFACE0 }, TEXT),
            Look::Off => (SURFACE0, OVERLAY0),
        };
        if look != Look::Off {
            self.hit(id, r);
        }
        self.fill(r, RADIUS_SMALL, back);
        let style = Style::new(13.0, front).bold();
        let w = self.measure(text, &style);
        let mut at = r.center(18.0 + w, r.h);
        self.glyph(glyph, at.take_left(12.0), 11.0, front);
        at.take_left(6.0);
        // A little wider than measured, or rounding could cut the last letter.
        self.text(text, Rect { w: w + 4.0, ..at }, style);
    }

    /// A word to click, at the right end of `r`.
    pub fn link(&self, id: Id, r: Rect, text: &str) {
        let style = Style::new(11.5, if self.is_hover(id) { ACCENT } else { SUBTEXT0 }).right();
        let w = self.measure(text, &style) + 8.0;
        self.hit(id, Rect::new(r.right() - w, r.y, w, r.h));
        self.text(text, r, style);
    }

    /// One of `names` is chosen. A click on the first gives `first`, on the second `first + 1`, and so on.
    pub fn tabs(&self, first: Id, r: Rect, names: &[&str], chosen: usize) {
        self.fill(r, 8.0, MANTLE);
        let w = (r.w - 6.0) / names.len().max(1) as f32;
        for (i, name) in names.iter().enumerate() {
            let cell = Rect::new(r.x + 3.0 + i as f32 * w, r.y + 3.0, w, r.h - 6.0);
            let id = first + i as Id;
            self.hit(id, cell);
            let style = Style::new(12.5, if i == chosen || self.is_hover(id) { TEXT } else { OVERLAY1 }).center();
            if i == chosen {
                self.fill(cell, RADIUS_SMALL, SURFACE0);
            }
            self.text(name, cell, if i == chosen { style.bold() } else { style });
        }
    }

    /// How far something is, 0 to 1. Make it 6 high.
    pub fn progress(&self, r: Rect, value: f32) {
        self.fill(r, r.h / 2.0, SURFACE1);
        let w = r.w * value.clamp(0.0, 1.0);
        if w > 0.0 {
            self.fill(Rect { w: w.max(r.h), ..r }, r.h / 2.0, ACCENT);
        }
    }

    /// A box to type in. A click on it gives `id`. Make it 40 high.
    pub fn entry(&self, id: Id, r: Rect, field: &TextField, hint: &str, focus: bool) {
        self.hit(id, r);
        self.fill(r, RADIUS_SMALL, MANTLE);
        self.outline(r, RADIUS_SMALL, if focus { ACCENT } else { SURFACE1 });
        field.draw(self, r.inset(12.0, 0.0), 14.0, hint, focus);
    }
}
