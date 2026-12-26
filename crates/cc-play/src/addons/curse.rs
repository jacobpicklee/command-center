//! CurseForge's API. Its terms: nobody else may see the user's key, and nothing that it answers may be kept, so all of
//! this is asked again when it is needed.

use crate::net::Web;
use crate::wow::Wow;
use crate::{Error, Result, Token, failed, sha1};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const HOST: &str = "https://api.curseforge.com";
/// Mods with all their newest files, 50 at once.
const MOST: usize = 24 << 20;
const AT_ONCE: usize = 50;

pub struct Curse<'a> {
    pub web: &'a dyn Web,
    pub key: &'a Token,
}

#[derive(Deserialize)]
struct Answer<T> {
    data: T,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Mod {
    pub id: u32,
    pub name: String,
    pub summary: String,
    links: Links,
    #[serde(deserialize_with = "or_default")]
    latest_files_indexes: Vec<Index>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Links {
    #[serde(deserialize_with = "or_default")]
    website_url: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Index {
    file_id: u32,
    release_type: u8,
    game_version_type_id: Option<u32>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModFile {
    pub id: u32,
    pub mod_id: u32,
    #[serde(deserialize_with = "or_default")]
    pub display_name: String,
    is_available: bool,
    file_status: u8,
    pub release_type: u8,
    pub download_url: Option<String>,
    pub file_length: u64,
    #[serde(deserialize_with = "or_default")]
    hashes: Vec<Hash>,
    #[serde(deserialize_with = "or_default")]
    dependencies: Vec<Dependency>,
    #[serde(deserialize_with = "or_default")]
    sortable_game_versions: Vec<GameVersion>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Hash {
    value: String,
    algo: u8,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Dependency {
    mod_id: u32,
    relation_type: u8,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct GameVersion {
    game_version_type_id: Option<u32>,
}

/// `null` where there should be a list or a text.
fn or_default<'de, D: serde::Deserializer<'de>, T: Default + Deserialize<'de>>(
    d: D,
) -> std::result::Result<T, D::Error> {
    Option::<T>::deserialize(d).map(Option::unwrap_or_default)
}

/// What CurseForge calls the versions of this game.
fn version_type(wow: Wow) -> u32 {
    match wow {
        Wow::Retail => 517,
        Wow::Forever => 88568,
    }
}

impl Mod {
    /// The newest file for this game that is at least as finished as `channel` asks for: 1 release, 2 beta, 3 alpha.
    /// Every file gets a higher number than those before it.
    pub fn newest(&self, wow: Wow, channel: u8) -> Option<u32> {
        let fits = |i: &&Index| i.game_version_type_id == Some(version_type(wow)) && i.release_type <= channel;
        self.latest_files_indexes.iter().filter(fits).map(|i| i.file_id).max()
    }

    /// Its page, if that is really one of CurseForge.
    pub fn page(&self) -> Option<&str> {
        let url = self.links.website_url.as_str();
        let plain = url.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~/:%".contains(&b));
        (plain && url.starts_with("https://www.curseforge.com/")).then_some(url)
    }
}

impl ModFile {
    pub fn is_for(&self, wow: Wow) -> bool {
        self.sortable_game_versions.iter().any(|v| v.game_version_type_id == Some(version_type(wow)))
    }

    /// Approved or released, and not taken down.
    pub fn is_out(&self) -> bool {
        self.is_available && matches!(self.file_status, 4 | 10)
    }

    pub fn sha1(&self) -> Option<sha1::Digest> {
        self.hashes.iter().find(|h| h.algo == 1).and_then(|h| sha1::from_hex(&h.value))
    }

    /// The mods it does not work without.
    pub fn needs(&self) -> impl Iterator<Item = u32> {
        self.dependencies.iter().filter(|d| d.relation_type == 3).map(|d| d.mod_id)
    }
}

impl Curse<'_> {
    /// Whether the key works. Asks for something small.
    pub fn try_key(&self) -> Result<()> {
        #[derive(Deserialize)]
        struct Kind {
            id: u32,
        }
        let kinds: Vec<Kind> = self.get("/v1/games/1/version-types")?;
        if !Wow::ALL.into_iter().all(|wow| kinds.iter().any(|k| k.id == version_type(wow))) {
            crate::note("CurseForge no longer lists the versions of WoW as we know them");
        }
        Ok(())
    }

    /// Those that are gone are missing.
    pub fn mods(&self, ids: &[u32]) -> Result<HashMap<u32, Mod>> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Ask<'a> {
            mod_ids: &'a [u32],
        }
        let mut all = HashMap::new();
        for ids in ids.chunks(AT_ONCE) {
            let mods: Vec<Mod> = self.post("/v1/mods", &Ask { mod_ids: ids })?;
            all.extend(mods.into_iter().map(|m| (m.id, m)));
        }
        Ok(all)
    }

    pub fn files(&self, ids: &[u32]) -> Result<HashMap<u32, ModFile>> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Ask<'a> {
            file_ids: &'a [u32],
        }
        let mut all = HashMap::new();
        for ids in ids.chunks(AT_ONCE) {
            let files: Vec<ModFile> = self.post("/v1/mods/files", &Ask { file_ids: ids })?;
            all.extend(files.into_iter().map(|f| (f.id, f)));
        }
        Ok(all)
    }

    /// The most popular ones first.
    pub fn search(&self, wow: Wow, text: &str) -> Result<Vec<Mod>> {
        let text: String = text.bytes().map(escaped).collect();
        let kind = version_type(wow);
        self.get(&format!(
            "/v1/mods/search?gameId=1&gameVersionTypeId={kind}&searchFilter={text}&sortField=2&sortOrder=desc&pageSize=30"
        ))
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        read(self.web.get(
            &format!("{HOST}{path}"),
            &[("x-api-key", &self.key.0), ("Accept", "application/json")],
            MOST,
        )?)
    }

    fn post<T: DeserializeOwned>(&self, path: &str, ask: &impl Serialize) -> Result<T> {
        let body = serde_json::to_vec(ask).or_else(|_| failed("Cannot ask CurseForge"))?;
        let headers =
            [("x-api-key", self.key.0.as_str()), ("Accept", "application/json"), ("Content-Type", "application/json")];
        read(self.web.post(&format!("{HOST}{path}"), &headers, &body, MOST)?)
    }
}

fn read<T: DeserializeOwned>(answer: cc_net::Response) -> Result<T> {
    match answer.status {
        200 => serde_json::from_slice(&answer.body)
            .map(|a: Answer<T>| a.data)
            .or_else(|_| failed("CurseForge answered something that cannot be understood")),
        401 | 403 => Err(Error::SignedOut),
        429 => failed("CurseForge was asked too often. Try again in a few minutes."),
        status => failed(format!("CurseForge answered with error {status}")),
    }
}

fn escaped(byte: u8) -> String {
    if byte.is_ascii_alphanumeric() { char::from(byte).to_string() } else { format!("%{byte:02X}") }
}

/// An address for a download as the server means it, although it may have spaces and the like in it. `None` if it does
/// not lead to CurseForge's own servers.
pub fn download_address(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let (host, _) = rest.split_once('/')?;
    let is_host = host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    (is_host && host.to_ascii_lowercase().ends_with(".forgecdn.net")).then_some(())?;
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~/:%+()!',;=@&?$*".contains(&b);
    Some(url.bytes().map(|b| if plain(b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_file_for_this_game() {
        let m: Mod = serde_json::from_str(
            r#"{"id":5,"name":"A","links":{"websiteUrl":null},"latestFilesIndexes":[
            {"fileId":10,"releaseType":1,"gameVersionTypeId":517},{"fileId":12,"releaseType":1,"gameVersionTypeId":517},
            {"fileId":13,"releaseType":2,"gameVersionTypeId":517},{"fileId":14,"releaseType":3,"gameVersionTypeId":517},
            {"fileId":11,"releaseType":1,"gameVersionTypeId":88568},{"fileId":99,"releaseType":1,"gameVersionTypeId":null}]}"#,
        )
        .unwrap();
        assert_eq!([1, 2, 3].map(|c| m.newest(Wow::Retail, c)), [Some(12), Some(13), Some(14)]);
        assert_eq!(m.newest(Wow::Forever, 3), Some(11));
        assert_eq!(m.page(), None);
        assert_eq!(Mod::default().newest(Wow::Retail, 3), None);
    }

    #[test]
    fn only_their_own_servers() {
        let fine = download_address("https://edge.forgecdn.net/files/1/2/A b [c].zip");
        assert_eq!(fine.as_deref(), Some("https://edge.forgecdn.net/files/1/2/A%20b%20%5Bc%5D.zip"));
        for wrong in [
            "http://edge.forgecdn.net/a",
            "https://forgecdn.net.evil.test/a",
            "https://evil.test/.forgecdn.net/a",
            "https://evil.test\\.forgecdn.net/a",
            "https://a@evil.test?.forgecdn.net/a",
            "",
        ] {
            assert_eq!(download_address(wrong), None, "{wrong}");
        }
        let page = |url: &str| Mod { links: Links { website_url: url.into() }, ..Mod::default() }.page().is_some();
        assert!(page("https://www.curseforge.com/wow/addons/a-b"));
        assert!(!page("https://www.curseforge.com/a&calc") && !page("file:///c:/x") && !page(""));
    }
}
