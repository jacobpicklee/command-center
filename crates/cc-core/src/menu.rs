use crate::theme::{self, Color};
use crate::{Canvas, Ctx, Input, Kind, Monitor, PxRect, Result, Style, Surface, SurfaceId, measure};

const ROW: f32 = 30.0;
const EDGE: f32 = 5.0;
/// Longer texts end in "…".
const WIDEST: f32 = 420.0;

#[derive(Clone, Debug)]
pub struct Item {
    pub id: u32,
    pub glyph: Option<char>,
    pub text: String,
    pub color: Color,
}

impl Item {
    pub fn new(id: u32, text: impl Into<String>) -> Item {
        Item { id, glyph: None, text: text.into(), color: theme::TEXT }
    }
    pub fn glyph(self, glyph: char) -> Item {
        Item { glyph: Some(glyph), ..self }
    }
    /// For things like "Close".
    pub fn color(self, color: Color) -> Item {
        Item { color, ..self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Open,
    Picked(u32),
    Closed,
}

/// A context menu. Keep it in an `Option`, pass it the events of its surface, and drop it unless it
/// answers `Outcome::Open`.
pub struct Menu {
    surface: Surface,
    items: Vec<Item>,
    selected: Option<usize>,
}

impl Menu {
    /// Opens next to `anchor` (physical pixels), above or below it depending on where there is room.
    pub fn open(ctx: &Ctx, monitor: &Monitor, anchor: PxRect, items: Vec<Item>) -> Result<Menu> {
        let widest = items.iter().map(|i| measure(&i.text, &STYLE)).fold(0.0, f32::max).min(WIDEST);
        let (w, h) = (widest + 60.0, items.len() as f32 * ROW + 2.0 * EDGE);
        let rect = place(monitor, anchor, w, h);
        let surface = ctx.surface(Kind::Panel, rect, monitor)?;
        let mut menu = Menu { surface, items, selected: None };
        menu.draw();
        Ok(menu)
    }

    pub fn id(&self) -> SurfaceId {
        self.surface.id()
    }

    pub fn input(&mut self, input: &Input) -> Outcome {
        let count = self.items.len();
        match *input {
            Input::Blur => return Outcome::Closed,
            Input::Click { id, .. } => return Outcome::Picked(id),
            Input::Hover(id) => self.selected = id.and_then(|id| self.items.iter().position(|i| i.id == id)),
            Input::Key { vk: 0x1B, .. } => return Outcome::Closed,
            Input::Key { vk: 0x28, .. } if count > 0 => {
                self.selected = Some(self.selected.map_or(0, |s| (s + 1) % count));
            }
            Input::Key { vk: 0x26, .. } if count > 0 => {
                self.selected = Some(self.selected.map_or(count - 1, |s| (s + count - 1) % count));
            }
            Input::Key { vk: 0x0D, .. } => {
                if let Some(item) = self.selected.and_then(|s| self.items.get(s)) {
                    return Outcome::Picked(item.id);
                }
            }
            _ => return Outcome::Open,
        }
        self.draw();
        Outcome::Open
    }

    fn draw(&mut self) {
        let (items, selected) = (&self.items, self.selected);
        self.surface.draw(|c| paint(c, items, selected));
    }
}

const STYLE: Style = Style::new(13.0, theme::TEXT);

fn paint(c: &Canvas, items: &[Item], selected: Option<usize>) {
    c.panel();
    let mut rest = c.bounds().inset(EDGE, EDGE);
    for (i, item) in items.iter().enumerate() {
        let mut row = rest.take_top(ROW);
        c.hit(item.id, row);
        if selected == Some(i) {
            c.fill(row, theme::RADIUS_SMALL, theme::SURFACE0);
        }
        let icon = row.take_left(34.0);
        if let Some(glyph) = item.glyph {
            c.glyph(glyph, icon, 14.0, item.color);
        }
        c.text(&item.text, row, STYLE.color(item.color));
    }
}

/// Puts a `w` by `h` (logical) popup by `anchor`, inside the monitor's work area.
pub(crate) fn place(monitor: &Monitor, anchor: PxRect, w: f32, h: f32) -> PxRect {
    let (w, h) = ((w * monitor.scale).ceil() as i32, (h * monitor.scale).ceil() as i32);
    let (gap, screen) = ((6.0 * monitor.scale) as i32, monitor.rect);
    let x = anchor.x.min(screen.right() - w - gap).max(screen.x + gap);
    let below = anchor.bottom() + gap;
    let y = if below + h <= screen.bottom() { below } else { anchor.y - gap - h };
    PxRect::new(x, y.max(screen.y), w, h)
}

/// The rectangle of a popup `w` by `h` logical pixels that belongs to `anchor`, kept on the monitor.
pub fn popup_rect(monitor: &Monitor, anchor: PxRect, w: f32, h: f32) -> PxRect {
    place(monitor, anchor, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rect;

    #[test]
    fn popups_stay_on_the_monitor() {
        let screen = PxRect::new(-1920, 360, 1920, 1080);
        let m = Monitor { handle: 0, rect: screen, work: screen, scale: 1.0, primary: false };
        let top_right = place(&m, PxRect::new(-30, 370, 20, 20), 200.0, 100.0);
        assert!(top_right.right() <= screen.right() && top_right.y > 390);
        let dock = place(&m, PxRect::new(-900, 1395, 40, 40), 200.0, 100.0);
        assert!(dock.bottom() <= 1395, "opens upwards at the bottom edge");
        assert_eq!(dock.x, -900);
    }

    #[test]
    fn rows_are_clickable() {
        let items = [Item::new(5, "Open").glyph('\u{f07c}'), Item::new(9, "Close").color(theme::RED)];
        let (_, hits) = crate::shot::render(160.0, 70.0, 1.0, None, |c| paint(c, &items, Some(0))).unwrap();
        assert_eq!(hits.iter().map(|h| h.0).collect::<Vec<_>>(), [5, 9]);
        assert_eq!(hits[1].1, Rect::new(5.0, 35.0, 150.0, 30.0));
    }
}
