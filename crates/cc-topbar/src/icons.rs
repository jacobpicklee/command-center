//! Pictures on the bar: scaled once, and compared cheaply.

use cc_core::{Bitmap, Image};
use std::hash::{DefaultHasher, Hash, Hasher};

/// A picture on the bar. Two are equal if they were made from the same pixels.
#[derive(Clone, Default)]
pub struct Icon {
    stamp: u64,
    pub bitmap: Option<Bitmap>,
    /// Nearly all white, so it needs something dark behind it on a light bar.
    pub pale: bool,
}

impl PartialEq for Icon {
    fn eq(&self, other: &Icon) -> bool {
        self.stamp == other.stamp
    }
}

impl Icon {
    /// Scaled to a `px` square.
    pub fn new(image: &Image, px: u32) -> Icon {
        let small = image.fit(px);
        Icon {
            stamp: stamp(image),
            pale: small.as_ref().is_some_and(pale),
            bitmap: small.and_then(|i| Bitmap::new(&i).ok()),
        }
    }

    /// The same with the corners cut off. `radius` is in pixels of the result.
    pub fn rounded(image: &Image, px: u32, radius: f32) -> Icon {
        let Some(mut small) = image.fit(px) else { return Icon::default() };
        small.round(radius);
        Icon::new(&small, px)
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

/// Whether at least four fifths of what can be seen is white or close to it.
fn pale(image: &Image) -> bool {
    let (mut all, mut light) = (0, 0);
    for p in image.bgra.as_chunks::<4>().0 {
        let alpha = p[3] as u32;
        all += alpha;
        // The colours are premultiplied.
        if p[..3].iter().all(|c| *c as u32 * 255 >= alpha * 215) {
            light += alpha;
        }
    }
    all > 0 && light * 5 >= all * 4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_white_icons_are_pale() {
        // `dark` of ten pixels in the colour, the others in half see-through white, which is premultiplied.
        let icon = |dark: usize, color: [u8; 4]| {
            let bgra = [color.repeat(dark), [128u8; 4].repeat(10 - dark), vec![0; 40]].concat();
            pale(&Image { w: 10, h: 2, bgra })
        };
        assert!(icon(0, [0; 4]), "white");
        assert!(icon(1, [0, 0, 200, 255]), "white with a red dot");
        assert!(!icon(5, [40, 40, 40, 255]), "half dark");
        assert!(!icon(10, [0, 200, 255, 255]), "yellow");
        assert!(!pale(&Image { w: 1, h: 1, bgra: vec![0; 4] }), "nothing to see");
    }
}
