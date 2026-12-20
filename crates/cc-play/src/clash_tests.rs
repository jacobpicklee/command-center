use super::*;
use std::cell::RefCell;
use std::collections::HashMap;

const SECRET: &str = "invented-token-1234";
const PASSWORD: &str = "invented password";
const METADATA: &str = "https://corporateclash.net/api/launcher/v1/metadata";
const LOGIN: &str = "https://corporateclash.net/api/launcher/v1/login";
const REGISTER: &str = "https://corporateclash.net/api/launcher/v1/register";
const REVOKE: &str = "https://corporateclash.net/api/launcher/v1/revoke_self";

/// Answers from a list, and remembers the questions as `METHOD url`, headers and body.
#[derive(Default)]
struct Fake {
    answers: HashMap<String, (u16, String)>,
    asked: RefCell<Vec<(String, Vec<String>, String)>>,
}

impl Fake {
    fn with(mut self, url: &str, status: u16, body: impl ToString) -> Fake {
        self.answers.insert(url.into(), (status, body.to_string()));
        self
    }
    fn ask(&self, method: &str, url: &str, headers: &[cc_net::Header], body: &[u8]) -> cc_net::Result<Response> {
        let headers = headers.iter().map(|(name, value)| format!("{name}: {value}")).collect();
        let body = String::from_utf8(body.to_vec()).unwrap();
        self.asked.borrow_mut().push((format!("{method} {url}"), headers, body));
        let offline = || cc_net::Error::Offline("invented".into());
        let (status, body) = self.answers.get(url).cloned().ok_or_else(offline)?;
        Ok(Response { status, body: body.into_bytes() })
    }
}

impl Web for Fake {
    fn get(&self, url: &str, headers: &[cc_net::Header], _: usize) -> cc_net::Result<Response> {
        self.ask("GET", url, headers, b"")
    }
    fn post(&self, url: &str, headers: &[cc_net::Header], body: &[u8], _: usize) -> cc_net::Result<Response> {
        self.ask("POST", url, headers, body)
    }
}

fn token() -> Token {
    Token::new(SECRET.into()).unwrap()
}

fn why<T>(result: Result<T>) -> String {
    match result {
        Err(Error::Failed(why)) => why,
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("it worked"),
    }
}

/// A complete answer, to be changed by tests.
fn metadata() -> Value {
    json!({
        "bad_token": false,
        "realms": [
            { "slug": "test", "hostname": "elsewhere.example" },
            {
                "slug": "production",
                "hostname": "gs.corporateclash.net",
                "closed": false,
                "closed_reason": "Invented reason",
                "manifests": {
                    "windows": "https://corporateclash.net/m/windows",
                    "macos": "https://corporateclash.net/m/macos",
                    "resources": "https://corporateclash.net/m/resources",
                },
                "downloadservers": [{ "name": "Cloudflare", "base_url": "https://files.corporateclash.net/" }],
            },
        ],
    })
}

/// `metadata` with one thing of the realm changed.
fn changed(name: &str, value: Value) -> Value {
    let mut all = metadata();
    all["realms"][1][name] = value;
    all
}

fn manifest(paths: &[&str]) -> Value {
    let sha1 = "a9993e364706816aba3e25717850c26c9cd0d89d";
    let entry = |path: &&str| json!({ "fileName": "x", "filePath": path, "sha1": sha1, "compressed_sha1": "" });
    json!({ "manifestVersion": 3, "files": paths.iter().map(entry).collect::<Vec<_>>() })
}

fn with_manifests(metadata: Value) -> Fake {
    Fake::default()
        .with(METADATA, 200, metadata)
        .with("https://corporateclash.net/m/windows", 200, manifest(&["Game.exe", "etc/a b#1.cfg"]))
        .with("https://corporateclash.net/m/resources", 200, manifest(&["resources/default/one.mf"]))
}

#[test]
fn status_of_an_open_game() {
    let info = r#"{"num_toons":15,"production_closed":false,"production_closed_reason":"","version":"v1.12.3"}"#;
    let net = Fake::default().with(GAME_INFO, 200, info).with(LAUNCHER_VERSION, 200, "23\n");
    let expected = Status { version: "v1.12.3".into(), players: Some(15), closed: None, notice: None };
    assert_eq!(status(&net), Ok(expected));
}

#[test]
fn status_of_a_closed_game_with_a_new_launcher() {
    let info = json!({ "num_toons": -1, "production_closed": true, "production_closed_reason": "Back\r\nsoon" });
    let net = Fake::default().with(GAME_INFO, 200, info).with(LAUNCHER_VERSION, 200, "24");
    let found = status(&net).unwrap();
    assert_eq!((found.version.as_str(), found.players), ("", None));
    assert_eq!(found.closed.as_deref(), Some("Back soon"));
    assert!(found.notice.unwrap().contains("official launcher has changed"));

    let net = Fake::default().with(GAME_INFO, 200, r#"{"production_closed":true}"#).with(LAUNCHER_VERSION, 500, "x");
    let found = status(&net).unwrap();
    assert!(found.closed.is_some() && found.notice.is_none());
}

#[test]
fn status_that_cannot_be_read() {
    assert_eq!(why(status(&Fake::default())), "No connection: invented");
    assert!(why(status(&Fake::default().with(GAME_INFO, 503, "{}"))).contains("503"));
    for wrong in ["", "[]", "null", "<html>", "{", "\"text\""] {
        assert_eq!(why(status(&Fake::default().with(GAME_INFO, 200, wrong))), NONSENSE);
    }
}

#[test]
fn signing_in() {
    let net = Fake::default().with(REGISTER, 200, json!({ "status": true, "token": SECRET, "message": "Hello" }));
    assert!(sign_in(&net, "somebody", PASSWORD) == Ok(token()));
    let asked = net.asked.borrow();
    assert_eq!(asked[0].0, format!("POST {REGISTER}"));
    assert_eq!(asked[0].1, ["Content-Type: application/json"]);
    let body: Value = serde_json::from_str(&asked[0].2).unwrap();
    assert_eq!(body, json!({ "username": "somebody", "password": PASSWORD, "friendly": "command-center" }));
}

#[test]
fn signing_in_is_refused() {
    let refused = |status, body: Value| why(sign_in(&Fake::default().with(REGISTER, status, body), "a", PASSWORD));
    assert_eq!(refused(200, json!({ "status": false, "message": "Wrong password" })), "Wrong password");
    assert_eq!(refused(403, json!({ "status": false, "message": "", "reason": "Banned" })), "Banned");
    assert!(refused(200, json!({ "status": false, "reason": 3, "toonstep": true })).contains("e-mail"));
    assert_eq!(refused(200, json!({ "status": false, "toonstep": true, "message": "See mail" })), "See mail");
    assert!(refused(500, json!({})).contains("500"));
    assert!(!refused(200, json!({ "status": false, "message": ["a"] })).is_empty());
    for token in [json!(null), json!(""), json!(5), json!("a\r\nb")] {
        assert_eq!(refused(200, json!({ "status": true, "token": token })), NONSENSE);
    }
    let net = Fake::default();
    assert!(sign_in(&net, " ", PASSWORD).is_err() && sign_in(&net, "a", "").is_err());
    assert!(net.asked.borrow().is_empty());
}

#[test]
fn signing_out() {
    let out = |status, body: Value| sign_out(&Fake::default().with(REVOKE, status, body), &token());
    assert_eq!(out(200, json!({ "status": true })), Ok(()));
    assert_eq!(out(401, json!({ "bad_token": true, "status": false })), Ok(()));
    assert_eq!(why(out(200, json!({ "status": false, "message": "No" }))), "No");
    assert!(out(502, json!("")).is_err());

    let net = Fake::default().with(REVOKE, 200, json!({ "status": true }));
    sign_out(&net, &token()).unwrap();
    assert_eq!(net.asked.borrow()[0].1, [format!("Authorization: Bearer {SECRET}")]);
}

#[test]
fn a_bad_token_means_signing_in_again() {
    let bad = json!({ "bad_token": true, "status": false, "message": "Unknown" });
    let net = Fake::default().with(METADATA, 401, &bad).with(REGISTER, 200, &bad);
    assert_eq!(files(&net, &token()), Err(Error::SignedOut));
    assert_eq!(sign_in(&net, "a", "b"), Err(Error::SignedOut));
    let net = Fake::default().with(METADATA, 200, metadata()).with(LOGIN, 200, bad);
    assert_eq!(launch(&net, Path::new("x"), &token(), "a", None).err(), Some(Error::SignedOut));
}

#[test]
fn the_files_of_both_manifests() {
    let net = with_manifests(metadata());
    let files = files(&net, &token()).unwrap();
    let found: Vec<_> = files.iter().map(|f| (f.path.as_str(), f.url.as_str())).collect();
    let base = "https://files.corporateclash.net";
    assert_eq!(
        found,
        [
            ("resources/default/one.mf", &*format!("{base}/resources/resources/default/one.mf.gz")),
            ("Game.exe", &*format!("{base}/windows/Game.exe.gz")),
            ("etc/a b#1.cfg", &*format!("{base}/windows/etc/a%20b%231.cfg.gz")),
        ]
    );
    assert_eq!(files[0].sha1, sha1::of(b"abc").unwrap());
    for (url, headers, _) in net.asked.borrow().iter().skip(1) {
        assert!(headers.is_empty(), "{url} does not need the token");
    }
}

#[test]
fn another_download_server_names_files_by_hash() {
    let path_and_platform = sha1::to_hex(&sha1::of(b"Game.exewindows").unwrap());
    assert_eq!(key("Other", "Game.exe"), Ok(path_and_platform));
    assert_eq!(key(" CloudFlare 2", "resources/a"), Ok("resources/resources/a.gz".into()));
}

#[test]
fn damaged_lists_are_refused_whole() {
    let mut no_path = manifest(&["a", "b"]);
    no_path["files"][1]["filePath"] = json!(7);
    let mut no_hash = manifest(&["a", "b"]);
    no_hash["files"][1]["sha1"] = json!("abc");
    for wrong in [json!({}), json!([]), json!({ "files": [] }), json!({ "files": {} }), no_path, no_hash] {
        let net = with_manifests(metadata()).with("https://corporateclash.net/m/windows", 200, &wrong);
        assert!(files(&net, &token()).is_err(), "{wrong}");
    }
    let net = with_manifests(metadata()).with("https://corporateclash.net/m/windows", 404, manifest(&["a"]));
    assert!(why(files(&net, &token())).contains("404"));
}

#[test]
fn addresses_stay_with_the_game() {
    for good in ["https://corporateclash.net/a", "https://r2.prod.CorporateClash.net/", "https://corporateclash.net"] {
        assert!(is_their_url(good), "{good}");
    }
    for wrong in [
        "http://corporateclash.net/",
        "HTTPS://corporateclash.net/",
        "https://example.com/",
        "https://corporateclash.net.example.com/",
        "https://notcorporateclash.net/",
        "https://corporateclash.net@example.com/",
        "https://a:b@corporateclash.net/",
        "https://example.com/.corporateclash.net/",
        "https://example.com?.corporateclash.net/",
        "https://example.com#.corporateclash.net/",
        r"https://example.com\.corporateclash.net/",
        "https://corporateclash.net:8443/",
        "https://.corporateclash.net/",
        "https://corporateclash.net/a b",
        "https://corporateclash.net/a\r\nb",
        "https://corporateclash.net/?a=",
        "https://corporateclash.net/#",
        "https://",
        "file:///C:/corporateclash.net/",
        "",
    ] {
        assert!(!is_their_url(wrong), "{wrong}");
    }
}

#[test]
fn other_addresses_are_refused() {
    let elsewhere = "https://example.com/";
    for wrong in [
        changed("manifests", json!({ "windows": elsewhere, "resources": elsewhere })),
        changed("manifests", json!({ "windows": "https://corporateclash.net/m/windows" })),
        changed("manifests", json!([])),
        changed("downloadservers", json!([{ "name": "Cloudflare", "base_url": elsewhere }])),
        changed("downloadservers", json!([{ "name": "Cloudflare", "base_url": "https://files.corporateclash.net" }])),
        changed("downloadservers", json!([])),
        changed("downloadservers", json!(null)),
    ] {
        let net = with_manifests(wrong.clone()).with(elsewhere, 200, manifest(&["a"]));
        assert_eq!(why(files(&net, &token())), ELSEWHERE, "{wrong}");
        assert!(net.asked.borrow().iter().all(|asked| !asked.0.contains("example.com")));
    }
    for host in ["example.com", "gs.corporateclash.net.example.com", "gs.corporateclash.net:x", "a b", ""] {
        let net = Fake::default().with(METADATA, 200, changed("hostname", json!(host)));
        assert_eq!(why(launch(&net, Path::new("x"), &token(), "a", None)), ELSEWHERE, "{host}");
        assert_eq!(net.asked.borrow().len(), 1, "no play cookie was asked for");
    }
}

#[test]
fn launching() {
    let cookie = "invented-cookie";
    let net = Fake::default().with(METADATA, 200, metadata()).with(
        LOGIN,
        200,
        json!({ "status": true, "success": true, "token": cookie }),
    );
    let launch = launch(&net, Path::new(r"C:\Games\Clash"), &token(), "One", Some(0)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(launch.exe, Path::new(r"C:\Games\Clash\CorporateClash.exe"));
    assert_eq!(launch.folder, Path::new(r"C:\Games\Clash"));
    let expected = [
        ("TT_PLAYCOOKIE", cookie),
        ("TT_GAMESERVER", "gs.corporateclash.net"),
        ("LAUNCHER_USER", "One"),
        ("REALM", "production"),
        ("SENTRY_ENVIRONMENT", "production"),
        ("FORCE_TOON_SLOT", "0"),
    ];
    assert_eq!(launch.environment, expected.map(|(name, value)| (name, value.to_string())));
    let asked = net.asked.borrow();
    assert_eq!(asked[1].0, format!("POST {LOGIN}"));
    assert_eq!(asked[1].1, [format!("Authorization: Bearer {SECRET}"), "x-realm: production".into()]);
}

#[test]
fn without_a_toon_the_game_asks() {
    let answer = json!({ "status": true, "token": "invented" });
    let net = Fake::default().with(METADATA, 200, metadata()).with(LOGIN, 200, answer);
    let launch = launch(&net, Path::new("x"), &token(), "One", None).unwrap_or_else(|e| panic!("{e}"));
    assert!(launch.environment.iter().all(|(name, _)| *name != "FORCE_TOON_SLOT"));
}

#[test]
fn launching_is_refused() {
    let refused = |net: &Fake| why(launch(net, Path::new("x"), &token(), "One", None));
    let net = Fake::default().with(METADATA, 200, changed("closed", json!(true)));
    assert_eq!(refused(&net), "Invented reason");
    assert_eq!(net.asked.borrow().len(), 1, "no play cookie was asked for");

    let login =
        |status, body: Value| refused(&Fake::default().with(METADATA, 200, metadata()).with(LOGIN, status, body));
    assert_eq!(login(200, json!({ "status": false, "message": "Queue full" })), "Queue full");
    assert_eq!(login(200, json!({ "status": true, "success": false, "message": "No", "token": "x" })), "No");
    assert_eq!(login(200, json!({ "status": true })), NONSENSE);
    assert_eq!(login(200, json!({ "status": true, "token": "a\u{0}b" })), NONSENSE);
    assert!(login(504, json!("gateway")).contains("504"));

    let no_realm = Fake::default().with(METADATA, 200, json!({ "realms": [{ "slug": "test" }] }));
    assert!(refused(&no_realm).contains("may not play"));
    let no_answer = Fake::default().with(METADATA, 200, json!({ "message": "Maintenance" }));
    assert_eq!(refused(&no_answer), "Maintenance");
}

/// A server that repeats what it was sent must not get it onto the screen or into the log.
#[test]
fn secrets_never_show() {
    let echo = json!({
        "status": false,
        "token": "invented-cookie",
        "message": format!("bad: Bearer {SECRET} {PASSWORD} invented-cookie"),
        "reason": format!("{SECRET} {PASSWORD} invented-cookie"),
    });
    let mut closed = changed("closed", json!(true));
    closed["realms"][1]["closed_reason"] = json!(format!("closed for {SECRET}"));
    let closed = Fake::default().with(METADATA, 200, closed);
    let all = Fake::default().with(REGISTER, 200, &echo).with(REVOKE, 200, &echo).with(METADATA, 200, &echo);
    let login = Fake::default().with(METADATA, 200, metadata()).with(LOGIN, 200, &echo);
    let broken = format!("{{\"status\": {SECRET}");
    let broken = Fake::default().with(METADATA, 200, &broken).with(REGISTER, 200, &broken);
    let play = |net: &Fake| launch(net, Path::new("x"), &token(), "a", None).err();
    let errors = [
        sign_in(&all, "a", PASSWORD).err(),
        sign_out(&all, &token()).err(),
        files(&all, &token()).err(),
        play(&all),
        play(&login),
        play(&closed),
        files(&broken, &token()).err(),
        sign_in(&broken, "a", PASSWORD).err(),
    ];
    for error in errors {
        let error = error.expect("refused");
        let text = format!("{error} {error:?}");
        for secret in [SECRET, PASSWORD, "invented-cookie"] {
            assert!(!text.contains(secret), "{text}");
        }
    }
}
