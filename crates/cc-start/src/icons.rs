//! App icons: asked for only while on screen, loaded in short bursts off the UI thread.

use cc_apps::App;
use cc_core::{Bitmap, Image};
use std::time::{Duration, Instant};

use crate::model::Entry;

/// The most bitmaps kept while the panel is open, about 1 MB at 200%.
pub const LIMIT: usize = 96;
/// A worker hands back what it has after this long, so icons appear a screenful at a time.
const BURST: Duration = Duration::from_millis(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// The pinned grid.
    Large,
    /// The list.
    Small,
}

impl Size {
    pub fn logical(self) -> f32 {
        match self {
            Size::Large => 32.0,
            Size::Small => 24.0,
        }
    }
    fn bit(self) -> u8 {
        match self {
            Size::Large => 1,
            Size::Small => 2,
        }
    }
}

pub struct Job {
    pub app: App,
    pub size: Size,
    pub px: u32,
}

pub struct Loaded {
    pub id: String,
    pub size: Size,
    pub image: Option<Image>,
}

/// The jobs not asked for yet, out of what is on screen.
pub fn missing(apps: &[Entry], on_screen: &[(usize, Size)]) -> Vec<(usize, Size)> {
    let asked = |&(app, size): &(usize, Size)| apps.get(app).is_some_and(|a| a.tried & size.bit() == 0);
    on_screen.iter().copied().filter(asked).collect()
}

/// Runs on a worker. Whatever does not fit in one burst is dropped, and asked for again if still on screen.
pub fn load(jobs: Vec<Job>, icon: impl Fn(&App, u32) -> Option<Image>) -> Vec<Loaded> {
    let start = Instant::now();
    let mut done = Vec::new();
    for job in jobs {
        done.push(Loaded { image: icon(&job.app, job.px), id: job.app.id, size: job.size });
        if start.elapsed() >= BURST {
            break;
        }
    }
    done
}

/// Puts loaded icons on their apps.
pub fn store(apps: &mut [Entry], loaded: Vec<Loaded>) {
    for Loaded { id, size, image } in loaded {
        let Some(app) = apps.iter_mut().find(|a| a.id == id) else { continue };
        app.tried |= size.bit();
        let bitmap = image.and_then(|i| Bitmap::new(&i).ok());
        match size {
            Size::Large => app.large = bitmap,
            Size::Small => app.small = bitmap,
        }
    }
}

/// Keeps no more than `LIMIT` bitmaps: once over, everything off screen goes.
pub fn trim(apps: &mut [Entry], on_screen: &[(usize, Size)]) {
    let held = apps.iter().map(|a| a.large.is_some() as usize + a.small.is_some() as usize).sum::<usize>();
    if held <= LIMIT {
        return;
    }
    for (i, app) in apps.iter_mut().enumerate() {
        for size in [Size::Large, Size::Small] {
            if on_screen.contains(&(i, size)) {
                continue;
            }
            let slot = match size {
                Size::Large => &mut app.large,
                Size::Small => &mut app.small,
            };
            if slot.take().is_some() {
                app.tried &= !size.bit();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_apps::AppKind;

    fn job(id: &str) -> Job {
        let app = App { id: id.into(), name: id.into(), exe: None, kind: AppKind::Shell };
        Job { app, size: Size::Small, px: 1 }
    }
    fn pixel() -> Option<Image> {
        Some(Image { w: 1, h: 1, bgra: vec![255; 4] })
    }

    #[test]
    fn asks_once_per_size() {
        let mut apps = vec![Entry::new("a", "A"), Entry::new("b", "B")];
        let screen = [(0, Size::Large), (0, Size::Small), (1, Size::Small), (9, Size::Small)];
        assert_eq!(missing(&apps, &screen), screen[..3]);
        store(&mut apps, vec![Loaded { id: "a".into(), size: Size::Small, image: None }]);
        assert_eq!(missing(&apps, &screen), [(0, Size::Large), (1, Size::Small)]);
    }

    #[test]
    fn a_burst_ends_early_when_icons_are_slow() {
        let done = load(vec![job("a"), job("b"), job("c")], |_, _| pixel());
        assert_eq!(done.len(), 3);
        let slow = |_: &App, _| {
            std::thread::sleep(BURST);
            pixel()
        };
        assert_eq!(load(vec![job("a"), job("b")], slow).len(), 1);
    }

    #[test]
    fn holds_a_bounded_number_of_bitmaps() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
        let mut apps: Vec<Entry> = (0..LIMIT + 5).map(|i| Entry::new(i.to_string(), "x")).collect();
        let loaded = (0..apps.len()).map(|i| Loaded { id: i.to_string(), size: Size::Small, image: pixel() });
        let loaded: Vec<Loaded> = loaded.collect();
        store(&mut apps, loaded);
        let screen = [(3, Size::Small), (4, Size::Small)];
        trim(&mut apps, &screen);
        assert_eq!(apps.iter().filter(|a| a.small.is_some()).count(), 2);
        assert!(apps[3].small.is_some() && apps[0].small.is_none());
        // What was dropped can be asked for again.
        assert_eq!(missing(&apps, &[(0, Size::Small), (3, Size::Small)]), [(0, Size::Small)]);
    }
}
