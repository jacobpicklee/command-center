use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

/// A rectangle inside a surface, in logical pixels (96 per inch) from its top left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn inset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, (self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0))
    }
    /// A `w` by `h` box in the middle, on whole pixels so it stays sharp.
    pub fn center(&self, w: f32, h: f32) -> Rect {
        Rect::new((self.x + (self.w - w) / 2.0).round(), (self.y + (self.h - h) / 2.0).round(), w, h)
    }
    /// Takes `w` off the left side and returns it.
    pub fn take_left(&mut self, w: f32) -> Rect {
        let w = w.min(self.w);
        let part = Rect::new(self.x, self.y, w, self.h);
        self.x += w;
        self.w -= w;
        part
    }
    pub fn take_right(&mut self, w: f32) -> Rect {
        let w = w.min(self.w);
        self.w -= w;
        Rect::new(self.x + self.w, self.y, w, self.h)
    }
    pub fn take_top(&mut self, h: f32) -> Rect {
        let h = h.min(self.h);
        let part = Rect::new(self.x, self.y, self.w, h);
        self.y += h;
        self.h -= h;
        part
    }
    pub fn take_bottom(&mut self, h: f32) -> Rect {
        let h = h.min(self.h);
        self.h -= h;
        Rect::new(self.x, self.y + self.h, self.w, h)
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        Rect::new(x, y, (self.right().min(o.right()) - x).max(0.0), (self.bottom().min(o.bottom()) - y).max(0.0))
    }
    pub(crate) fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }
}

/// A rectangle on the desktop, in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PxRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl PxRect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> PxRect {
        PxRect { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
}

impl From<RECT> for PxRect {
    fn from(r: RECT) -> PxRect {
        PxRect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
    }
}

impl From<PxRect> for RECT {
    fn from(r: PxRect) -> RECT {
        RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taking_sides_shrinks_the_rest() {
        let mut r = Rect::new(0.0, 0.0, 100.0, 40.0);
        assert_eq!(r.take_left(30.0), Rect::new(0.0, 0.0, 30.0, 40.0));
        assert_eq!(r.take_right(20.0), Rect::new(80.0, 0.0, 20.0, 40.0));
        assert_eq!(r, Rect::new(30.0, 0.0, 50.0, 40.0));
        assert_eq!(r.take_top(100.0).h, 40.0);
        assert_eq!(r.h, 0.0);
    }

    #[test]
    fn intersect_never_goes_negative() {
        let r = Rect::new(0.0, 0.0, 10.0, 10.0).intersect(&Rect::new(20.0, 20.0, 5.0, 5.0));
        assert_eq!((r.w, r.h), (0.0, 0.0));
    }
}
