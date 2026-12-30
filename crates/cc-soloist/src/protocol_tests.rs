use super::*;
use crate::Can;

const TRACK: &str = "spotify:track:1BxfuPKGuaTgP7aM0Bbdwr";

#[test]
fn every_command_has_its_message() {
    let one = |command| messages(&command).unwrap().remove(0);
    assert_eq!(one(Command::Play), json!({"type": "command", "command": "play"}));
    assert_eq!(one(Command::Pause)["command"], "pause");
    assert_eq!(one(Command::Next)["command"], "skip_next");
    assert_eq!(one(Command::Previous)["command"], "skip_prev");
    assert_eq!(one(Command::Activate)["command"], "activate");
    assert_eq!(one(Command::Seek(1300))["position_ms"], 1300);
    assert_eq!(one(Command::Shuffle(true))["enabled"], true);
    assert_eq!(one(Command::Volume(0))["volume"], 0);
    assert_eq!(one(Command::Volume(100))["volume"], 100);
    assert!(messages(&Command::Volume(101)).is_err());
    let start = one(Command::Start("spotify:playlist:a".into()));
    assert_eq!(start, json!({"type": "command", "command": "play", "uri": "spotify:playlist:a"}));
    let enqueue = one(Command::Enqueue("spotify:track:b".into()));
    assert_eq!(enqueue, json!({"type": "command", "command": "add_to_queue", "uri": "spotify:track:b"}));
    assert!(messages(&Command::Start("https://example.com".into())).is_err());
}

#[test]
fn repeat_turns_the_other_mode_off_first() {
    let track = messages(&Command::Repeat(Repeat::Track)).unwrap();
    assert_eq!(track[0], json!({"type": "command", "command": "set_repeat_context", "enabled": false}));
    assert_eq!(track[1], json!({"type": "command", "command": "set_repeat_track", "enabled": true}));
    let off = messages(&Command::Repeat(Repeat::Off)).unwrap();
    assert!(off.len() == 2 && off.iter().all(|message| message["enabled"] == false));
}

#[test]
fn single_changes_keep_everything_else() {
    let mut state = Playback::default();
    apply(&mut state, &json!({"type": "auth_state", "logged_in": true, "device_name": "Desk", "is_active": true}));
    let playing = json!({
        "type": "playback_state", "status": "playing", "volume": 42,
        "item": {"uri": TRACK, "decorations": {
            "identity": {"name": "Song"},
            "creators": [{"entity": {"decorations": {"identity": {"name": "One"}}}},
                         {"entity": {}},
                         {"entity": {"decorations": {"identity": {"name": "Two"}}}}],
            "parent": {"entity": {"decorations": {"identity": {"name": "Album"}}}},
            "playback": {"duration_ms": 60000},
            "visual_identity": {"cover": [{"size": "default", "url": "https://example.com/default"},
                                          {"size": "large", "url": "https://example.com/large"}]}}},
        "position": {"position_ms": 2000, "timestamp_ms": 3000, "speed": 1},
        "options": {"shuffle": true, "repeat": "track"},
        "available_actions": {"pause": {}, "seek": {}}
    });
    assert!(apply(&mut state, &playing));
    assert!(!apply(&mut state, &playing), "nothing new");
    assert_eq!((&*state.track.title, &*state.track.artist, &*state.track.album), ("Song", "One, Two", "Album"));
    assert_eq!(state.track.cover_url.as_deref(), Some("https://example.com/large"));
    assert!(state.can(Can::Seek) && !state.can(Can::Next));
    apply(&mut state, &json!({"type": "volume_changed", "volume": 70}));
    apply(&mut state, &json!({"type": "playback_changed", "status": "paused"}));
    assert_eq!((state.volume, state.status, state.repeat), (70, Status::Paused, Repeat::Track));
    assert_eq!(state.track.title, "Song");
    assert!(state.logged_in && state.shuffle && state.is_active);
}

#[test]
fn bad_fields_and_unknown_events_change_nothing() {
    let mut state = Playback { volume: 20, ..Default::default() };
    for event in [
        json!({"type": "volume_changed", "volume": 999}),
        json!({"type": "future_event", "volume": 50}),
        json!({"type": "position_sync", "position": {"position_ms": -1, "timestamp_ms": 5, "speed": 1}}),
        json!({"type": "position_sync", "position": {"position_ms": 1, "timestamp_ms": 5, "speed": 99}}),
        json!({"type": "queue_changed", "upcoming": "bad"}),
        json!({"type": "playback_changed", "status": "dancing"}),
        json!({"type": "track_changed"}),
        json!({"volume": 50}),
        json!([1, 2]),
        json!(null),
    ] {
        assert!(!apply(&mut state, &event), "{event}");
    }
    assert_eq!(state.volume, 20);
}

#[test]
fn takes_the_next_best_cover() {
    let covers = json!([
        {"size": "large", "url": "file:///untrusted"},
        {"size": "small", "url": "https://example.com/small"},
        {"size": "default", "url": "https://example.com/default"}
    ]);
    assert_eq!(cover_url(&covers).as_deref(), Some("https://example.com/default"));
    assert_eq!(cover_url(&json!(null)), None);
}

#[test]
fn new_details_of_the_same_track_keep_the_position() {
    let mut state = Playback {
        track: Track { uri: TRACK.into(), ..Default::default() },
        position: Position { position_ms: 12_000, timestamp_ms: 1000, speed: 1.0 },
        ..Default::default()
    };
    let details = json!({"uri": TRACK, "decorations": {"identity": {"name": "New"}}});
    apply(&mut state, &json!({"type": "track_changed", "item": details}));
    assert_eq!((state.position.position_ms, &*state.track.title), (12_000, "New"));
    apply(&mut state, &json!({"type": "track_changed", "item": {"uri": "spotify:track:other"}}));
    assert_eq!(state.position, Position::default());
}

#[test]
fn the_queue_has_a_limit_and_goes_with_the_login() {
    let mut state = Playback { logged_in: true, ..Default::default() };
    let mut entries: Vec<_> = (0..150).map(|_| json!({"item": {"uri": TRACK}})).collect();
    entries[0]["uid"] = json!("first");
    apply(&mut state, &json!({"type": "queue_changed", "upcoming": entries}));
    assert_eq!(state.queue.len(), QUEUE);
    assert_eq!((&*state.queue[0].queue_id, &*state.queue[1].queue_id), ("first", TRACK));
    apply(&mut state, &json!({"type": "auth_state", "logged_in": false, "device_name": "Desk"}));
    assert_eq!(state, Playback { device_name: "Desk".into(), ..Default::default() });
}
