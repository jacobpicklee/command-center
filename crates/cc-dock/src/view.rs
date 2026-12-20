//! How the dock looks: the pill's size for a number of icons, and painting it.

use crate::model::Mark;
use cc_core::theme::{ACCENT, Color, MANTLE, OVERLAY0, OVERLAY1, PEACH, RADIUS, RADIUS_SMALL, SURFACE0, SURFACE1};
use cc_core::{Bitmap, Canvas, Id, Rect};

/// Reserved at the bottom of each monitor, and the height of the window.
pub const HEIGHT: f32 = 48.0;
pub const ICON: f32 = 24.0;
const PILL: f32 = 40.0;
/// From one icon to the next.
const STEP: f32 = 44.0;
const TIGHTEST: f32 = 32.0;
/// Inside the pill, left and right of the icons.
const PAD: f32 = 4.0;
/// Kept free between a full dock and the sides of the monitor.
const MARGIN: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub step: f32,
    /// How many of the items fit; the rest at the end is left out.
    pub shown: usize,
    pub width: f32,
}

/// Fits `count` icons on a monitor `room` logical pixels wide: first by moving them closer together,
/// then by leaving out the last ones.
pub fn layout(count: usize, room: f32) -> Layout {
    let room = (room - 2.0 * (MARGIN + PAD)).max(0.0);
    let step = (room / count.max(1) as f32).floor().clamp(TIGHTEST, STEP);
    let shown = count.min((room / step) as usize);
    Layout { step, shown, width: shown as f32 * step + 2.0 * PAD }
}

#[derive(Clone)]
pub enum Icon {
    /// A quiet square where the icon is going to be.
    Loading,
    Ready(Bitmap),
    /// The app has none.
    Absent,
}

#[derive(Clone)]
pub struct Item {
    pub id: Id,
    pub icon: Icon,
    pub mark: Mark,
}

impl Item {
    /// An icon never changes for the same id, so this is all that can show.
    pub fn looks_like(&self, other: &Item) -> bool {
        self.id == other.id
            && self.mark == other.mark
            && std::mem::discriminant(&self.icon) == std::mem::discriminant(&other.icon)
    }
}

pub struct View<'a> {
    pub items: &'a [Item],
    pub layout: Layout,
}

pub fn paint(view: &View, c: &Canvas) {
    let pill = c.bounds().center(c.bounds().w, PILL);
    c.fill(pill, RADIUS, MANTLE);
    c.outline(pill, RADIUS, SURFACE1);
    let mut rest = pill.inset(PAD, 0.0);
    for item in view.items.iter().take(view.layout.shown) {
        let cell = rest.take_left(view.layout.step);
        c.hit(item.id, cell);
        if c.is_hover(item.id) {
            c.fill(cell.center(cell.w.min(40.0), 34.0), RADIUS_SMALL, SURFACE0);
        }
        // A little above the middle, to leave room for the line.
        let icon = Rect { y: pill.y + 6.0, ..cell.center(ICON, ICON) };
        match &item.icon {
            Icon::Ready(bitmap) => c.bitmap(bitmap, icon, 1.0),
            Icon::Loading => c.fill(icon.inset(2.0, 2.0), RADIUS_SMALL, SURFACE0),
            Icon::Absent => c.glyph('\u{f2d0}', icon, 18.0, OVERLAY1),
        }
        let (w, color) = match item.mark {
            Mark::Closed => continue,
            Mark::Running => (6.0, OVERLAY0),
            Mark::Active => (16.0, ACCENT),
            Mark::Flashing => (16.0, PEACH),
        };
        line(c, &cell, pill.bottom() - 7.0, w, color);
    }
}

fn line(c: &Canvas, cell: &Rect, y: f32, w: f32, color: Color) {
    c.fill(Rect { y, ..cell.center(w, 3.0) }, 1.5, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn few_icons_get_the_normal_spacing() {
        assert_eq!(layout(4, 2560.0), Layout { step: 44.0, shown: 4, width: 184.0 });
        assert_eq!(layout(0, 2560.0).shown, 0);
    }

    #[test]
    fn many_icons_move_closer_before_any_is_left_out() {
        let full = layout(25, 1080.0);
        assert!(full.step < STEP && full.shown == 25, "{full:?}");
        let over = layout(60, 1080.0);
        assert_eq!((over.step, over.shown), (TIGHTEST, 32));
    }

    #[test]
    fn the_pill_always_fits() {
        for room in [0.0, 10.0, 320.0, 1080.0, 1920.0, 2560.0] {
            for count in 0..200 {
                let l = layout(count, room);
                assert!(l.shown <= count && l.step >= TIGHTEST && l.step <= STEP);
                assert!(l.shown == 0 || l.width <= room - 2.0 * MARGIN, "{count} in {room}: {l:?}");
                assert!(l.shown == count || l.step == TIGHTEST, "left out before squeezing: {l:?}");
            }
        }
    }
}
