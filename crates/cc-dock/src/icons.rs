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
        known.or_else(|| job.window.and_then(|w| cc_wins::icon(w, px))).map(|image| image.shrink(px))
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

#[cfg(test)]
mod tests {
    use super::*;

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
