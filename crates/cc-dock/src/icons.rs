//! Icons for what is on the dock, loaded away from the UI thread.

use crate::model::Key;
use crate::view::Icon;
use cc_apps::App;
use cc_base::no_panic;
use cc_core::{Bitmap, Image, log};
use std::collections::HashMap;

/// Where to look for one app's icon: the catalog if it knows the app, else one of its windows.
pub struct Job {
    pub key: Key,
    pub app: Option<App>,
    pub window: Option<isize>,
}

pub type Loaded = Vec<(Key, Option<Image>)>;

/// Blocks, for a worker.
pub fn load(jobs: Vec<Job>, px: u32) -> Loaded {
    let find = |job: &Job| {
        let known = job.app.as_ref().and_then(|app| cc_apps::icon(app, px));
        known.or_else(|| job.window.and_then(|w| cc_wins::icon(w, px))).map(|image| shrink(image, px))
    };
    jobs.into_iter().map(|job| (no_panic(None, || find(&job)), job.key)).map(|(image, key)| (key, image)).collect()
}

#[derive(Default)]
pub struct Icons {
    /// Never more than what is on the dock. The window is the one that was asked, in case it has no icon.
    known: HashMap<Key, (Icon, Option<isize>)>,
}

impl Icons {
    pub fn get(&self, key: &Key) -> Icon {
        self.known.get(key).map_or(Icon::Loading, |(icon, _)| icon.clone())
    }

    /// Whether it has to be loaded, which is then taken as started. An app without an icon gets another
    /// chance when it has another first window.
    pub fn wants(&mut self, key: &Key, window: Option<isize>) -> bool {
        match self.known.get(key) {
            None => {}
            Some((Icon::Absent, asked)) if *asked != window => {}
            _ => return false,
        }
        self.known.insert(key.clone(), (Icon::Loading, window));
        true
    }

    pub fn add(&mut self, loaded: Loaded) {
        for (key, image) in loaded {
            // Not there any more: the app has left the dock.
            if let Some((icon, _)) = self.known.get_mut(&key) {
                *icon = match image.map(|i| Bitmap::new(&i)) {
                    Some(Ok(bitmap)) => Icon::Ready(bitmap),
                    Some(Err(e)) => {
                        log!("icon: {e}");
                        Icon::Absent
                    }
                    None => Icon::Absent,
                };
            }
        }
    }

    pub fn keep(&mut self, on_dock: impl Fn(&Key) -> bool) {
        self.known.retain(|key, _| on_dock(key));
    }

    pub fn clear(&mut self) {
        self.known.clear();
    }

    /// Looks again for icons that were not found.
    pub fn retry(&mut self) {
        self.known.retain(|_, (icon, _)| !matches!(icon, Icon::Absent));
    }
}

/// Windows hand out icons of up to 256 px. Averaging here looks better than letting Direct2D skip
/// pixels, and keeps only what is shown.
fn shrink(image: Image, px: u32) -> Image {
    let longest = image.w.max(image.h);
    if longest <= px || px == 0 || image.bgra.len() != (image.w * image.h * 4) as usize {
        return image;
    }
    let scale = longest as f32 / px as f32;
    let size = |side: u32| ((side as f32 / scale).round() as u32).max(1);
    let (w, h) = (size(image.w), size(image.h));
    let across: Vec<_> = (0..w).map(|x| cover(x, w, image.w)).collect();
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let down = cover(y, h, image.h);
        for columns in &across {
            let (mut sum, mut total) = ([0.0f32; 4], 0.0);
            for &(sy, wy) in &down {
                for &(sx, wx) in columns {
                    let at = ((sy * image.w + sx) * 4) as usize;
                    for (s, v) in sum.iter_mut().zip(&image.bgra[at..at + 4]) {
                        *s += *v as f32 * wx * wy;
                    }
                    total += wx * wy;
                }
            }
            bgra.extend(sum.map(|s| (s / total).round() as u8));
        }
    }
    Image { w, h, bgra }
}

/// The source pixels under pixel `i` of `n`, and how much of each.
fn cover(i: u32, n: u32, from: u32) -> Vec<(u32, f32)> {
    let scale = from as f32 / n as f32;
    let (start, end) = (i as f32 * scale, ((i + 1) as f32 * scale).min(from as f32));
    (start as u32..(end.ceil() as u32).min(from))
        .map(|p| (p, end.min(p as f32 + 1.0) - start.max(p as f32)))
        .filter(|(_, weight)| *weight > 0.0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinking_averages_and_keeps_the_shape() {
        let image = |w: u32, h: u32, f: fn(u32) -> u8| Image { w, h, bgra: (0..w * h * 4).map(|i| f(i / 4)).collect() };
        let half = shrink(image(4, 4, |p| if p % 2 == 0 { 200 } else { 100 }), 2);
        assert_eq!((half.w, half.h), (2, 2));
        assert!(half.bgra.iter().all(|&v| v == 150), "{:?}", half.bgra);
        let odd = shrink(image(32, 32, |_| 77), 24);
        assert_eq!((odd.w, odd.h, odd.bgra.len()), (24, 24, 24 * 24 * 4));
        assert!(odd.bgra.iter().all(|&v| v == 77));
        let wide = shrink(image(256, 100, |_| 255), 24);
        assert_eq!((wide.w, wide.h), (24, 9));
        assert_eq!(shrink(image(16, 16, |_| 1), 24).w, 16, "never enlarged");
    }

    #[test]
    fn each_icon_is_asked_for_once() {
        let mut icons = Icons::default();
        let key = Key::Other("a".into());
        assert!(icons.wants(&key, Some(1)));
        assert!(!icons.wants(&key, Some(2)), "still loading");
        icons.add(vec![(key.clone(), None), (Key::Other("left the dock".into()), None)]);
        assert_eq!(icons.known.len(), 1);
        assert!(!icons.wants(&key, Some(1)));
        assert!(icons.wants(&key, Some(2)), "another window may have one");
        icons.keep(|_| false);
        assert!(icons.wants(&key, Some(2)));
    }
}
