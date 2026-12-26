//! Icons of the windows, loaded away from the UI thread.

use crate::list::IconKey;
use cc_apps::App;
use cc_core::{Bitmap, Image, log};
use std::collections::HashMap;

pub struct Job {
    pub key: IconKey,
    pub app: Option<App>,
    pub window: isize,
}

pub struct Loaded {
    px: u32,
    images: Vec<(IconKey, Option<Image>)>,
}

/// Blocks, for a worker.
pub fn load(jobs: Vec<Job>, px: u32) -> Loaded {
    let find = |job: &Job| {
        let known = job.app.as_ref().and_then(|app| cc_apps::icon(app, px));
        known.or_else(|| cc_wins::icon(job.window, px)).map(|image| image.shrink(px))
    };
    Loaded { px, images: jobs.into_iter().map(|job| (find(&job), job.key)).map(|(image, key)| (key, image)).collect() }
}

/// Icons of one size, never more than there are windows. `None` while loading and if there is none.
#[derive(Default)]
pub struct Icons {
    pub px: u32,
    known: HashMap<IconKey, Option<Bitmap>>,
}

impl Icons {
    pub fn new(px: u32) -> Icons {
        Icons { px, known: HashMap::new() }
    }

    pub fn get(&self, key: &IconKey) -> Option<Bitmap> {
        self.known.get(key).cloned().flatten()
    }

    /// Whether it has to be loaded, which is then taken as started.
    pub fn wants(&mut self, key: &IconKey) -> bool {
        let new = !self.known.contains_key(key);
        if new {
            self.known.insert(key.clone(), None);
        }
        new
    }

    /// False if none of them is wanted here.
    pub fn add(&mut self, loaded: &Loaded) -> bool {
        if loaded.px != self.px {
            return false;
        }
        for (key, image) in &loaded.images {
            if let (Some(place), Some(image)) = (self.known.get_mut(key), image) {
                *place = Bitmap::new(image).inspect_err(|e| log!("icon: {e}")).ok();
            }
        }
        true
    }

    pub fn keep(&mut self, wanted: impl Fn(&IconKey) -> bool) {
        self.known.retain(|key, _| wanted(key));
    }
}
