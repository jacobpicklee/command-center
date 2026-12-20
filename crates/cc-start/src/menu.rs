//! The right-click menu of an app.

use crate::model::{PIN_LIMIT, pin, toggle_dock, unpin};
use cc_core::theme::OVERLAY0;
use cc_core::{Ctx, Item};

pub const OPEN: u32 = 1;
pub const ADMIN: u32 = 2;
const PIN_START: u32 = 3;
const PIN_DOCK: u32 = 4;
const FULL: u32 = 5;

/// `shown` is what the pinned grid holds right now.
pub fn items(app: &str, shown: &[String], dock_pins: &[String]) -> Vec<Item> {
    let pinned = shown.iter().any(|p| p == app);
    let start = match pinned {
        true => Item::new(PIN_START, "Unpin from Start").glyph('\u{f0404}'),
        false if shown.len() >= PIN_LIMIT => Item::new(FULL, "Pinned grid is full").color(OVERLAY0),
        false => Item::new(PIN_START, "Pin to Start").glyph('\u{f0403}'),
    };
    let dock = match dock_pins.iter().any(|p| p == app) {
        true => Item::new(PIN_DOCK, "Unpin from dock").glyph('\u{f0404}'),
        false => Item::new(PIN_DOCK, "Pin to dock").glyph('\u{f0403}'),
    };
    vec![
        Item::new(OPEN, "Open").glyph('\u{f08e}'),
        Item::new(ADMIN, "Run as administrator").glyph('\u{f132}'),
        start,
        dock,
    ]
}

/// Carries out a pin item. Saves the config, which tells every module.
pub fn change_pins(ctx: &Ctx, picked: u32, app: &str, shown: &[String]) {
    match picked {
        PIN_START => {
            let pinned = shown.iter().any(|p| p == app);
            ctx.update_config(|c| {
                c.start_pins = if pinned { unpin(&c.start_pins, shown, app) } else { pin(&c.start_pins, shown, app) };
            });
        }
        PIN_DOCK => ctx.update_config(|c| toggle_dock(&mut c.dock_pins, app)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(items: Vec<Item>) -> Vec<String> {
        items.into_iter().map(|i| i.text).collect()
    }

    #[test]
    fn says_what_will_happen() {
        let shown = vec!["a".to_string()];
        let dock = vec!["b".to_string()];
        assert_eq!(
            texts(items("a", &shown, &dock)),
            ["Open", "Run as administrator", "Unpin from Start", "Pin to dock"]
        );
        assert_eq!(texts(items("b", &shown, &dock))[2..], ["Pin to Start", "Unpin from dock"]);
        let full: Vec<String> = (0..PIN_LIMIT).map(|i| i.to_string()).collect();
        assert_eq!(texts(items("z", &full, &dock))[2], "Pinned grid is full");
        assert_eq!(texts(items("0", &full, &dock))[2], "Unpin from Start");
    }
}
