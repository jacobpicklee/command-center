//! The list of icons, as built up from the messages. No Windows calls apart from the ones passed in.

use crate::TrayIcon;
use crate::message::{Notify, Op};
use cc_base::Image;
use windows::Win32::Foundation::POINT;

const NIS_HIDDEN: u32 = 1;
/// More than any real desktop has. Stops a broken program from growing our memory for ever.
const MAX_ICONS: usize = 256;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Owner {
    pub pid: u32,
    pub exe: String,
}

#[derive(Clone, Debug)]
pub struct Icon {
    pub key: u64,
    pub guid: Option<u128>,
    pub hwnd: u32,
    pub uid: u32,
    pub callback: u32,
    pub version: u32,
    pub hidden: bool,
    pub tip: String,
    pub image: Option<Image>,
    pub owner: Owner,
    /// Where the bar last showed it, learned from clicks and hovers.
    pub at: Option<POINT>,
}

impl Icon {
    fn new(n: &Notify, owner: Owner) -> Icon {
        Icon {
            key: key(n),
            guid: n.guid,
            hwnd: n.hwnd,
            uid: n.uid,
            callback: 0,
            version: 0,
            hidden: false,
            tip: String::new(),
            image: None,
            owner,
            at: None,
        }
    }

    fn visible(&self) -> bool {
        !self.hidden && self.image.is_some()
    }
}

/// Stays the same when an app deletes its icon and adds it again, which some do for every change.
fn key(n: &Notify) -> u64 {
    match n.guid {
        Some(g) => (g >> 64) as u64 ^ g as u64,
        None => (n.hwnd as u64) << 32 | n.uid as u64,
    }
}

#[derive(Default)]
pub struct Icons(Vec<Icon>);

impl Icons {
    pub fn visible(&self, alive: impl Fn(&Icon) -> bool) -> Vec<TrayIcon> {
        let shown = self.0.iter().filter(|i| i.visible() && alive(i));
        shown
            .filter_map(|i| {
                let image = i.image.clone()?;
                Some(TrayIcon { key: i.key, exe: i.owner.exe.clone(), tip: i.tip.clone(), version: i.version, image })
            })
            .collect()
    }

    pub fn get_mut(&mut self, key: u64) -> Option<&mut Icon> {
        self.0.iter_mut().find(|i| i.key == key)
    }

    /// A GUID identifies an icon by itself; without one it is the window and the number. The window and number
    /// also find an icon whose GUID only one of the messages carried, but never one with a different GUID.
    pub fn find(&self, guid: Option<u128>, hwnd: u32, uid: u32) -> Option<&Icon> {
        self.position(guid, hwnd, uid).map(|i| &self.0[i])
    }

    fn position(&self, guid: Option<u128>, hwnd: u32, uid: u32) -> Option<usize> {
        let by_guid = guid.and_then(|_| self.0.iter().position(|i| i.guid == guid));
        by_guid.or_else(|| {
            let same = |i: &Icon| i.hwnd == hwnd && i.uid == uid;
            let exact = self.0.iter().position(|i| same(i) && i.guid.is_none());
            exact.or_else(|| if guid.is_none() { self.0.iter().position(same) } else { None })
        })
    }

    /// Takes over one message. `image` is the copy of the icon, if the message carried one. Returns true if
    /// something the bar shows has changed.
    pub fn apply(&mut self, n: &Notify, image: Option<Image>, owner: impl Fn(u32) -> Owner) -> bool {
        let found = self.position(n.guid, n.hwnd, n.uid);
        match n.op {
            Op::SetFocus => return false,
            Op::Delete => return found.is_some_and(|i| self.0.remove(i).visible()),
            _ => {}
        }
        let (at, is_new) = match found {
            Some(at) => (at, false),
            None if self.0.len() >= MAX_ICONS => return false,
            None => {
                let owner = owner(n.hwnd);
                if owner.pid == 0 {
                    return false;
                }
                self.0.push(Icon::new(n, owner));
                (self.0.len() - 1, true)
            }
        };
        let icon = &mut self.0[at];
        let was_visible = icon.visible();
        let mut changed = false;
        if icon.hwnd != n.hwnd {
            // The same GUID from another window: the app was restarted.
            *icon = Icon { key: icon.key, ..Icon::new(n, owner(n.hwnd)) };
            changed = true;
        }
        if n.guid.is_some() {
            icon.guid = n.guid;
        }
        if n.op == Op::SetVersion {
            icon.version = match n.version {
                0..=2 => 0,
                3 => 3,
                _ => 4,
            };
            return false;
        }
        if is_new && n.op == Op::Modify && matches!(n.version, 3 | 4) {
            // An app that was here before us and did not add its icon again. Most keep one struct and leave
            // the version in it, which is the only hint there is.
            icon.version = n.version;
        }
        if let Some(callback) = n.callback {
            icon.callback = callback;
        }
        if let Some((state, mask)) = n.state
            && mask & NIS_HIDDEN != 0
        {
            icon.hidden = state & NIS_HIDDEN != 0;
        }
        if let Some(tip) = &n.tip
            && *tip != icon.tip
        {
            icon.tip.clone_from(tip);
            changed = true;
        }
        // A handle we could not read leaves the old picture; a null handle removes it.
        if n.icon == Some(0) {
            icon.image = None;
        } else if image.is_some() && image != icon.image {
            icon.image = image;
            changed = true;
        }
        was_visible != icon.visible() || (changed && icon.visible())
    }

    /// Drops icons whose owner is gone. Returns true if one of them was on the bar.
    pub fn prune(&mut self, alive: impl Fn(&Icon) -> bool) -> bool {
        let mut changed = false;
        self.0.retain(|i| {
            let keep = alive(i);
            changed |= !keep && i.visible();
            keep
        });
        changed
    }

    pub fn pids(&self) -> impl Iterator<Item = u32> {
        self.0.iter().map(|i| i.owner.pid)
    }
}

#[cfg(test)]
#[path = "icons_tests.rs"]
mod tests;
