//! Whole updates against a CurseForge in memory, in folders of their own.

use super::zip::tests::zip;
use super::*;
use crate::testing::{Folder, Server, noise};
use cc_net::{Header, Response};
use serde_json::{Value, json};
use std::sync::atomic::Ordering::Relaxed;

const RETAIL: u32 = 517;
const FOREVER: u32 = 88568;

/// Answers what was asked for from lists of mods and files.
#[derive(Default)]
struct Api {
    mods: Vec<Value>,
    files: Vec<Value>,
    status: u16,
    asked: Mutex<Vec<String>>,
}

impl Api {
    fn answer(&self, url: &str, headers: &[Header], data: Value) -> cc_net::Result<Response> {
        assert!(headers.contains(&("x-api-key", "$2a$invented")));
        let path = url.strip_prefix("https://api.curseforge.com").expect("nobody else may get the key");
        self.asked.lock().unwrap().push(path.into());
        Ok(Response { status: self.status, body: json!({ "data": data }).to_string().into_bytes() })
    }
}

impl Web for Api {
    fn get(&self, url: &str, headers: &[Header], _: usize) -> cc_net::Result<Response> {
        self.answer(url, headers, json!(self.mods))
    }
    fn post(&self, url: &str, headers: &[Header], body: &[u8], _: usize) -> cc_net::Result<Response> {
        let ask: Value = serde_json::from_slice(body).unwrap();
        let (all, ids) = match url.ends_with("/files") {
            true => (&self.files, &ask["fileIds"]),
            false => (&self.mods, &ask["modIds"]),
        };
        let wanted = |v: &&Value| ids.as_array().unwrap().contains(&v["id"]);
        self.answer(url, headers, all.iter().filter(wanted).cloned().collect())
    }
}

struct Bench {
    folder: Folder,
    api: Api,
    server: Server,
}

impl Bench {
    fn new() -> Bench {
        Bench { folder: Folder::new(), api: Api { status: 200, ..Api::default() }, server: Server::default() }
    }
    fn shelf(&self, wow: Wow) -> Shelf {
        let store = Store { file: self.folder.path().join("list.json"), wowup: None };
        Shelf { wow, place: Place::new(&self.folder.path().join(wow.name())), store }
    }
    /// A file of a mod for some games, with what it needs.
    fn file(&mut self, id: u32, file: u32, kinds: &[u32], needs: &[u32], contents: &[(&str, &[u8])]) {
        let bytes = zip(contents);
        let sha1 = sha1::to_hex(&sha1::of(&bytes).unwrap());
        let url = format!("https://edge.forgecdn.net/{file}.zip");
        self.server.at(&url, bytes);
        let versions: Vec<Value> = kinds.iter().map(|k| json!({ "gameVersionTypeId": k })).collect();
        let dependencies: Vec<Value> = needs.iter().map(|n| json!({ "modId": n, "relationType": 3 })).collect();
        self.api.files.push(json!({
            "id": file, "modId": id, "displayName": format!("v{file}"), "isAvailable": true, "fileStatus": 4,
            "releaseType": 1, "downloadUrl": url, "hashes": [{ "value": sha1, "algo": 1 }],
            "sortableGameVersions": versions, "dependencies": dependencies,
        }));
        if !self.api.mods.iter().any(|m| m["id"] == id) {
            let page = format!("https://www.curseforge.com/wow/addons/{id}");
            self.api.mods.push(json!({ "id": id, "name": format!("Mod {id}"), "summary": "Does things",
                "links": { "websiteUrl": page }, "latestFilesIndexes": [] }));
        }
        let of = self.api.mods.iter_mut().find(|m| m["id"] == id).unwrap();
        for kind in kinds {
            let index = json!({ "fileId": file, "releaseType": 1, "gameVersionTypeId": kind });
            of["latestFilesIndexes"].as_array_mut().unwrap().push(index);
        }
    }
    fn ask<T>(&self, ask: impl FnOnce(&Curse) -> T) -> T {
        let key = Token::new("$2a$invented".into()).unwrap();
        ask(&Curse { web: &self.api, key: &key })
    }
    fn update(&self, wow: Wow, id: u32) -> Result<()> {
        self.ask(|c| self.shelf(wow).update(c, &self.server, id, &AtomicBool::new(false), &|| Ok(())))
    }
    fn states(&self, wow: Wow) -> Vec<(u32, State)> {
        self.ask(|c| self.shelf(wow).check(c)).unwrap().into_iter().map(|c| (c.id, c.state)).collect()
    }
}

#[test]
fn installed_updated_and_removed() {
    let mut b = Bench::new();
    b.file(1, 10, &[RETAIL], &[], &[("A/A.toc", b"## Title: First"), ("A_Options/x", b"")]);
    b.folder.write("Retail/AddOns/Mine/x", b"");
    b.folder.write("Retail/WTF/settings", b"");
    b.update(Wow::Retail, 1).unwrap();
    assert_eq!(b.shelf(Wow::Retail).installed().unwrap(), [Installed { id: 1, name: "First".into() }]);
    assert_eq!(b.states(Wow::Retail), [(1, State::Current)]);
    assert_eq!(b.states(Wow::Forever), []);

    b.file(1, 11, &[RETAIL], &[], &[("A/B.toc", b"## Title: Second"), ("A_New/x", b"")]);
    assert_eq!(b.states(Wow::Retail), [(1, State::Outdated("v11".into()))]);
    b.update(Wow::Retail, 1).unwrap();
    let addons = ["A/B.toc", "A_New/x", "Mine/x"].map(|f| format!("Retail/AddOns/{f}"));
    let mut all = addons.to_vec();
    all.extend(["Retail/WTF/settings".to_string(), "list.json".into()]);
    assert_eq!(b.folder.files(), all);
    assert_eq!(b.states(Wow::Retail), [(1, State::Current)]);

    b.shelf(Wow::Retail).remove(1).unwrap();
    assert_eq!(b.folder.files(), ["Retail/AddOns/Mine/x", "Retail/WTF/settings", "list.json"]);
    assert_eq!(b.shelf(Wow::Retail).installed(), Ok(vec![]));
    let list = String::from_utf8(b.folder.read("list.json").unwrap()).unwrap();
    assert!(!list.contains("Mod") && !list.contains("http") && !list.contains("invented"), "{list}");
}

#[test]
fn each_game_gets_its_own_file() {
    let mut b = Bench::new();
    b.file(1, 10, &[RETAIL], &[], &[("A/retail", b"")]);
    b.file(1, 11, &[FOREVER], &[], &[("A/forever", b"")]);
    b.file(2, 20, &[RETAIL], &[], &[("B/x", b"")]);
    b.file(3, 30, &[RETAIL, FOREVER], &[], &[("C/x", b"")]);
    for (wow, id) in [(Wow::Retail, 1), (Wow::Forever, 1), (Wow::Forever, 3)] {
        b.update(wow, id).unwrap();
    }
    assert!(b.update(Wow::Forever, 2).unwrap_err().to_string().contains("none for Forever"));
    assert!(b.update(Wow::Forever, 4).is_err());
    assert!(b.folder.read("Retail/AddOns/A/retail").is_some() && b.folder.read("Forever/AddOns/A/forever").is_some());
}

#[test]
fn a_wrong_download_changes_nothing() {
    let mut b = Bench::new();
    b.file(1, 10, &[RETAIL], &[], &[("A/old", b"")]);
    b.update(Wow::Retail, 1).unwrap();
    b.file(1, 11, &[RETAIL], &[], &[("A/new", &noise(9000, 1))]);
    let before = b.folder.files();
    let good = b.api.files[1].clone();
    let change = |key: &str, value: Value| {
        let mut file = good.clone();
        file[key] = value;
        file
    };
    for (wrong, says) in [
        (change("hashes", json!([{ "value": "a".repeat(40), "algo": 1 }])), "damaged"),
        (change("hashes", json!([])), "how to check"),
        (change("downloadUrl", json!("https://elsewhere.test/11.zip")), "not its own"),
        (change("downloadUrl", json!(null)), "website"),
        (change("isAvailable", json!(false)), "offer"),
        (change("fileStatus", json!(6)), "offer"),
        (change("modId", json!(2)), "offer"),
        (change("sortableGameVersions", json!(null)), "offer"),
    ] {
        b.api.files[1] = wrong;
        let why = b.update(Wow::Retail, 1).unwrap_err().to_string();
        assert!(why.contains(says), "{why}");
        assert!(b.folder.read("Retail/AddOns/A/old").is_some() && b.folder.read("Retail/AddOns/A/new").is_none());
    }
    b.api.files[1] = change("downloadUrl", json!(null));
    let page = "https://www.curseforge.com/wow/addons/1".to_string();
    assert_eq!(b.states(Wow::Retail), [(1, State::ByHand(Some(page)))]);
    b.api.files[1] = good;

    // It was started while the download ran, and the user stopped it.
    let shelf = b.shelf(Wow::Retail);
    let stop = AtomicBool::new(false);
    assert!(b.ask(|c| shelf.update(c, &b.server, 1, &stop, &|| failed("Close Retail first"))).is_err());
    stop.store(true, Relaxed);
    assert_eq!(b.ask(|c| shelf.update(c, &b.server, 1, &stop, &|| Ok(()))), Err(Error::Stopped));
    shelf.place.prepare().unwrap();
    std::fs::remove_dir(b.folder.path().join("Retail/.command-center-addons")).unwrap();
    assert_eq!(b.folder.files(), before);
    b.update(Wow::Retail, 1).unwrap();
    assert!(b.folder.read("Retail/AddOns/A/new").is_some());
}

#[test]
fn what_an_addon_needs() {
    let mut b = Bench::new();
    b.file(5, 50, &[FOREVER], &[], &[("E/x", b"")]);
    b.file(1, 10, &[RETAIL], &[2, 3, 5], &[("A/x", b"")]);
    b.file(2, 20, &[RETAIL], &[4, 1], &[("B/x", b"")]);
    b.file(3, 30, &[RETAIL], &[], &[("C/x", b"")]);
    b.file(4, 40, &[RETAIL], &[], &[("D/x", b"")]);
    b.update(Wow::Retail, 3).unwrap();
    let plan = b.ask(|c| b.shelf(Wow::Retail).plan(c, 1)).unwrap();
    assert_eq!(plan, Plan { ids: vec![4, 2, 1], needs: vec!["Mod 2".into(), "Mod 4".into()] });
    b.update(Wow::Retail, 1).unwrap();
    let checked = b.ask(|c| b.shelf(Wow::Retail).check(c)).unwrap();
    assert_eq!(checked[0].missing, ["Mod 2"]);
    assert!(checked[1].missing.is_empty());
}

/// With `CC_KEY`, a file that has a key, and `CC_ADDONS`, such as `retail 2382 3358`. Installs them into a folder of
/// its own.
#[test]
#[ignore = "needs the internet and a key"]
fn from_the_real_curseforge() {
    let key = std::fs::read_to_string(std::env::var("CC_KEY").unwrap()).unwrap();
    let key = Token::new(key.trim().into()).unwrap();
    let wanted = std::env::var("CC_ADDONS").unwrap();
    let mut words = wanted.split_whitespace();
    let game = words.next().unwrap();
    let wow = Wow::ALL.into_iter().find(|w| w.name().eq_ignore_ascii_case(game)).unwrap();
    let (net, b) = (Client::new().unwrap(), Bench::new());
    let (curse, shelf) = (Curse { web: &net, key: &key }, b.shelf(wow));
    let mut wrong = 0;
    for id in words.map(|id| id.parse().unwrap()) {
        let result = shelf.update(&curse, &net, id, &AtomicBool::new(false), &|| Ok(()));
        let folders = shelf.load().unwrap().into_iter().find(|a| a.id == id).map(|a| a.folders);
        println!("{id}: {result:?} {folders:?}");
        wrong += u32::from(result.is_err());
    }
    let checked = shelf.check(&curse).unwrap();
    assert!(checked.iter().all(|c| c.state == State::Current), "{checked:?}");
    println!("{} files, {wrong} did not work", b.folder.files().len());
    assert_eq!(wrong, 0);
}

#[test]
fn what_curseforge_says() {
    let mut b = Bench::new();
    b.file(1, 10, &[RETAIL], &[], &[("A/x", b"")]);
    b.file(2, 20, &[FOREVER], &[], &[("B/x", b"")]);
    let found = b.ask(|c| hits(c, Wow::Retail, "a & b/ü")).unwrap();
    assert_eq!(found, [Hit { id: 1, name: "Mod 1".into(), about: "Does things".into() }]);
    let asked = b.api.asked.lock().unwrap().pop().unwrap();
    assert!(asked.contains("searchFilter=a%20%26%20b%2F%C3%BC&") && asked.contains("gameVersionTypeId=517"));
    b.update(Wow::Retail, 1).unwrap();
    b.api.mods.clear();
    assert_eq!(b.states(Wow::Retail), [(1, State::Gone)]);
    for (status, error) in [(403, true), (401, true), (429, false), (500, false)] {
        b.api.status = status;
        let result = b.ask(|c| b.shelf(Wow::Retail).check(c));
        assert_eq!(result.unwrap_err() == Error::SignedOut, error, "{status}");
    }
}
