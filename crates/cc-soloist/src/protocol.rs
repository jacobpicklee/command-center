//! What Soloist says and understands: JSON objects with a `type`.

use crate::{Command, Playback, Position, Repeat, Status, Track};
use serde_json::{Value, json};

/// Entries of the queue, at most.
pub const QUEUE: usize = 100;
/// After a change Soloist sends only the beginning of the queue, and more when asked.
pub const BEGINNING: usize = 10;

pub fn get_state() -> Value {
    json!({"type": "command", "command": "get_state"})
}

pub fn get_queue() -> Value {
    json!({"type": "command", "command": "get_queue", "limit": QUEUE})
}

pub fn messages(command: &Command) -> Result<Vec<Value>, String> {
    let one = match command {
        Command::Play => json!({"command": "play"}),
        Command::Pause => json!({"command": "pause"}),
        // Going to an entry of the queue is many of these, see `queue_jump`.
        Command::Next | Command::SkipTo { .. } => json!({"command": "skip_next"}),
        Command::Previous => json!({"command": "skip_prev"}),
        Command::Seek(position) => json!({"command": "seek", "position_ms": position}),
        Command::Volume(volume @ 0..=100) => json!({"command": "set_volume", "volume": volume}),
        Command::Volume(_) => return Err("Volume must be between 0 and 100.".into()),
        Command::Shuffle(on) => json!({"command": "set_shuffle", "enabled": on}),
        Command::Repeat(mode) => {
            // Two switches in Soloist, so the other one goes off first.
            let (off, set, on) = match mode {
                Repeat::Off => ("set_repeat_track", "set_repeat_context", false),
                Repeat::All => ("set_repeat_track", "set_repeat_context", true),
                Repeat::Track => ("set_repeat_context", "set_repeat_track", true),
            };
            return Ok(vec![
                json!({"type": "command", "command": off, "enabled": false}),
                json!({"type": "command", "command": set, "enabled": on}),
            ]);
        }
        Command::Start(uri) | Command::Enqueue(uri) if !uri.starts_with("spotify:") => {
            return Err("This is nothing that Spotify can play.".into());
        }
        Command::Start(uri) => json!({"command": "play", "uri": uri}),
        Command::Enqueue(uri) => json!({"command": "add_to_queue", "uri": uri}),
        Command::Activate => json!({"command": "activate"}),
    };
    let mut one = one;
    one["type"] = json!("command");
    Ok(vec![one])
}

/// Whether this is what Soloist says first to everyone who connects.
pub fn is_greeting(event: &Value) -> bool {
    event["type"] == "auth_state"
        && event["logged_in"].is_boolean()
        && event["is_active"].is_boolean()
        && event["device_name"].is_string()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().chars().take(512).collect()
}

fn track(value: &Value) -> Track {
    let decorations = &value["decorations"];
    let creators = decorations["creators"].as_array().map(Vec::as_slice).unwrap_or_default();
    let artists: Vec<String> = creators
        .iter()
        .take(8)
        .map(|creator| text(&creator["entity"]["decorations"]["identity"]["name"]))
        .filter(|name| !name.is_empty())
        .collect();
    Track {
        uri: text(&value["uri"]),
        queue_id: String::new(),
        title: text(&decorations["identity"]["name"]),
        artist: artists.join(", "),
        album: text(&decorations["parent"]["entity"]["decorations"]["identity"]["name"]),
        cover_url: cover_url(&decorations["visual_identity"]["cover"]),
        duration_ms: decorations["playback"]["duration_ms"].as_u64().unwrap_or_default(),
    }
}

fn cover_url(covers: &Value) -> Option<String> {
    let best = |size: &Value| match size.as_str() {
        Some("large") => 0,
        Some("xlarge") => 1,
        Some("default") => 2,
        Some("small") => 3,
        _ => 4,
    };
    let covers = covers.as_array()?.iter().filter_map(|cover| Some((best(&cover["size"]), cover["url"].as_str()?)));
    let usable = covers.filter(|(_, url)| url.len() <= 2048 && url.starts_with("https://"));
    usable.min_by_key(|(size, _)| *size).map(|(_, url)| url.to_owned())
}

fn queue_entry(entry: &Value) -> Option<Track> {
    let item = entry["item"].is_object().then(|| track(&entry["item"]))?;
    let id = entry["uid"].as_str().filter(|id| !id.is_empty()).map(|id| id.chars().take(512).collect());
    Some(Track { queue_id: id.unwrap_or_else(|| item.uri.clone()), ..item })
}

/// Adds what came after these entries before, until the whole queue is here.
pub fn keep_rest(queue: &mut Vec<Track>, old: Vec<Track>) {
    let same = |part: &[Track]| part.iter().zip(queue.iter()).all(|(a, b)| a.queue_id == b.queue_id);
    if let Some(at) = old.windows(queue.len().max(1)).position(same) {
        let known = at + queue.len();
        queue.extend(old.into_iter().skip(known));
    }
}

fn update_status(playback: &mut Playback, value: &Value) {
    playback.status = match value.as_str() {
        Some("idle") => Status::Idle,
        Some("playing") => Status::Playing,
        Some("paused") => Status::Paused,
        Some("buffering") => Status::Buffering,
        _ => return,
    };
}

fn update_volume(playback: &mut Playback, value: &Value) {
    if let Some(volume @ 0..=100) = value.as_u64() {
        playback.volume = volume as u8;
    }
}

fn update_device(playback: &mut Playback, event: &Value) {
    if let Some(active) = event["is_active"].as_bool() {
        playback.is_active = active;
    }
    if event["device_name"].is_string() {
        playback.device_name = text(&event["device_name"]);
    }
}

fn update_position(playback: &mut Playback, value: &Value) {
    let numbers = (value["position_ms"].as_u64(), value["timestamp_ms"].as_u64(), value["speed"].as_f64());
    if let (Some(position_ms), Some(timestamp_ms), Some(speed @ 0.0..=10.0)) = numbers {
        playback.position = Position { position_ms, timestamp_ms, speed };
    }
}

fn update_options(playback: &mut Playback, value: &Value) {
    if let Some(shuffle) = value["shuffle"].as_bool() {
        playback.shuffle = shuffle;
    }
    playback.repeat = match value["repeat"].as_str() {
        Some("off") => Repeat::Off,
        Some("context") => Repeat::All,
        Some("track") => Repeat::Track,
        _ => playback.repeat,
    };
}

/// Takes over a full picture or a single change. Ignores what it does not know. True if anything is different now.
pub fn apply(playback: &mut Playback, event: &Value) -> bool {
    let before = playback.clone();
    match event["type"].as_str().unwrap_or_default() {
        "auth_state" => {
            if let Some(logged_in) = event["logged_in"].as_bool() {
                if !logged_in {
                    let device_name = std::mem::take(&mut playback.device_name);
                    *playback = Playback { device_name, ..Default::default() };
                }
                playback.logged_in = logged_in;
            }
            update_device(playback, event);
        }
        "playback_state" => {
            if event["item"].is_object() {
                playback.track = track(&event["item"]);
            }
            update_status(playback, &event["status"]);
            if let Some(active) = event["is_active"].as_bool() {
                playback.is_active = active;
            }
            update_volume(playback, &event["volume"]);
            update_position(playback, &event["position"]);
            update_options(playback, &event["options"]);
            if let Some(actions) = event["available_actions"].as_object() {
                playback.available_actions = actions.keys().take(32).cloned().collect();
            }
        }
        "track_changed" if event["item"].is_object() => {
            let next = track(&event["item"]);
            if next.uri != playback.track.uri {
                playback.position = Position::default();
            }
            playback.track = next;
        }
        "playback_changed" => update_status(playback, &event["status"]),
        "volume_changed" => update_volume(playback, &event["volume"]),
        "device_changed" => update_device(playback, event),
        "options_changed" => update_options(playback, &event["options"]),
        "position_sync" => update_position(playback, &event["position"]),
        "queue_changed" => {
            if let Some(queue) = event["upcoming"].as_array() {
                playback.queue = queue.iter().take(QUEUE).filter_map(queue_entry).collect();
            }
        }
        _ => {}
    }
    before != *playback
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
