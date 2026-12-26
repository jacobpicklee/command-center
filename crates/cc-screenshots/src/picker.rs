//! The frozen screen while the user picks an area: one surface per monitor, and a label with the size.

use crate::capture::Shot;
use crate::pick::Pick;
use crate::pixels::{self, FRAME, around, grown, overlap};
use crate::view::{LABEL_H, label, label_width, size};
use cc_core::{Button, Ctx, Input, Kind, Monitor, PxRect, Result, Surface, SurfaceId};

const ESC: u16 = 0x1B;
/// From the pointer to the label, in logical pixels.
const AWAY: f32 = 18.0;

/// What a worker found when the shortcut was pressed.
pub struct Frozen {
    pub screens: Vec<(Monitor, Shot)>,
    pub windows: Vec<PxRect>,
    pub pointer: (i32, i32),
}

struct Screen {
    surface: Surface,
    monitor: Monitor,
    shot: Shot,
}

/// Dropping it puts the screen back and frees the pictures.
pub struct Picker {
    screens: Vec<Screen>,
    label: Option<Surface>,
    pick: Pick,
    shown: PxRect,
}

pub enum Outcome {
    Stay,
    Cancel,
    Picked(PxRect),
}

impl Picker {
    pub fn open(ctx: &Ctx, frozen: Frozen) -> Result<Picker> {
        let Frozen { screens, windows, pointer } = frozen;
        let under = PxRect::new(pointer.0, pointer.1, 1, 1);
        let rects: Vec<PxRect> = screens.iter().map(|(m, _)| m.rect).collect();
        let main = rects.iter().position(|r| overlap(*r, under).is_some()).unwrap_or(0);
        let pick = Pick::new(rects, windows, pointer);
        let shown = pick.area();
        let mut made = Vec::with_capacity(screens.len());
        for (i, (monitor, shot)) in screens.into_iter().enumerate() {
            // One window with the keyboard is enough for Esc.
            let kind = if i == main { Kind::Panel } else { Kind::Bar };
            let mut surface = ctx.surface(kind, monitor.rect, &monitor)?;
            surface.follow_pointer();
            made.push(Screen { surface, monitor, shot });
        }
        // The one with the keyboard last, so that the others do not come up in between.
        for i in (0..made.len()).filter(|i| *i != main).chain([main]) {
            if let Some(screen) = made.get_mut(i) {
                screen.draw(shown, screen.monitor.rect);
            }
        }
        Ok(Picker { screens: made, label: None, pick, shown })
    }

    pub fn owns(&self, id: SurfaceId) -> bool {
        self.screens.iter().any(|s| s.surface.id() == id)
    }

    pub fn input(&mut self, ctx: &Ctx, id: SurfaceId, input: &Input) -> Outcome {
        let Some(screen) = self.screens.iter().find(|s| s.surface.id() == id) else { return Outcome::Stay };
        let (scale, rect) = (screen.surface.scale(), screen.monitor.rect);
        let at = |x: f32, y: f32| (rect.x + (x * scale).round() as i32, rect.y + (y * scale).round() as i32);
        match *input {
            Input::Move { x, y } => self.pick.move_to(at(x, y)),
            Input::Down { button: Button::Left, x, y, .. } => self.pick.press(at(x, y)),
            Input::Up { button: Button::Left, x, y } => {
                return self.pick.release(at(x, y)).map_or(Outcome::Stay, Outcome::Picked);
            }
            // On release, or the program below would get that and open its menu.
            Input::Up { button: Button::Right, .. } | Input::Key { vk: ESC, .. } | Input::Blur => {
                return Outcome::Cancel;
            }
            _ => return Outcome::Stay,
        }
        self.show(ctx);
        Outcome::Stay
    }

    fn show(&mut self, ctx: &Ctx) {
        let area = self.pick.area();
        let before = std::mem::replace(&mut self.shown, area);
        if before != area
            && let Some(changed) = around([grown(before, FRAME), grown(area, FRAME)])
        {
            for screen in &mut self.screens {
                screen.draw(area, changed);
            }
        }
        if self.pick.dragging() {
            self.show_label(ctx, area);
        } else {
            self.label = None;
        }
    }

    fn show_label(&mut self, ctx: &Ctx, area: PxRect) {
        let (x, y) = self.pick.pointer();
        let here = PxRect::new(x, y, 1, 1);
        let Some(screen) = self.screens.iter().find(|s| overlap(s.monitor.rect, here).is_some()) else { return };
        let monitor = &screen.monitor;
        let text = size(area.w, area.h);
        let rect = beside((x, y), label_width(&text), monitor);
        if self.label.is_none() {
            self.label = ctx.surface(Kind::Bar, rect, monitor).ok();
        }
        if let Some(surface) = &mut self.label {
            surface.set_monitor(monitor);
            surface.set_rect(rect);
            surface.draw(|c| label(&text, c));
        }
    }

    /// Cuts the area out of the frozen pictures. The surfaces go first, so that both are never in memory at once.
    pub fn into_shots(self) -> Vec<Shot> {
        drop(self.label);
        self.screens.into_iter().map(|s| s.shot).collect()
    }
}

impl Screen {
    fn draw(&mut self, area: PxRect, changed: PxRect) {
        let rect = self.monitor.rect;
        let Some(part) = overlap(rect, changed) else { return };
        let local = PxRect::new(part.x - rect.x, part.y - rect.y, part.w, part.h);
        let from = self.shot.dib.bytes();
        self.surface.draw_pixels(local, |to| pixels::show(to, from, rect, area, part));
    }
}

/// Below and to the right of the pointer, or on the other side where the monitor ends.
fn beside((x, y): (i32, i32), width: f32, monitor: &Monitor) -> PxRect {
    let px = |v: f32| (v * monitor.scale).round() as i32;
    let (w, h, away, m) = (px(width), px(LABEL_H), px(AWAY), monitor.rect);
    let left = if x + away + w <= m.right() { x + away } else { x - away - w };
    let top = if y + away + h <= m.bottom() { y + away } else { y - away - h };
    PxRect::new(left, top, w, h)
}

/// One picture of `area`, put together from the monitors it touches.
pub fn cut(shots: Vec<Shot>, area: PxRect) -> Result<Shot> {
    let mut dib = cc_core::Dib::new(area.w, area.h)?;
    for shot in shots {
        pixels::copy(dib.bytes_mut(), area, shot.dib.bytes(), shot.rect);
    }
    pixels::make_solid(dib.bytes_mut());
    Ok(Shot { rect: area, dib })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_stays_on_the_monitor() {
        let rect = PxRect::new(2560, -81, 1080, 1920);
        let monitor = Monitor { handle: 0, rect, work: rect, scale: 1.5, primary: false };
        for at in [(2560, -81), (3639, -81), (2560, 1838), (3639, 1838), (3000, 900)] {
            let r = beside(at, 90.0, &monitor);
            assert_eq!(overlap(r, rect), Some(r), "{at:?}");
            assert_eq!(overlap(r, PxRect::new(at.0, at.1, 1, 1)), None, "not under the pointer");
        }
    }

    #[test]
    fn areas_across_monitors_become_one_picture() {
        let shot = |rect: PxRect, value: u8| {
            let mut dib = cc_core::Dib::new(rect.w, rect.h).unwrap();
            dib.bytes_mut().fill(value);
            Shot { rect, dib }
        };
        let shots = vec![shot(PxRect::new(0, 0, 8, 8), 10), shot(PxRect::new(-8, 4, 8, 8), 20)];
        let cut = cut(shots, PxRect::new(-1, 3, 2, 2)).unwrap();
        // Top left belongs to no monitor.
        assert_eq!(cut.dib.bytes(), [0, 0, 0, 255, 10, 10, 10, 255, 20, 20, 20, 255, 10, 10, 10, 255]);
    }
}
