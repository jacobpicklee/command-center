//! Pictures on the bar: scaled once, and compared cheaply.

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
        Icon { stamp: stamp(image), bitmap: image.fit(px).and_then(|i| Bitmap::new(&i).ok()) }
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
