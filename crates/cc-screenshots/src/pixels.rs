//! Rectangles on the desktop, and copying pixels between pictures of it. All pictures are BGRA from the top left.

use cc_core::theme::ACCENT;
use cc_core::{Image, PxRect};

/// Lines around the picked area, just outside it.
pub const FRAME: i32 = 2;
/// The frame, as it is in memory.
const LINE: [u8; 4] = [byte(ACCENT.b), byte(ACCENT.g), byte(ACCENT.r), 255];

const fn byte(part: f32) -> u8 {
    (part * 255.0 + 0.5) as u8
}

pub fn overlap(a: PxRect, b: PxRect) -> Option<PxRect> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (w, h) = (a.right().min(b.right()) - x, a.bottom().min(b.bottom()) - y);
    (w > 0 && h > 0).then_some(PxRect::new(x, y, w, h))
}

/// The smallest rectangle around all of `rects`.
pub fn around(rects: impl IntoIterator<Item = PxRect>) -> Option<PxRect> {
    rects.into_iter().reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        PxRect::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
    })
}

pub fn grown(r: PxRect, by: i32) -> PxRect {
    PxRect::new(r.x - by, r.y - by, r.w + 2 * by, r.h + 2 * by)
}

fn row(rect: PxRect, part: PxRect, y: i32) -> std::ops::Range<usize> {
    let start = ((y - rect.y) as usize * rect.w as usize + (part.x - rect.x) as usize) * 4;
    start..start + part.w as usize * 4
}

/// Copies what two pictures have in common. The rectangles say where on the desktop each one is.
pub fn copy(to: &mut [u8], to_rect: PxRect, from: &[u8], from_rect: PxRect) {
    let Some(part) = overlap(to_rect, from_rect) else { return };
    for y in part.y..part.bottom() {
        if let (Some(to), Some(from)) = (to.get_mut(row(to_rect, part, y)), from.get(row(from_rect, part, y))) {
            to.copy_from_slice(from);
        }
    }
}

/// GDI leaves the alpha at zero, which would make the picture see-through.
pub fn make_solid(bytes: &mut [u8]) {
    for p in bytes.as_chunks_mut::<4>().0 {
        p[3] = 255;
    }
}

/// Draws the frozen screen darker, except for `picked`, which gets a frame. Only inside `changed`, which like the
/// others is a place on the desktop. `to` and `from` both show `rect`.
pub fn show(to: &mut [u8], from: &[u8], rect: PxRect, picked: PxRect, changed: PxRect) {
    let Some(part) = overlap(rect, changed) else { return };
    let framed = grown(picked, FRAME);
    for y in part.y..part.bottom() {
        let at = row(rect, part, y);
        let (Some(to), Some(from)) = (to.get_mut(at.clone()), from.get(at)) else { return };
        let (to, from) = (to.as_chunks_mut::<4>().0, from.as_chunks::<4>().0);
        // Columns of this row up to which it is dark, line, clear, line and dark again.
        let end = |x: i32| (x - part.x).clamp(0, part.w) as usize;
        let inside = y >= picked.y && y < picked.bottom();
        let on_frame = y >= framed.y && y < framed.bottom();
        let (a, d) = if on_frame { (end(framed.x), end(framed.right())) } else { (to.len(), to.len()) };
        let (b, c) = if inside { (end(picked.x), end(picked.right())) } else { (d, d) };
        for i in (0..a).chain(d..to.len()) {
            to[i] = darker(from[i]);
        }
        for i in (a..b).chain(c..d) {
            to[i] = LINE;
        }
        to[b..c].copy_from_slice(&from[b..c]);
    }
}

/// Five eighths as bright.
fn darker(p: [u8; 4]) -> [u8; 4] {
    let p = u32::from_le_bytes(p);
    (0xff00_0000 | (((p >> 1) & 0x007f_7f7f) + ((p >> 3) & 0x001f_1f1f))).to_le_bytes()
}

/// A small copy that fits into `most_w` by `most_h`. Looks at no more than 16 pixels for each new one.
pub fn thumb(bytes: &[u8], w: i32, h: i32, most_w: i32, most_h: i32) -> Option<Image> {
    if w <= 0 || h <= 0 || bytes.len() != w as usize * h as usize * 4 {
        return None;
    }
    let scale = (most_w as f32 / w as f32).min(most_h as f32 / h as f32).min(1.0);
    let side = |n: i32| ((n as f32 * scale).round() as i32).max(1);
    let (tw, th) = (side(w), side(h));
    let pixels = bytes.as_chunks::<4>().0;
    // Four places in what one new pixel covers.
    let places = |i: i32, n: i32, of: i32| {
        [1, 3, 5, 7].map(|eighth| ((i as i64 * 8 + eighth) * of as i64 / (n as i64 * 8)).min(of as i64 - 1) as usize)
    };
    let mut bgra = Vec::with_capacity((tw * th * 4) as usize);
    for y in 0..th {
        let rows = places(y, th, h);
        for x in 0..tw {
            let mut sum = [0u32; 4];
            for column in places(x, tw, w) {
                for row in rows {
                    let p = pixels[row * w as usize + column];
                    sum.iter_mut().zip(p).for_each(|(s, v)| *s += u32::from(v));
                }
            }
            bgra.extend(sum.map(|s| ((s + 8) / 16) as u8));
        }
    }
    Some(Image { w: tw as u32, h: th as u32, bgra })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture where every pixel says where on the desktop it is.
    fn marked(r: PxRect) -> Vec<u8> {
        let pixel = |x: i32, y: i32| [(x & 0xff) as u8, (y & 0xff) as u8, 7, 255];
        (r.y..r.bottom()).flat_map(|y| (r.x..r.right()).flat_map(move |x| pixel(x, y))).collect()
    }

    #[test]
    fn copies_only_what_both_have() {
        // Two monitors, one of them above and left of the main one, and an area across both.
        let (main, side) = (PxRect::new(0, 0, 20, 10), PxRect::new(-10, -4, 10, 12));
        let area = PxRect::new(-3, -6, 8, 9);
        let mut out = vec![0; (area.w * area.h * 4) as usize];
        for r in [main, side] {
            copy(&mut out, area, &marked(r), r);
        }
        let expected = marked(area);
        for (i, (p, e)) in out.as_chunks::<4>().0.iter().zip(expected.as_chunks::<4>().0).enumerate() {
            let (x, y) = (area.x + i as i32 % area.w, area.y + i as i32 / area.w);
            let on = |r: PxRect| overlap(r, PxRect::new(x, y, 1, 1)).is_some();
            assert_eq!(*p, if on(main) || on(side) { *e } else { [0; 4] }, "{x},{y}");
        }
        copy(&mut out, area, &marked(main), PxRect::new(100, 100, 20, 10));
    }

    #[test]
    fn the_picked_area_stays_clear_inside_its_frame() {
        let rect = PxRect::new(-5, 3, 30, 20);
        let from = marked(rect);
        for picked in [
            PxRect::new(2, 8, 6, 5),
            PxRect::new(-5, 3, 30, 20),
            PxRect::new(-50, 0, 60, 9),
            PxRect::new(20, 20, 90, 90),
            PxRect::new(100, 100, 5, 5),
        ] {
            let mut to = vec![0; from.len()];
            show(&mut to, &from, rect, picked, rect);
            for (i, (p, f)) in to.as_chunks::<4>().0.iter().zip(from.as_chunks::<4>().0).enumerate() {
                let at = PxRect::new(rect.x + i as i32 % rect.w, rect.y + i as i32 / rect.w, 1, 1);
                let expected = if overlap(at, picked).is_some() {
                    *f
                } else if overlap(at, grown(picked, FRAME)).is_some() {
                    LINE
                } else {
                    darker(*f)
                };
                assert_eq!(*p, expected, "{picked:?} at {at:?}");
            }
        }
    }

    #[test]
    fn only_the_changed_part_is_touched() {
        let rect = PxRect::new(0, 0, 10, 10);
        let from = marked(rect);
        let mut to = vec![0; from.len()];
        show(&mut to, &from, rect, PxRect::new(0, 0, 3, 3), PxRect::new(8, 8, 5, 5));
        assert_eq!(to.as_chunks::<4>().0.iter().filter(|p| p[3] != 0).count(), 4);
    }

    #[test]
    fn darker_keeps_the_picture_solid() {
        assert_eq!(darker([255, 128, 0, 255]), [158, 80, 0, 255]);
    }

    #[test]
    fn small_copies_keep_the_shape() {
        let grey = vec![100u8; 400 * 100 * 4];
        let t = thumb(&grey, 400, 100, 80, 48).unwrap();
        assert_eq!((t.w, t.h, t.bgra.len()), (80, 20, 80 * 20 * 4));
        assert!(t.bgra.iter().all(|&v| v == 100));
        let t = thumb(&[9; 4 * 6], 2, 3, 80, 48).unwrap();
        assert_eq!((t.w, t.h), (2, 3), "never enlarged");
        assert_eq!(thumb(&vec![1; 4 * 5000], 5000, 1, 80, 48).map(|t| (t.w, t.h)), Some((80, 1)));
        assert_eq!(thumb(&[0; 3], 1, 1, 80, 48), None);
    }

    #[test]
    fn areas() {
        let (a, b) = (PxRect::new(0, 0, 10, 10), PxRect::new(-5, 20, 5, 5));
        assert_eq!(overlap(a, b), None);
        assert_eq!(around([a, b]), Some(PxRect::new(-5, 0, 15, 25)));
        assert_eq!(around([]), None);
    }
}
