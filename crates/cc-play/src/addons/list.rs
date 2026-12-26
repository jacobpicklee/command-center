//! Which addons are installed: the number of the mod and of its file, its folders, and how finished its updates have to
//! be. Only what is on this PC anyway is kept, nothing that CurseForge answers.

use crate::wow::Wow;
use crate::{Result, failed, paths, reason};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Addon {
    /// CurseForge's number for it.
    pub id: u32,
    /// The number of the installed file.
    pub file: u32,
    /// In `AddOns`.
    pub folders: Vec<String>,
    /// 1 takes releases only, 2 also betas, 3 also alphas.
    pub channel: u8,
}

impl Addon {
    fn is_sound(&self) -> bool {
        self.id > 0
            && (1..=3).contains(&self.channel)
            && !self.folders.is_empty()
            && self.folders.iter().all(|f| paths::is_name(f))
    }
}

/// Of each game, by its product name.
type Lists = BTreeMap<String, Vec<Addon>>;

/// The file they are in, and where the addons come from the first time.
#[derive(Clone, Debug)]
pub struct Store {
    pub file: PathBuf,
    /// The list of WowUp, which is only read.
    pub wowup: Option<PathBuf>,
}

impl Store {
    pub fn of_this_pc() -> Store {
        let wowup = std::env::var_os("APPDATA").map(|dir| Path::new(&dir).join(r"WowUpCf\addons.json"));
        Store { file: cc_base::data_dir().join("games").join("wow-addons.json"), wowup }
    }

    /// `is_there` tells whether a folder is. An addon without any of its folders was removed by somebody else.
    pub fn load(&self, wow: Wow, is_there: impl Fn(&str) -> bool) -> Result<Vec<Addon>> {
        let mut addons = match self.lists()?.remove(wow.product()) {
            Some(addons) => addons,
            None => self.wowup.as_deref().map(|path| from_wowup(path, wow)).unwrap_or_default(),
        };
        addons.retain(|a| a.is_sound() && a.folders.iter().any(|f| is_there(f)));
        Ok(addons)
    }

    /// Replaces the file in one step.
    pub fn save(&self, wow: Wow, addons: Vec<Addon>) -> Result<()> {
        let mut lists = self.lists()?;
        lists.insert(wow.product().into(), addons);
        let write = || {
            if let Some(folder) = self.file.parent() {
                fs::create_dir_all(folder)?;
            }
            let new = self.file.with_extension("new");
            fs::write(&new, serde_json::to_vec_pretty(&lists)?)?;
            fs::rename(&new, &self.file)
        };
        write().or_else(|e| failed(format!("Cannot save the list of addons: {}", reason(&e))))
    }

    /// One that cannot be read must not look like an empty one, or the next save would lose it.
    fn lists(&self) -> Result<Lists> {
        match fs::read(&self.file) {
            Ok(bytes) => serde_json::from_slice(&bytes).or_else(|_| {
                failed(format!("The list of addons is damaged. Without {} it starts anew.", self.file.display()))
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Lists::default()),
            Err(e) => failed(format!("Cannot read the list of addons: {}", reason(&e))),
        }
    }
}

/// The addons that WowUp has from CurseForge. Empty if there is nothing that can be understood.
fn from_wowup(path: &Path, wow: Wow) -> Vec<Addon> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Theirs {
        client_type: u32,
        provider_name: String,
        external_id: String,
        installed_external_release_id: String,
        installed_folder_list: Vec<String>,
        #[serde(default)]
        channel_type: u8,
    }
    let client = match wow {
        Wow::Retail => 0,
        Wow::Forever => 10,
    };
    let Ok(bytes) = fs::read(path) else { return Vec::new() };
    let Ok(all) = serde_json::from_slice::<BTreeMap<String, serde_json::Value>>(&bytes) else {
        crate::note("WowUp's list of addons cannot be understood");
        return Vec::new();
    };
    let mut addons: Vec<Addon> = Vec::new();
    for entry in all.into_values() {
        let Ok(theirs) = serde_json::from_value::<Theirs>(entry) else { continue };
        if theirs.client_type != client || !theirs.provider_name.eq_ignore_ascii_case("curse") {
            continue;
        }
        let (Ok(id), Ok(file)) = (theirs.external_id.parse(), theirs.installed_external_release_id.parse()) else {
            continue;
        };
        let addon = Addon { id, file, folders: theirs.installed_folder_list, channel: theirs.channel_type.min(2) + 1 };
        if addon.is_sound() && addons.iter().all(|a| a.id != id) {
            addons.push(addon);
        }
    }
    addons
}

/// What an addon calls itself, from the `.toc` in its folder with the shortest name: the others are parts of it.
pub fn title(addons: &Path, folders: &[String]) -> String {
    let Some(folder) = folders.iter().min_by_key(|f| f.len()) else { return String::new() };
    let read = || {
        let files = fs::read_dir(addons.join(folder)).ok()?;
        let mut tocs: Vec<PathBuf> = files
            .flatten()
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("toc")))
            .collect();
        tocs.sort();
        let path = tocs.first()?;
        if fs::metadata(path).ok()?.len() > 1 << 20 {
            return None;
        }
        let bytes = fs::read(path).ok()?;
        let text = String::from_utf8_lossy(&bytes);
        let line = text
            .lines()
            .find_map(|l| l.trim_start_matches('\u{feff}').strip_prefix("##")?.trim().strip_prefix("Title:"))?;
        Some(plain(line)).filter(|t| !t.is_empty())
    };
    read().unwrap_or_else(|| folder.clone())
}

/// Without the game's codes for colours and pictures: `|cff00ff00A|r|TIcon:0|t` is `A`.
fn plain(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some((before, code)) = rest.split_once('|') {
        out += before;
        let after = |n: usize| code.get(n..).unwrap_or_default();
        rest = match code.chars().next() {
            Some('c') if code[1..].starts_with('n') => code.split_once(':').map_or("", |(_, r)| r),
            Some('c') => after(9),
            Some('T' | 'A') => code.split_once('|').map_or("", |(_, r)| r.get(1..).unwrap_or_default()),
            Some(c) => after(c.len_utf8()),
            None => "",
        };
    }
    out += rest;
    out.chars().filter(|c| !c.is_control()).take(80).collect::<String>().trim().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    fn addon(id: u32, folders: &[&str]) -> Addon {
        Addon { id, file: id * 10, folders: folders.iter().map(|f| f.to_string()).collect(), channel: 1 }
    }

    #[test]
    fn saved_and_loaded() {
        let folder = Folder::new();
        let store = Store { file: folder.path().join("games/a.json"), wowup: None };
        assert_eq!(store.load(Wow::Retail, |_| true), Ok(vec![]));
        store.save(Wow::Retail, vec![addon(1, &["A", "B"]), addon(2, &["C"])]).unwrap();
        store.save(Wow::Forever, vec![addon(3, &["A"])]).unwrap();
        assert_eq!(store.load(Wow::Retail, |f| f == "B"), Ok(vec![addon(1, &["A", "B"])]), "one folder is enough");
        assert_eq!(store.load(Wow::Forever, |_| true), Ok(vec![addon(3, &["A"])]));
        store.save(Wow::Forever, vec![addon(4, &["../x"])]).unwrap();
        assert_eq!(store.load(Wow::Forever, |_| true), Ok(vec![]), "never outside");

        folder.write("games/a.json", b"{ damaged");
        assert!(store.load(Wow::Retail, |_| true).is_err() && store.save(Wow::Retail, vec![]).is_err());
        assert_eq!(folder.read("games/a.json").unwrap(), b"{ damaged");
    }

    #[test]
    fn the_first_time_from_wowup() {
        let folder = Folder::new();
        let entry = |client: u32, provider: &str, id: &str, folders: &str| {
            format!(
                r#"{{"clientType":{client},"providerName":"{provider}","externalId":"{id}","channelType":1,
                "installedExternalReleaseId":"77","installedFolderList":{folders},"other":null}}"#
            )
        };
        let all = [
            entry(0, "Curse", "5", r#"["A"]"#),
            entry(0, "Curse", "6", r#"["Gone"]"#),
            entry(0, "Curse", "7", r#"["..\\x"]"#),
            entry(0, "GitHub", "8", r#"["A"]"#),
            entry(10, "Curse", "9", r#"["A"]"#),
            entry(4, "Curse", "10", r#"["A"]"#),
            "3".into(),
        ];
        let text: Vec<String> = all.iter().enumerate().map(|(i, e)| format!("\"{i}\":{e}")).collect();
        folder.write("wowup.json", format!("{{{}}}", text.join(",")).as_bytes());
        let store = Store { file: folder.path().join("a.json"), wowup: Some(folder.path().join("wowup.json")) };
        let there = |f: &str| f == "A";
        let found = Addon { id: 5, file: 77, folders: vec!["A".into()], channel: 2 };
        assert_eq!(store.load(Wow::Retail, there), Ok(vec![found]));
        assert_eq!(store.load(Wow::Forever, there).unwrap()[0].id, 9);
        store.save(Wow::Retail, vec![]).unwrap();
        assert_eq!(store.load(Wow::Retail, there), Ok(vec![]), "only once");
        assert_eq!(store.load(Wow::Forever, there).unwrap().len(), 1, "for each game");
    }

    #[test]
    fn titles() {
        let folder = Folder::new();
        folder.write("Big_Core/x.toc", b"## Title: Core");
        folder.write(
            "Big/Big.toc",
            "\u{feff}## Interface: 1\r\n## Title: |cff00ff00Big|r |TInterface\\x:0|tOne\r\n".as_bytes(),
        );
        let title = |names: &[&str]| title(folder.path(), &names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        assert_eq!(title(&["Big_Core", "Big"]), "Big One");
        assert_eq!(title(&["Nothing"]), "Nothing");
        for (text, expected) in [
            ("|", ""),
            ("a|", "a"),
            ("|c", ""),
            ("|cffé", ""),
            ("|T", ""),
            ("|cnRED:x|r", "x"),
            ("a||b", "ab"),
            ("|é1", "1"),
        ] {
            assert_eq!(plain(text), expected, "{text}");
        }
    }
}
