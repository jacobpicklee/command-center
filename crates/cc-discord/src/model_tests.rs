use super::*;
use serde_json::json;

fn happens(state: &mut State, name: &str, data: Value) -> bool {
    state.apply(&Event { name: name.into(), data }, || "12:34".into())
}

#[test]
fn the_newest_message_is_first_and_there_are_not_too_many() {
    let mut state = State::default();
    for n in 0..30 {
        let data = json!({ "channel_id": "5", "title": format!("From {n}"), "body": "two\n\nlines\u{7}" });
        assert!(happens(&mut state, "NOTIFICATION_CREATE", data));
    }
    assert_eq!(state.notes.len(), MOST_NOTES);
    let note = Note { channel: "5".into(), title: "From 29".into(), body: "two lines".into(), at: "12:34".into() };
    assert_eq!(state.notes[0], note);
}

#[test]
fn nonsense_changes_nothing() {
    for name in ["NOTIFICATION_CREATE", "NEWS"] {
        for data in [Value::Null, json!([]), json!({ "channel_id": 5 }), json!({ "channel_id": "../x" })] {
            let mut state = State::default();
            assert!(!happens(&mut state, name, data), "{name}");
            assert_eq!(state, State::default());
        }
    }
}

#[test]
fn long_text_is_cut_between_characters() {
    assert_eq!(line(&json!("é".repeat(500)), 80).chars().count(), 80);
    assert_eq!(line(&json!(" a \t b "), 80), "a b");
}

#[test]
fn channels_to_read_are_in_the_order_of_their_names() {
    let one = |id: &str, name: &str, kind: i64| json!({ "id": id, "name": name, "type": kind });
    let answer = json!({ "channels": [
        one("1", "zoo", 0), one("2", "Voice", 2), one("3", "🎉-Party", 0), one("4", "news", 5), one("5", "Texts", 4),
        one("../6", "a", 0), Value::Null,
    ]});
    let names = |places: Vec<Place>| places.into_iter().map(|place| place.name).collect::<Vec<_>>();
    assert_eq!(names(channels(&answer)), ["news", "🎉-Party", "zoo"]);
    assert_eq!(names(servers(&json!({ "guilds": [one("1", "b", 0), one("2", "A", 0)] }))), ["A", "b"]);
    assert!(servers(&Value::Null).is_empty() && channels(&json!([])).is_empty());
}
