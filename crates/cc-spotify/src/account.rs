//! Calls for the user who signed in.

use crate::auth::{self, Tokens, escape};
use crate::{Error, PAGE, Playlist, Result, Song, Songs, Source, parse, random, store};
use cc_net::{Client, Response};
use serde_json::{Value, json};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

const MOST: usize = 4 * 1024 * 1024;
/// Playlists, at most.
const PLAYLISTS: usize = 1000;
/// Liked songs are no list that Spotify can start, so this many are handed over one by one.
const HANDED: usize = 100;
/// Shuffled ones come from this many places of the list.
const PLACES: usize = 5;

#[derive(Clone)]
pub struct Servers {
    pub accounts: String,
    pub api: String,
}

impl Default for Servers {
    fn default() -> Servers {
        Servers { accounts: "https://accounts.spotify.com".into(), api: "https://api.spotify.com/v1".into() }
    }
}

/// Somebody who signed in. Any number of threads can use it at once.
pub struct Account {
    client_id: String,
    /// In Credential Manager.
    place: String,
    servers: Servers,
    tokens: Mutex<Tokens>,
}

#[derive(Clone, Copy)]
enum Ask<'a> {
    Get,
    Put(&'a Value),
    Delete,
}

impl Account {
    /// The one who signed in through this app of theirs before. Asks nobody.
    pub fn kept(client_id: &str) -> Option<Account> {
        let place = store::place(client_id);
        let tokens = Tokens { refresh: store::read(&place)?, access: None };
        Some(Account::with(client_id, place, Servers::default(), tokens))
    }

    pub(crate) fn with(client_id: &str, place: String, servers: Servers, tokens: Tokens) -> Account {
        Account { client_id: client_id.into(), place, servers, tokens: Mutex::new(tokens) }
    }

    pub(crate) fn keep(&self) {
        store::write(&self.place, &self.tokens().refresh);
    }

    /// Signs out on this PC.
    pub fn forget(&self) {
        let mut tokens = self.tokens();
        *tokens = Tokens { refresh: String::new(), access: None };
        store::delete(&self.place);
    }

    /// In the order the user gave them.
    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let client = Client::new()?;
        let mut all = Vec::new();
        for offset in (0..PLAYLISTS).step_by(PAGE) {
            let json = self.get(&client, &format!("/me/playlists?limit={PAGE}&offset={offset}"))?;
            all.extend(parse::playlists(&json).ok_or(Error::Garbled)?);
            if json["next"].is_null() {
                break;
            }
        }
        Ok(all)
    }

    /// [`PAGE`] songs from the one at `offset`.
    pub fn songs(&self, source: &Source, offset: usize) -> Result<Songs> {
        self.some_songs(&Client::new()?, source, offset, PAGE)
    }

    fn some_songs(&self, client: &Client, source: &Source, offset: usize, limit: usize) -> Result<Songs> {
        let list = match source {
            Source::Liked => "/me/tracks".into(),
            Source::Playlist(id) if parse::is_id(id) => format!("/playlists/{id}/items"),
            Source::Playlist(_) => return Err(Error::Garbled),
        };
        let json = self.get(client, &format!("{list}?limit={limit}&offset={offset}"))?;
        parse::songs(&json).ok_or(Error::Garbled)
    }

    /// Plays the list on the device called `device`, beginning with `song`, which is the one at `index`.
    pub fn play(&self, device: &str, source: &Source, index: usize, song: &Song) -> Result<()> {
        let client = Client::new()?;
        let body = match source {
            Source::Playlist(id) if !parse::is_id(id) => return Err(Error::Garbled),
            Source::Playlist(id) => {
                json!({"context_uri": format!("spotify:playlist:{id}"), "offset": {"position": index}})
            }
            Source::Liked => {
                let mut uris = Vec::new();
                for offset in (index..index + HANDED).step_by(PAGE) {
                    let songs = self.some_songs(&client, source, offset, PAGE)?;
                    uris.extend(songs.songs.into_iter().map(|s| s.uri).filter(|uri| !uri.is_empty()));
                    if offset + PAGE >= songs.total {
                        break;
                    }
                }
                // The list may have moved since it was shown.
                match uris.iter().position(|uri| *uri == song.uri) {
                    Some(at) => drop(uris.drain(..at)),
                    None => uris.insert(0, song.uri.clone()),
                }
                json!({"uris": uris, "offset": {"uri": song.uri}})
            }
        };
        self.start(&client, device, &body)
    }

    /// Plays liked songs from all over the list, on the device called `device`.
    pub fn shuffle_liked(&self, device: &str) -> Result<()> {
        let client = Client::new()?;
        let each = HANDED / PLACES;
        let first = self.some_songs(&client, &Source::Liked, 0, 1)?;
        let pages = first.total.div_ceil(each);
        let mut places: Vec<usize> = (0..pages).collect();
        random::shuffle(&mut places)?;
        let mut uris = Vec::new();
        for page in places.into_iter().take(PLACES) {
            let songs = self.some_songs(&client, &Source::Liked, page * each, each)?;
            uris.extend(songs.songs.into_iter().map(|s| s.uri).filter(|uri| !uri.is_empty()));
        }
        if uris.is_empty() {
            return Ok(());
        }
        random::shuffle(&mut uris)?;
        self.start(&client, device, &json!({"uris": uris}))
    }

    fn start(&self, client: &Client, device: &str, body: &Value) -> Result<()> {
        let devices = self.get(client, "/me/player/devices")?;
        let id = parse::device(&devices, device).ok_or(Error::NoDevice)?;
        self.call(client, &format!("/me/player/play?device_id={id}"), Ask::Put(body)).map(drop)
    }

    /// Whether the song is among the liked ones.
    pub fn likes(&self, uri: &str) -> Result<bool> {
        let json = self.get(&Client::new()?, &format!("/me/library/contains?uris={}", escape(uri)))?;
        json[0].as_bool().ok_or(Error::Garbled)
    }

    pub fn like(&self, uri: &str, on: bool) -> Result<()> {
        let nothing = json!({});
        let ask = if on { Ask::Put(&nothing) } else { Ask::Delete };
        self.call(&Client::new()?, &format!("/me/library?uris={}", escape(uri)), ask).map(drop)
    }

    fn get(&self, client: &Client, path: &str) -> Result<Value> {
        serde_json::from_slice(&self.call(client, path, Ask::Get)?.body).map_err(|_| Error::Garbled)
    }

    fn call(&self, client: &Client, path: &str, ask: Ask) -> Result<Response> {
        let mut access = self.access(None)?;
        let mut answer = self.once(client, path, ask, &access)?;
        if answer.status == 401 {
            access = self.access(Some(&access))?;
            answer = self.once(client, path, ask, &access)?;
        }
        match answer.status {
            200..=299 => Ok(answer),
            429 => Err(Error::TooMany),
            status => {
                let json: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
                let why = json["error"]["message"].as_str().unwrap_or_default();
                Err(Error::Refused(status, why.chars().take(200).collect()))
            }
        }
    }

    fn once(&self, client: &Client, path: &str, ask: Ask, access: &str) -> Result<Response> {
        let url = format!("{}{path}", self.servers.api);
        let bearer = format!("Bearer {access}");
        let headers = [("Authorization", bearer.as_str()), ("Content-Type", "application/json")];
        Ok(match ask {
            Ask::Get => client.get(&url, &headers[..1], MOST)?,
            Ask::Put(body) => client.put(&url, &headers, body.to_string().as_bytes(), MOST)?,
            Ask::Delete => client.delete(&url, &headers[..1], MOST)?,
        })
    }

    fn tokens(&self) -> MutexGuard<'_, Tokens> {
        self.tokens.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One that is still good, and not `refused`. Others wait meanwhile: a token can be renewed only once.
    fn access(&self, refused: Option<&str>) -> Result<String> {
        let mut tokens = self.tokens();
        if let Some((access, until)) = &tokens.access
            && *until > Instant::now()
            && refused != Some(access)
        {
            return Ok(access.clone());
        }
        if tokens.refresh.is_empty() {
            return Err(Error::SignedOut);
        }
        match auth::renew(&self.servers.accounts, &self.client_id, &tokens.refresh) {
            Ok(new) => {
                if new.refresh != tokens.refresh {
                    store::write(&self.place, &new.refresh);
                }
                *tokens = new;
                tokens.access.as_ref().map(|a| a.0.clone()).ok_or(Error::Garbled)
            }
            Err(Error::SignedOut) => {
                *tokens = Tokens { refresh: String::new(), access: None };
                store::delete(&self.place);
                Err(Error::SignedOut)
            }
            Err(e) => Err(e),
        }
    }
}
