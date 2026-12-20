//! Small pictures: scaling them once, and comparing them cheaply.

use cc_core::{Bitmap, Image};
use std::hash::{DefaultHasher, Hash, Hasher};

/// A picture on the bar. Two are equal if they were made from the same pixels.
#[derive(Clone, Default)]
pub struct Icon {
    stamp: u64,
    pub bitmap: Option<Bitmap>,
}

impl PartialEq for Icon {
    fn eq(&self, other: &Icon) -> bool {
        self.stamp == other.stamp
    }
}

impl Icon {
    /// Scaled to a `px` square.
    pub fn new(image: &Image, px: u32) -> Icon {
        Icon { stamp: stamp(image), bitmap: fit(image, px).and_then(|i| Bitmap::new(&i).ok()) }
    }

    pub fn is_from(&self, image: &Image) -> bool {
        self.stamp == stamp(image)
    }
}

fn stamp(image: &Image) -> u64 {
    let mut hasher = DefaultHasher::new();
    (image.w, image.h, &image.bgra).hash(&mut hasher);
    hasher.finish()
}

/// Fits `src` into a `px` square, keeping its shape. Every new pixel is the average of the area it covers,
/// which keeps thin lines that Direct2D's filter would skip.
pub fn fit(src: &Image, px: u32) -> Option<Image> {
    let longest = src.w.max(src.h);
    if src.w == 0 || src.h == 0 || px == 0 || src.bgra.len() != (src.w * src.h * 4) as usize {
        return None;
    }
    if src.w == px && src.h == px {
        return Some(src.clone());
    }
    let step = longest as f32 / px as f32;
    // Where the square starts in the source, with the picture in its middle.
    let (left, top) = ((src.w as f32 - longest as f32) / 2.0, (src.h as f32 - longest as f32) / 2.0);
    let columns: Vec<Vec<(usize, f32)>> = (0..px).map(|i| covered(left + i as f32 * step, step, src.w)).collect();
    let mut bgra = Vec::with_capacity((px * px * 4) as usize);
    for y in 0..px {
        let rows = covered(top + y as f32 * step, step, src.h);
        for column in &columns {
            let mut sum = [0.0f32; 4];
            for &(sy, wy) in &rows {
                for &(sx, wx) in column {
                    let at = (sy * src.w as usize + sx) * 4;
                    for (s, &v) in sum.iter_mut().zip(&src.bgra[at..at + 4]) {
                        *s += f32::from(v) * wx * wy;
                    }
                }
            }
            bgra.extend(sum.map(|s| (s / (step * step)).round() as u8));
        }
    }
    Some(Image { w: px, h: px, bgra })
}

/// The source pixels under `from..from + length`, each with how much of it is covered.
fn covered(from: f32, length: f32, count: u32) -> Vec<(usize, f32)> {
    let to = from + length;
    let pixels = from.floor().max(0.0) as u32..(to.ceil().max(0.0) as u32).min(count);
    let part = |i: u32| (to.min(i as f32 + 1.0) - from.max(i as f32)).max(0.0);
    pixels.map(|i| (i as usize, part(i))).filter(|p| p.1 > 0.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [0, 0, 255, 255];

    #[test]
    fn any_size_becomes_the_wanted_square() {
        for size in [1, 15, 16, 20, 24, 32, 48, 64, 256] {
            let image = Image { w: size, h: size, bgra: RED.repeat((size * size) as usize) };
            let small = fit(&image, 16).unwrap();
            assert_eq!((small.w, small.h), (16, 16));
            assert!(small.bgra.as_chunks::<4>().0.iter().all(|p| *p == RED), "{size}: an even colour stays even");
        }
    }

    #[test]
    fn pixels_are_averaged() {
        let half = Image { w: 2, h: 2, bgra: [RED, [0; 4], RED, [0; 4]].concat() };
        assert_eq!(fit(&half, 1).unwrap().bgra, [0, 0, 128, 128]);
    }

    #[test]
    fn a_wide_picture_is_centred() {
        let wide = Image { w: 4, h: 2, bgra: RED.repeat(8) };
        let out = fit(&wide, 4).unwrap().bgra;
        assert_eq!(out, [vec![0; 16], RED.repeat(8), vec![0; 16]].concat());
    }

    #[test]
    fn broken_pictures_are_refused() {
        assert!(fit(&Image { w: 0, h: 0, bgra: vec![] }, 16).is_none());
        assert!(fit(&Image { w: 4, h: 4, bgra: vec![0; 8] }, 16).is_none());
    }
}
