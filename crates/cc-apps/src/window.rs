//! Which app a running window belongs to.

use std::path::Path;

use crate::scan::Entry;
use crate::{App, AppKind};

/// Folder names that say nothing about which app lives in them.
const PLAIN_DIRS: &[&str] = &["app", "bin", "current", "win32", "win64", "x64", "x86"];

/// By AUMID, then exe path, then the install layouts where the running exe is not the shortcut's target.
pub(crate) fn find<'a>(entries: &'a [Entry], exe: &Path, aumid: Option<&str>) -> Option<&'a App> {
    if let Some(id) = aumid.filter(|a| !a.is_empty())
        && let Some(e) = entries.iter().find(|e| same(&e.aumid, id) || same(&e.app.id, id))
    {
        return Some(&e.app);
    }
    by_exe(entries, exe).or_else(|| by_stub(entries, exe)).or_else(|| by_folder(entries, exe))
}

/// Shortcuts with arguments are usually one part of a program (a game, a prompt), so the plain one wins.
/// Several with arguments and none without is a launcher, and guessing would name the wrong app.
fn by_exe<'a>(entries: &'a [Entry], exe: &Path) -> Option<&'a App> {
    let exe = exe.to_str()?;
    let same_exe =
        || entries.iter().filter(|e| e.app.exe.as_deref().and_then(Path::to_str).is_some_and(|p| same(p, exe)));
    if let Some(e) = preferred(same_exe().filter(|e| !e.has_args)) {
        return Some(e);
    }
    let mut all = same_exe();
    let only = all.next()?;
    all.next().is_none().then_some(&only.app)
}

/// Installs that run from a versioned folder behind a fixed path: Squirrel (Discord, Postman) runs
/// `Root\app-1.2.3\Name.exe` for `Root\Name.exe`, Scoop runs `Root\1.2.3\Name.exe` for `Root\current\Name.exe`.
fn by_stub<'a>(entries: &'a [Entry], exe: &Path) -> Option<&'a App> {
    let dir = exe.parent()?;
    let version = dir.file_name()?.to_str()?;
    let (root, file) = (dir.parent()?, exe.file_name()?);
    if is_version_dir(version) {
        by_exe(entries, &root.join(file))
    } else if version.starts_with(|c: char| c.is_ascii_digit()) {
        by_exe(entries, &root.join("current").join(file))
    } else {
        None
    }
}

/// An app that runs from a folder carrying its own name, such as `DiscordPhoenix\app\Discord.exe` for
/// "Discord Phoenix", whose shortcut starts a launcher somewhere else.
fn by_folder<'a>(entries: &'a [Entry], exe: &Path) -> Option<&'a App> {
    let folder = exe
        .ancestors()
        .skip(1)
        .filter_map(|d| d.file_name()?.to_str())
        .find(|name| !PLAIN_DIRS.iter().any(|p| same(p, name)) && !is_version_dir(name))?;
    let folder = squash(folder);
    if folder.len() < 4 {
        return None;
    }
    preferred(entries.iter().filter(|e| squash(&e.app.name) == folder))
}

fn preferred<'a>(mut found: impl Iterator<Item = &'a Entry>) -> Option<&'a App> {
    let first = found.next()?;
    if first.app.kind == AppKind::Shell {
        return Some(&first.app);
    }
    Some(&found.find(|e| e.app.kind == AppKind::Shell).unwrap_or(first).app)
}

fn is_version_dir(name: &str) -> bool {
    name.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("app-")) && name[4..].starts_with(|c: char| c.is_ascii_digit())
}

fn squash(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Windows ids and paths ignore case.
fn same(a: &str, b: &str) -> bool {
    a.chars().flat_map(char::to_lowercase).eq(b.chars().flat_map(char::to_lowercase))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, id: &str, exe: &str, has_args: bool, kind: AppKind) -> Entry {
        let exe = (!exe.is_empty()).then(|| exe.into());
        Entry { app: App { id: id.into(), name: name.into(), exe, kind }, aumid: String::new(), has_args }
    }

    fn installed() -> Vec<Entry> {
        let shell = |name, id, exe, args| {
            let mut e = entry(name, id, exe, args, AppKind::Shell);
            e.aumid = id.into();
            e
        };
        vec![
            shell("Discord", "com.squirrel.Discord.Discord", r"C:\U\Discord\Discord.exe", false),
            shell("Discord Phoenix", "com.discord.libdiscord", r"C:\U\Sunbird\sunbird.exe", false),
            entry("Sunbird", r"C:\S\Sunbird.lnk", r"C:\U\Sunbird\sunbird.exe", false, AppKind::Shortcut),
            shell("Google Chrome", "Chrome", r"C:\P\chrome.exe", true),
            shell("League of Legends", "lol", r"C:\Riot\RiotClientServices.exe", true),
            shell("Riot Client", "riot", r"C:\Riot\RiotClientServices.exe", false),
            shell("World of Warcraft", "wow", r"C:\W\Launcher.exe", true),
            shell("World of Warcraft Beta", "wowbeta", r"C:\W\Launcher.exe", true),
            shell("Calculator", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "", false),
            shell("Obsidian", "obsidian", r"C:\scoop\apps\obsidian\current\obsidian.exe", false),
        ]
    }

    fn name(exe: &str, aumid: Option<&str>) -> Option<String> {
        find(&installed(), Path::new(exe), aumid).map(|a| a.name.clone())
    }

    #[test]
    fn aumid_comes_first() {
        let phoenix = r"C:\U\DiscordPhoenix\app\Discord.exe";
        assert_eq!(name(phoenix, Some("com.discord.libdiscord")).as_deref(), Some("Discord Phoenix"));
        assert_eq!(name(phoenix, Some("COM.SQUIRREL.DISCORD.DISCORD")).as_deref(), Some("Discord"));
        let frame = r"C:\Windows\System32\ApplicationFrameHost.exe";
        assert_eq!(name(frame, Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App")).as_deref(), Some("Calculator"));
        assert_eq!(name(frame, None), None);
    }

    #[test]
    fn the_two_discords_stay_apart_without_an_aumid() {
        assert_eq!(name(r"C:\U\DiscordPhoenix\app\Discord.exe", None).as_deref(), Some("Discord Phoenix"));
        assert_eq!(name(r"C:\U\Discord\app-1.0.9200\Discord.exe", None).as_deref(), Some("Discord"));
        assert_eq!(name(r"c:\u\discord\discord.exe", Some("")).as_deref(), Some("Discord"));
        // A third build matches neither.
        assert_eq!(name(r"C:\U\DiscordCanary\app-1.0.1\Discord.exe", None), None);
    }

    #[test]
    fn versioned_folder_behind_current() {
        assert_eq!(name(r"C:\scoop\apps\obsidian\1.8.10\obsidian.exe", None).as_deref(), Some("Obsidian"));
    }

    #[test]
    fn shared_exes() {
        assert_eq!(name(r"C:\U\Sunbird\sunbird.exe", None).as_deref(), Some("Discord Phoenix"));
        assert_eq!(name(r"C:\P\chrome.exe", Some("Chrome.Profile7")).as_deref(), Some("Google Chrome"));
        assert_eq!(name(r"C:\Riot\RiotClientServices.exe", None).as_deref(), Some("Riot Client"));
        assert_eq!(name(r"C:\W\Launcher.exe", None), None);
    }
}
