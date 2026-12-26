//! The popup with the drives.

use crate::text::size;
use cc_core::theme::*;
use cc_core::{Canvas, Ctx, Id, Input, Kind, Monitor, PxRect, Rect, Result, Style, Surface, SurfaceId, popup_rect};
use cc_sys::disks::Disk;

pub const WIDTH: f32 = 264.0;
const ROW: f32 = 50.0;
const EDGE: f32 = 6.0;
/// From here on the bar is red.
const NEARLY_FULL: f32 = 0.9;

/// It appears with the first `draw`, and closes by being dropped.
pub struct Popup {
    surface: Surface,
    monitor: Monitor,
    anchor: PxRect,
    /// `None` while the drives are being read.
    disks: Option<Vec<Disk>>,
}

pub enum Outcome {
    Open,
    Closed,
    Picked(String),
}

impl Popup {
    pub fn new(ctx: &Ctx, monitor: &Monitor, anchor: PxRect) -> Result<Popup> {
        let surface = ctx.surface(Kind::Panel, popup_rect(monitor, anchor, WIDTH, ROW), monitor)?;
        Ok(Popup { surface, monitor: *monitor, anchor, disks: None })
    }

    pub fn id(&self) -> SurfaceId {
        self.surface.id()
    }

    pub fn show(&mut self, disks: Vec<Disk>) {
        self.disks = Some(disks);
        self.draw();
    }

    pub fn draw(&mut self) {
        let disks = self.disks.as_deref();
        self.surface.set_rect(popup_rect(&self.monitor, self.anchor, WIDTH, height(disks)));
        self.surface.draw(|c| paint(disks, c));
    }

    pub fn input(&mut self, input: &Input) -> Outcome {
        match *input {
            Input::Blur | Input::Key { vk: 0x1B, .. } => return Outcome::Closed,
            Input::Click { id, .. } => {
                let disk = self.disks.as_ref().and_then(|d| d.get(id as usize));
                return disk.map_or(Outcome::Open, |d| Outcome::Picked(d.root.clone()));
            }
            Input::Hover(_) => self.draw(),
            _ => {}
        }
        Outcome::Open
    }
}

pub fn height(disks: Option<&[Disk]>) -> f32 {
    2.0 * EDGE + disks.map_or(1, |d| d.len().max(1)) as f32 * ROW
}

pub fn paint(disks: Option<&[Disk]>, c: &Canvas) {
    c.panel();
    let mut r = c.bounds().inset(EDGE, EDGE);
    let small = Style::new(12.0, SUBTEXT0);
    let disks = match disks {
        None => return c.text("Reading drives…", r, small.center()),
        Some([]) => return c.text("No drives", r, small.center()),
        Some(disks) => disks,
    };
    for (i, disk) in disks.iter().enumerate() {
        let row = r.take_top(ROW);
        c.button(i as Id, row);
        let mut inside = row.inset(10.0, 8.0);
        let mut line = inside.take_top(20.0);
        let free = format!("{} free", size(disk.free));
        c.text(&free, line.take_right(c.measure(&free, &small) + 8.0), small.right());
        let letter = disk.root.trim_end_matches('\\');
        let name = if disk.label.is_empty() { letter.to_string() } else { format!("{letter}  {}", disk.label) };
        c.text(&name, line, Style::new(13.0, TEXT));

        let track = inside.take_bottom(6.0);
        let used = if disk.total == 0 { 0.0 } else { 1.0 - disk.free.min(disk.total) as f32 / disk.total as f32 };
        c.fill(track, 3.0, SURFACE1);
        let color = if used >= NEARLY_FULL { RED } else { YELLOW };
        c.fill(Rect { w: (track.w * used).max(6.0), ..track }, 3.0, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_fit_the_popup() {
        let disk = |root: &str, total, free| Disk { root: root.into(), label: String::new(), total, free };
        // One without a size, and one with more free than there is, as quotas can report.
        let disks = [disk("C:\\", 100, 5), disk("D:\\", 0, 0), disk("E:\\", 10, 20)];
        let h = height(Some(&disks));
        let (_, hits) = cc_core::shot::render(WIDTH, h, 1.0, None, |c| paint(Some(&disks), c)).unwrap();
        assert_eq!(hits.iter().map(|h| h.0).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(hits[2].1.bottom(), h - EDGE);
        assert_eq!(height(None), height(Some(&[])));
    }
}
