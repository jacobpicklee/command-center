//! Which tray icons are shown, and in which order.

use crate::icons::Icon;
use crate::view::{Tray, TrayItem};
use cc_tray::TrayIcon;

/// How an exe is written in `config.hidden_tray_icons`.
pub fn name(exe: &str) -> String {
    let lower = exe.to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

pub fn is_hidden(exe: &str, hidden: &[String]) -> bool {
    !exe.is_empty() && hidden.contains(&name(exe))
}

/// Moves an app in or out of the hidden list, with all of its icons.
pub fn toggle(hidden: &mut Vec<String>, exe: &str) {
    let name = name(exe);
    if name.is_empty() {
        return;
    }
    let before = hidden.len();
    hidden.retain(|h| *h != name);
    if hidden.len() == before {
        hidden.push(name);
    }
}

/// Hidden icons left, the others right, so these do not move when the hidden ones appear. Within each,
/// by name: an icon that goes away and comes back, which some apps do for every change, keeps its place.
pub fn sort(icons: &mut [TrayIcon], hidden: &[String]) {
    icons.sort_by_cached_key(|i| (!is_hidden(&i.exe, hidden), i.exe.clone(), i.key));
}

/// `icons` must be sorted. Pictures of icons that are not shown are not kept.
pub fn view(icons: &[TrayIcon], hidden: &[String], expanded: bool, px: u32, before: Option<&Tray>) -> Option<Tray> {
    if icons.is_empty() {
        return None;
    }
    let item = |i: &TrayIcon| {
        let old = before.and_then(|t| t.icons.iter().find(|b| b.key == i.key && b.icon.is_from(&i.image)));
        let icon = old.map_or_else(|| Icon::new(&i.image, px), |b| b.icon.clone());
        TrayItem { key: i.key, icon, hidden: is_hidden(&i.exe, hidden) }
    };
    let chevron = icons.iter().any(|i| is_hidden(&i.exe, hidden));
    let shown = icons.iter().filter(|i| expanded || !is_hidden(&i.exe, hidden));
    Some(Tray { chevron, expanded: expanded && chevron, icons: shown.map(item).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::Image;

    fn icon(key: u64, exe: &str) -> TrayIcon {
        let image = Image { w: 1, h: 1, bgra: vec![key as u8, 0, 0, 255] };
        TrayIcon { key, exe: exe.into(), tip: String::new(), image, version: 4 }
    }

    fn shown(icons: &[TrayIcon], hidden: &[String], expanded: bool) -> Vec<(u64, bool)> {
        let tray = view(icons, hidden, expanded, 16, None).unwrap();
        tray.icons.iter().map(|i| (i.key, i.hidden)).collect()
    }

    #[test]
    fn hidden_icons_come_first_and_only_when_expanded() {
        let hidden = ["discord".to_string(), "battle.net".to_string()];
        let mut icons = [icon(1, "zoom.exe"), icon(2, "discord.exe"), icon(3, "battle.net.exe"), icon(4, "a.exe")];
        sort(&mut icons, &hidden);
        assert_eq!(shown(&icons, &hidden, false), [(4, false), (1, false)]);
        assert_eq!(shown(&icons, &hidden, true), [(3, true), (2, true), (4, false), (1, false)]);
        assert!(!view(&icons, &[], true, 16, None).unwrap().chevron, "nothing to expand");
        assert!(view(&[], &hidden, true, 16, None).is_none());
    }

    #[test]
    fn the_order_does_not_depend_on_arrival() {
        let mut one = [icon(7, "b.exe"), icon(3, "b.exe"), icon(5, "a.exe")];
        let mut two = [icon(5, "a.exe"), icon(7, "b.exe"), icon(3, "b.exe")];
        sort(&mut one, &[]);
        sort(&mut two, &[]);
        assert_eq!(one, two);
        assert_eq!(one.map(|i| i.key), [5, 3, 7]);
    }

    #[test]
    fn one_click_hides_every_icon_of_an_app() {
        let mut hidden = vec!["steam".to_string()];
        toggle(&mut hidden, "Discord.exe");
        assert_eq!(hidden, ["steam", "discord"]);
        assert!(["discord.exe", "steam.exe"].iter().all(|e| is_hidden(e, &hidden)));
        toggle(&mut hidden, "steam.exe");
        toggle(&mut hidden, "");
        assert_eq!(hidden, ["discord"]);
        assert!(!is_hidden("", &["".to_string()]), "an icon without a name could not be brought back");
        assert!(!is_hidden("discordptb.exe", &hidden));
    }

    #[test]
    fn unchanged_pictures_are_kept() {
        let icons = [icon(1, "a.exe"), icon(2, "b.exe")];
        let first = view(&icons, &[], false, 16, None);
        let mut changed = icons.clone();
        changed[1].image.bgra[0] = 99;
        let second = view(&changed, &[], false, 16, first.as_ref()).unwrap();
        assert!(second.icons[0] == first.as_ref().unwrap().icons[0]);
        assert!(second.icons[1] != first.unwrap().icons[1]);
    }
}
