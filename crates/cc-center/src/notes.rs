//! The notifications as the panel needs them: short, grouped, and without those just closed.

use crate::locale::{self, Names};
use cc_core::Image;
use cc_notify::Note;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// How long a closed notification stays hidden while Windows still lists it. Reading the list takes
/// Windows most of a second, so an old list can arrive after the click. Later than this, closing has failed.
const GRACE: Duration = Duration::from_secs(5);

pub struct Item {
    /// Ours, for clickable areas. Stays the same while the notification exists.
    pub key: u32,
    pub id: u32,
    pub app: String,
    /// The sender's AUMID, often empty.
    pub source: String,
    pub title: String,
    pub body: String,
    pub attribution: String,
    pub time: SystemTime,
    /// Shared between notifications with the same picture.
    pub logo: Option<Arc<Image>>,
}

/// More than fits on the card only costs memory. Runs on the service's thread.
pub fn shorten(notes: Vec<Note>) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::with_capacity(notes.len());
    for note in notes {
        let mut lines = note.body.lines().map(str::trim).filter(|l| !l.is_empty());
        let title = note.title.trim();
        let title = if title.is_empty() { lines.next().unwrap_or_default() } else { title };
        let body = lines.collect::<Vec<_>>().join("\n");
        let logo = note.logo.map(|logo| {
            let same = items.iter().filter_map(|i| i.logo.as_ref()).find(|l| ***l == logo);
            same.cloned().unwrap_or_else(|| Arc::new(logo))
        });
        items.push(Item {
            key: 0,
            id: note.id,
            app: cut(&note.app, 60),
            title: cut(title, 160),
            body: cut(&body, 240),
            attribution: cut(&note.attribution, 60),
            source: note.aumid,
            time: note.time,
            logo,
        });
    }
    items
}

fn cut(text: &str, chars: usize) -> String {
    text.trim().chars().take(chars).collect()
}

#[derive(Default)]
pub struct Store {
    items: Vec<Item>,
    closed: Vec<(u32, Instant)>,
    last_key: u32,
}

impl Store {
    pub fn update(&mut self, mut new: Vec<Item>) {
        for item in &mut new {
            item.key = match self.items.iter().find(|i| i.id == item.id) {
                Some(known) => known.key,
                None => {
                    self.last_key += 1;
                    self.last_key
                }
            };
        }
        self.closed.retain(|(id, _)| new.iter().any(|i| i.id == *id));
        self.items = new;
    }

    /// Newest first.
    pub fn shown(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| !self.closed.iter().any(|(id, _)| *id == i.id))
    }

    pub fn count(&self) -> usize {
        self.shown().count()
    }

    /// The Windows id of a notification that is still shown.
    pub fn id_of(&self, key: u32) -> Option<u32> {
        self.shown().find(|i| i.key == key).map(|i| i.id)
    }

    /// Hides notifications until Windows has removed them.
    pub fn close(&mut self, ids: &[u32], now: Instant) {
        self.closed.extend(ids.iter().map(|&id| (id, now)));
    }

    /// Brings back what Windows did not remove.
    pub fn expire(&mut self, now: Instant) {
        self.closed.retain(|(_, at)| now.duration_since(*at) < GRACE);
    }
}

/// By app, the app with the newest notification first.
pub fn group<'a>(items: impl Iterator<Item = &'a Item>) -> Vec<Vec<&'a Item>> {
    let mut groups: Vec<Vec<&Item>> = Vec::new();
    for item in items {
        let same = |g: &&mut Vec<&Item>| g.first().is_some_and(|f| f.source == item.source && f.app == item.app);
        match groups.iter_mut().find(same) {
            Some(group) => group.push(item),
            None => groups.push(vec![item]),
        }
    }
    groups
}

/// "now", "5m", "3h", "2d", then the date.
pub fn age(time: SystemTime, now: SystemTime, names: &Names) -> String {
    let minutes = now.duration_since(time).map_or(0, |d| d.as_secs() / 60);
    match minutes {
        0 => "now".into(),
        1..60 => format!("{minutes}m"),
        60..1440 => format!("{}h", minutes / 60),
        1440..10080 => format!("{}d", minutes / 1440),
        _ => locale::date_of(time)
            .map(|d| format!("{} {}", d.day, names.short_months[(d.month as usize - 1) % 12]))
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u32, app: &str, title: &str, body: &str) -> Note {
        Note {
            id,
            app: app.into(),
            aumid: format!("{app}.id"),
            title: title.into(),
            body: body.into(),
            attribution: String::new(),
            time: SystemTime::UNIX_EPOCH,
            logo: None,
        }
    }
    fn list(ids: &[u32]) -> Vec<Item> {
        shorten(ids.iter().map(|&id| note(id, "App", "t", "")).collect())
    }
    fn ids(store: &Store) -> Vec<u32> {
        store.shown().map(|i| i.id).collect()
    }

    #[test]
    fn text_is_tidied_and_capped() {
        let notes = vec![note(1, "A", " ", "\n first \n\n second\n third"), note(2, "A", "t", &"ü".repeat(900))];
        let items = shorten(notes);
        assert_eq!((items[0].title.as_str(), items[0].body.as_str()), ("first", "second\nthird"));
        assert_eq!(items[1].body.chars().count(), 240);
    }

    #[test]
    fn equal_logos_are_shared() {
        let logo = |v| Some(Image { w: 1, h: 1, bgra: vec![v; 4] });
        let notes = [1, 2, 1].map(|v| Note { logo: logo(v), ..note(v as u32, "A", "t", "") });
        let items = shorten(notes.into());
        let at = |i: usize| items[i].logo.as_ref().unwrap();
        assert!(Arc::ptr_eq(at(0), at(2)) && !Arc::ptr_eq(at(0), at(1)));
    }

    #[test]
    fn groups_keep_the_newest_first() {
        let notes = [(1, "Mail"), (2, "Chat"), (3, "Mail"), (4, "Chat"), (5, "Cal")];
        let items = shorten(notes.map(|(id, app)| note(id, app, "t", "")).into());
        let groups: Vec<Vec<u32>> = group(items.iter()).iter().map(|g| g.iter().map(|i| i.id).collect()).collect();
        assert_eq!(groups, [vec![1, 3], vec![2, 4], vec![5]]);
    }

    #[test]
    fn keys_follow_their_notification() {
        let mut store = Store::default();
        store.update(list(&[8, 7]));
        let key = store.shown().last().unwrap().key;
        store.update(list(&[9, 8, 7]));
        assert_eq!(store.id_of(key), Some(7));
        store.update(list(&[9, 8]));
        assert_eq!(store.id_of(key), None);
        let keys: Vec<u32> = store.shown().map(|i| i.key).collect();
        assert_ne!(keys[0], keys[1]);
    }

    #[test]
    fn closed_ones_stay_hidden_until_windows_caught_up() {
        let (mut store, start) = (Store::default(), Instant::now());
        store.update(list(&[3, 2, 1]));
        store.close(&[2], start);
        assert_eq!(ids(&store), [3, 1]);
        store.update(list(&[4, 3, 2, 1])); // read before the click
        assert_eq!(ids(&store), [4, 3, 1]);
        store.expire(start + Duration::from_secs(1));
        assert_eq!(store.count(), 3);
        store.expire(start + GRACE); // Windows refused
        assert_eq!(ids(&store), [4, 3, 2, 1]);
        store.close(&[2], start);
        store.update(list(&[4]));
        assert!(store.closed.is_empty());
    }

    #[test]
    fn ages() {
        let names = Names::read();
        let now = SystemTime::now();
        let ago = |s: u64| age(now - Duration::from_secs(s), now, &names);
        let short = [0, 59, 60, 3599, 3600, 86_399, 86_400, 604_799].map(ago);
        assert_eq!(short, ["now", "now", "1m", "59m", "1h", "23h", "1d", "6d"]);
        assert!(ago(604_800).contains(' '));
        assert_eq!(age(now + Duration::from_secs(90), now, &names), "now");
    }
}
