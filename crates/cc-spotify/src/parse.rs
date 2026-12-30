//! From Spotify's answers to plain data. They come from a stranger, so everything is checked and cut to size.

use crate::{Playlist, Song, Songs};
use serde_json::Value;

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().chars().take(512).collect()
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap_or_default().min(1_000_000) as usize
}

pub fn is_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Songs and episodes. Local files have an address too, but Spotify cannot play them.
pub fn is_playable(uri: &str) -> bool {
    let id = uri.strip_prefix("spotify:track:").or_else(|| uri.strip_prefix("spotify:episode:"));
    id.is_some_and(is_id)
}

/// `None` if it is no list at all.
pub fn playlists(json: &Value) -> Option<Vec<Playlist>> {
    let one = |value: &Value| {
        let id = value["id"].as_str().filter(|id| is_id(id))?.to_owned();
        let owner = text(&value["owner"]["display_name"]);
        // `tracks` is the old name.
        let count = if value["items"].is_object() { &value["items"] } else { &value["tracks"] };
        Some(Playlist { id, name: text(&value["name"]), owner, songs: number(&count["total"]) })
    };
    Some(json["items"].as_array()?.iter().filter_map(one).collect())
}

pub fn songs(json: &Value) -> Option<Songs> {
    let one = |entry: &Value| {
        // Playlists say `item`, liked songs say `track`.
        let item = if entry["item"].is_object() { &entry["item"] } else { &entry["track"] };
        let artists = item["artists"].as_array().map(Vec::as_slice).unwrap_or_default();
        let artists: Vec<String> =
            artists.iter().take(8).map(|a| text(&a["name"])).filter(|name| !name.is_empty()).collect();
        let artist = if artists.is_empty() { text(&item["show"]["name"]) } else { artists.join(", ") };
        Song {
            uri: item["uri"].as_str().filter(|uri| is_playable(uri)).unwrap_or_default().to_owned(),
            title: text(&item["name"]),
            artist,
            duration_ms: item["duration_ms"].as_u64().unwrap_or_default(),
        }
    };
    Some(Songs { songs: json["items"].as_array()?.iter().map(one).collect(), total: number(&json["total"]) })
}

/// The id of the device called `name`. If several are, the one that plays.
pub fn device(json: &Value, name: &str) -> Option<String> {
    let devices = json["devices"].as_array()?;
    let usable = devices.iter().filter(|d| d["name"] == name && d["is_restricted"] != true);
    let ours = usable.max_by_key(|d| d["is_active"] == true)?;
    ours["id"].as_str().filter(|id| crate::auth::plain(id)).map(str::to_owned)
}
