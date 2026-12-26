//! Which area the user is picking, from the pointer alone. Places are physical pixels on the desktop.

use crate::pixels::{around, overlap};
use cc_core::PxRect;

/// Moving less than this with the button held is still a click.
const DRAG: i32 = 4;

type Point = (i32, i32);

pub struct Pick {
    monitors: Vec<PxRect>,
    /// From front to back.
    windows: Vec<PxRect>,
    pointer: Point,
    /// Where the button went down.
    from: Option<Point>,
    dragging: bool,
}

impl Pick {
    pub fn new(monitors: Vec<PxRect>, windows: Vec<PxRect>, pointer: Point) -> Pick {
        Pick { monitors, windows, pointer, from: None, dragging: false }
    }

    pub fn press(&mut self, at: Point) {
        (self.pointer, self.from, self.dragging) = (at, Some(at), false);
    }

    pub fn move_to(&mut self, at: Point) {
        self.pointer = at;
        if let Some(from) = self.from {
            self.dragging |= (at.0 - from.0).abs().max((at.1 - from.1).abs()) >= DRAG;
        }
    }

    /// The area that is picked, if the button had gone down here.
    pub fn release(&mut self, at: Point) -> Option<PxRect> {
        self.move_to(at);
        let area = self.area();
        self.from.take().map(|_| area)
    }

    pub fn pointer(&self) -> Point {
        self.pointer
    }

    pub fn dragging(&self) -> bool {
        self.dragging
    }

    /// What letting go now would take: what is dragged over, or the window under the pointer, or its monitor.
    pub fn area(&self) -> PxRect {
        let desktop = around(self.monitors.iter().copied()).unwrap_or_default();
        let ((x, y), from) = (self.pointer, self.from.filter(|_| self.dragging));
        if let Some((fx, fy)) = from {
            // With the pixels under both ends, or the last row and column of a screen could not be had.
            let area = PxRect::new(x.min(fx), y.min(fy), (x - fx).abs() + 1, (y - fy).abs() + 1);
            return overlap(area, desktop).unwrap_or(desktop);
        }
        let under = |r: &&PxRect| overlap(**r, PxRect::new(x, y, 1, 1)).is_some();
        let window = self.windows.iter().find(under).and_then(|w| overlap(*w, desktop));
        window.or_else(|| self.monitors.iter().find(under).copied()).unwrap_or(desktop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: PxRect = PxRect::new(0, 0, 2560, 1440);
    const TALL: PxRect = PxRect::new(2560, -81, 1080, 1920);
    const LEFT: PxRect = PxRect::new(-1920, 200, 1920, 1080);

    fn pick() -> Pick {
        let windows = vec![PxRect::new(100, 100, 400, 300), PxRect::new(-8, -8, 2576, 1456)];
        Pick::new(vec![MAIN, TALL, LEFT], windows, (150, 150))
    }

    #[test]
    fn a_click_takes_the_front_window_or_the_monitor() {
        let mut p = pick();
        assert_eq!(p.area(), PxRect::new(100, 100, 400, 300));
        p.press((2000, 1000));
        assert_eq!(p.release((2002, 1003)), Some(PxRect::new(-8, -8, 2576, 1456)), "a shaky hand still clicks");
        p.press((3000, -50));
        assert_eq!(p.release((3000, -50)), Some(TALL), "nothing there but the desktop");
    }

    #[test]
    fn windows_that_reach_off_the_desktop_are_cut() {
        let mut p = Pick::new(vec![MAIN], vec![PxRect::new(-8, -8, 2576, 1456)], (5, 5));
        p.press((5, 5));
        assert_eq!(p.release((5, 5)), Some(MAIN));
    }

    #[test]
    fn dragging_works_in_every_direction_and_across_monitors() {
        let mut p = pick();
        p.press((10, 300));
        p.move_to((-20, 250));
        assert!(p.dragging());
        assert_eq!(p.area(), PxRect::new(-20, 250, 31, 51));
        assert_eq!(p.release((3639, 1838)), Some(PxRect::new(10, 300, 3630, 1539)), "down to the last pixel");
        assert!(p.release((0, 0)).is_none(), "nothing was pressed");
    }

    #[test]
    fn coming_back_to_the_start_is_still_a_drag() {
        let mut p = pick();
        p.press((500, 500));
        p.move_to((600, 600));
        assert_eq!(p.release((500, 500)), Some(PxRect::new(500, 500, 1, 1)));
        p.press((500, 500));
        assert!(!p.dragging(), "a new press starts over");
    }
}
