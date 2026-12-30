//! Against a server on this PC. Nothing here needs the internet.

use crate::account::Servers;
use crate::auth::Tokens;
use crate::{Account, Error, Playlist, SignIn, Song, Source, parse, store};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

const CLIENT: &str = "0123456789abcdef0123456789abcdef";

/// First line of each request, its `Authorization`, and its body.
type Asked = Arc<Mutex<Vec<(String, String, String)>>>;

/// Answers one request per connection, until the test ends.
fn server(answer: impl Fn(&str, &str, &str) -> (u16, Value) + Send + 'static) -> (Servers, Asked) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Asked::default();
    let seen = asked.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let (mut all, mut piece) = (Vec::new(), [0u8; 4096]);
            let (head, body) = loop {
                let n = stream.read(&mut piece).unwrap_or(0);
                all.extend_from_slice(&piece[..n]);
                let text = String::from_utf8_lossy(&all).into_owned();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length = header(head, "content-length").parse().unwrap_or(0);
                    if body.len() >= length {
                        break (head.to_owned(), body.to_owned());
                    }
                }
                assert!(n > 0, "cut off");
            };
            let line = head.lines().next().unwrap().trim_end_matches(" HTTP/1.1").to_owned();
            let bearer = header(&head, "authorization");
            let (status, json) = answer(&line, &bearer, &body);
            seen.lock().unwrap().push((line, bearer, body));
            let body = if json.is_null() { String::new() } else { json.to_string() };
            let length = body.len();
            let _ =
                write!(stream, "HTTP/1.1 {status} X\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}");
        }
    });
    (Servers { accounts: url.clone(), api: url }, asked)
}

fn header(head: &str, name: &str) -> String {
    let lines = head.lines().filter_map(|l| l.split_once(':'));
    lines.filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_owned()).next().unwrap_or_default()
}

/// Its place in Credential Manager is empty again afterwards, also if the test fails.
struct Place(String);

impl Place {
    fn new(name: &str) -> Place {
        Place(format!("command-center-test:spotify-{name}-{}", std::process::id()))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        store::delete(&self.0);
    }
}

fn account(place: &Place, servers: Servers) -> Account {
    Account::with(CLIENT, place.0.clone(), servers, Tokens { refresh: "refresh-1".into(), access: None })
}

fn tokens(n: u32) -> Value {
    json!({"access_token": format!("access-{n}"), "refresh_token": format!("refresh-{n}"), "expires_in": 3600})
}

fn song(id: &str) -> Value {
    json!({"uri": format!("spotify:track:{id}"), "name": id, "duration_ms": 1000, "artists": [{"name": "A"}, {"name": "B"}]})
}

#[test]
fn a_refused_token_is_renewed_and_kept() {
    let place = Place::new("renew");
    let (servers, asked) = server(|line, bearer, body| match line {
        "POST /api/token" if body.contains("refresh-1") => (200, tokens(2)),
        "POST /api/token" => (200, json!({"access_token": "access-3", "expires_in": 3600})),
        _ if bearer == "Bearer access-3" => (200, json!({"items": [], "next": null})),
        _ => (401, json!({"error": {"status": 401, "message": "The access token expired"}})),
    });
    let account = account(&place, servers);
    assert_eq!(account.playlists(), Ok(vec![]));
    assert_eq!(store::read(&place.0).as_deref(), Some("refresh-2"), "the third answer brought no new one");
    account.playlists().unwrap();
    assert_eq!(asked.lock().unwrap().iter().filter(|a| a.0.starts_with("POST")).count(), 2, "still good");
    account.forget();
    assert_eq!(store::read(&place.0), None);
    assert_eq!(account.playlists(), Err(Error::SignedOut));
}

#[test]
fn a_sign_in_that_ended_is_removed_and_others_are_not() {
    let place = Place::new("ended");
    store::write(&place.0, "refresh-1");
    let (servers, _) = server(|_, _, _| (503, Value::Null));
    assert!(matches!(account(&place, servers).playlists(), Err(Error::Refused(503, _))));
    assert!(store::read(&place.0).is_some(), "Spotify may be back in a minute");
    let (servers, _) = server(|_, _, _| (400, json!({"error": "invalid_grant"})));
    assert_eq!(account(&place, servers).playlists(), Err(Error::SignedOut));
    assert_eq!(store::read(&place.0), None);
}

#[test]
fn all_pages_of_playlists() {
    let place = Place::new("pages");
    let (servers, _) = server(|line, _, _| {
        let list =
            |id: &str, next: Value| json!({"items": [{"id": id, "name": id, "items": {"total": 3}}], "next": next});
        match line {
            "POST /api/token" => (200, tokens(2)),
            l if l.ends_with("offset=0") => (200, list("a", json!("more"))),
            _ => (200, list("b", Value::Null)),
        }
    });
    let names: Vec<String> = account(&place, servers).playlists().unwrap().into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["a", "b"]);
}

#[test]
fn a_song_starts_in_its_playlist_on_this_pc() {
    let place = Place::new("play");
    let (servers, asked) = server(|line, _, _| match line {
        "POST /api/token" => (200, tokens(2)),
        "GET /me/player/devices" => {
            (200, json!({"devices": [{"id": "x", "name": "Phone"}, {"id": "d1", "name": "this-pc"}]}))
        }
        l if l.starts_with("GET /me/tracks") => {
            (200, json!({"total": 3, "items": [{"track": song("new")}, {"track": song("b")}, {"track": song("c")}]}))
        }
        _ => (204, Value::Null),
    });
    let account = account(&place, servers);
    let clicked = Song { uri: "spotify:track:b".into(), ..Default::default() };
    account.play("this-pc", &Source::Playlist("p1".into()), 7, &clicked).unwrap();
    account.play("this-pc", &Source::Liked, 0, &clicked).unwrap();
    let asked = asked.lock().unwrap();
    let played: Vec<_> = asked.iter().filter(|a| a.0 == "PUT /me/player/play?device_id=d1").collect();
    let body = |i: usize| serde_json::from_str::<Value>(&played[i].2).unwrap();
    assert_eq!(body(0), json!({"context_uri": "spotify:playlist:p1", "offset": {"position": 7}}));
    assert_eq!(body(1)["uris"], json!(["spotify:track:b", "spotify:track:c"]), "goes on from the one clicked");
    drop(asked);
    assert_eq!(account.play("other", &Source::Liked, 0, &clicked), Err(Error::NoDevice));
    assert_eq!(account.play("this-pc", &Source::Playlist("../me".into()), 0, &clicked), Err(Error::Garbled));
    assert_eq!(account.songs(&Source::Playlist("../me".into()), 0), Err(Error::Garbled));
}

#[test]
fn liking_and_shuffling_liked_songs() {
    let place = Place::new("like");
    let (servers, asked) = server(|line, _, _| match line {
        "POST /api/token" => (200, tokens(2)),
        "GET /me/player/devices" => (200, json!({"devices": [{"id": "d1", "name": "this-pc"}]})),
        l if l.starts_with("GET /me/library/contains") => (200, json!([true])),
        l if l.starts_with("GET /me/tracks") => (200, json!({"total": 1000, "items": [{"track": song("a")}]})),
        _ => (200, Value::Null),
    });
    let account = account(&place, servers);
    assert_eq!(account.likes("spotify:track:a"), Ok(true));
    account.like("spotify:track:a", true).unwrap();
    account.like("spotify:track:a", false).unwrap();
    account.shuffle_liked("this-pc").unwrap();
    let asked = asked.lock().unwrap();
    let lines: Vec<&str> = asked.iter().map(|a| a.0.as_str()).collect();
    assert!(lines.contains(&"PUT /me/library?uris=spotify%3Atrack%3Aa"));
    assert!(lines.contains(&"DELETE /me/library?uris=spotify%3Atrack%3Aa"));
    assert_eq!(lines.iter().filter(|l| l.starts_with("GET /me/tracks?limit=20")).count(), 5);
}

#[test]
fn what_cannot_be_played_keeps_its_place() {
    let list = parse::songs(&json!({"total": 4, "items": [
        {"item": song("a")},
        {"item": null},
        {"item": {"uri": "spotify:local:x:y:z:1", "name": "Mine", "artists": []}},
        {"track": song("d")},
    ]}))
    .unwrap();
    let uris: Vec<&str> = list.songs.iter().map(|s| s.uri.as_str()).collect();
    assert_eq!(uris, ["spotify:track:a", "", "", "spotify:track:d"]);
    assert_eq!((list.songs[0].artist.as_str(), list.songs[2].title.as_str()), ("A, B", "Mine"));
    assert_eq!(parse::songs(&json!({"error": 1})), None);
}

#[test]
fn playlists_with_old_and_new_names() {
    let list = parse::playlists(&json!({"items": [
        {"id": "a1", "name": "One", "owner": {"display_name": "Me"}, "items": {"total": 5}},
        {"id": "b2", "name": "Two", "owner": {"display_name": null}, "tracks": {"total": 6}},
        {"id": "../c", "name": "Bad"},
        null,
    ]}));
    let one = |id: &str, name: &str, owner: &str, songs| Playlist {
        id: id.into(),
        name: name.into(),
        owner: owner.into(),
        songs,
    };
    assert_eq!(list, Some(vec![one("a1", "One", "Me", 5), one("b2", "Two", "", 6)]));
}

#[test]
fn signing_in_with_a_browser() {
    let place = Place::new("sign-in");
    let (servers, asked) = server(|_, _, _| (200, tokens(1)));
    assert!(SignIn::with("too short", place.0.clone(), servers.clone(), 0).is_err());
    let sign_in = SignIn::with(CLIENT, place.0.clone(), servers, 0).unwrap();
    let url = sign_in.url().unwrap();
    let query = |name: &str| url.split(['?', '&']).find_map(|p| p.strip_prefix(name)).unwrap().to_owned();
    let (state, back) = (query("state="), query("redirect_uri="));
    let address = back.replace("%3A", ":").replace("%2F", "/");
    let host = address.trim_start_matches("http://").trim_end_matches("/login").to_owned();
    let waiting = std::thread::spawn(move || sign_in.finish().map(drop));
    let visit = |path: String| {
        let mut stream = TcpStream::connect(&host).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut page = String::new();
        stream.read_to_string(&mut page).unwrap();
        page
    };
    assert!(visit("/login?code=evil&state=guess".into()).starts_with("HTTP/1.1 404"));
    assert!(visit(format!("/login?code=good&state={state}")).contains("Signed in"));
    assert_eq!(waiting.join().unwrap(), Ok(()));
    assert_eq!(store::read(&place.0).as_deref(), Some("refresh-1"));
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].2.contains("code=good") && asked[0].2.contains("code_verifier="));
}

#[test]
fn giving_up_ends_the_wait() {
    let place = Place::new("give-up");
    let sign_in = SignIn::with(CLIENT, place.0.clone(), Servers::default(), 0).unwrap();
    let stop = sign_in.stop();
    let waiting = std::thread::spawn(move || sign_in.finish().map(drop));
    stop.stop();
    assert_eq!(waiting.join().unwrap(), Err(Error::Cancelled));
}
