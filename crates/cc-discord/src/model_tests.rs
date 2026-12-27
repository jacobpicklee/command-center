use super::*;
use serde_json::json;

fn voice(id: &str, nick: &str, mute: bool) -> Value {
    json!({
        "nick": nick,
        "user": { "id": id, "username": "user" },
        "voice_state": { "mute": false, "deaf": false, "self_mute": mute, "self_deaf": false, "suppress": false },
    })
}

fn in_a_call() -> State {
    let people = [voice("2", "berta", false), voice("1", "Anton", false)];
    let call = Call::read(&json!({ "id": "77", "name": "General", "voice_states": people }));
    State { call, ..State::default() }
}

fn happens(state: &mut State, name: &str, data: Value) -> bool {
    state.apply(&Event { name: name.into(), data }, || "12:34".into())
}

fn names(state: &State) -> Vec<&str> {
    state.call.iter().flat_map(|call| &call.people).map(|person| person.name.as_str()).collect()
}

#[test]
fn people_come_and_go_in_order() {
    let mut state = in_a_call();
    assert_eq!(names(&state), ["Anton", "berta"]);
    assert!(happens(&mut state, "VOICE_STATE_CREATE", voice("3", "Balou", false)));
    assert_eq!(names(&state), ["Anton", "Balou", "berta"]);
    // Told twice, as after a snapshot that already has it.
    assert!(!happens(&mut state, "VOICE_STATE_CREATE", voice("3", "Balou", false)));
    assert!(happens(&mut state, "VOICE_STATE_UPDATE", voice("1", "Zoe", false)));
    assert_eq!(names(&state), ["Balou", "berta", "Zoe"]);
    assert!(happens(&mut state, "VOICE_STATE_DELETE", voice("3", "Balou", false)));
    assert!(!happens(&mut state, "VOICE_STATE_DELETE", voice("3", "Balou", false)));
    assert_eq!(names(&state), ["berta", "Zoe"]);
}

#[test]
fn talking_ends_with_a_mute() {
    let mut state = in_a_call();
    let talking = |state: &State| state.call.as_ref().unwrap().people[0].talking;
    assert!(happens(&mut state, "SPEAKING_START", json!({ "user_id": "1" })));
    assert!(!happens(&mut state, "SPEAKING_START", json!({ "user_id": "1" })));
    assert!(talking(&state));
    assert!(happens(&mut state, "VOICE_STATE_UPDATE", voice("1", "Anton", true)));
    assert!(!talking(&state));
    assert!(!happens(&mut state, "SPEAKING_START", json!({ "user_id": "9" })));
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
    for name in ["NOTIFICATION_CREATE", "VOICE_STATE_CREATE", "VOICE_STATE_DELETE", "SPEAKING_START", "NEWS"] {
        for data in [Value::Null, json!([]), json!({ "channel_id": 5, "user": { "id": "../x" }, "user_id": "" })] {
            let mut state = in_a_call();
            assert!(!happens(&mut state, name, data), "{name}");
            assert_eq!(state, in_a_call());
        }
    }
    assert_eq!(Call::read(&Value::Null), None);
}

#[test]
fn settings_may_be_partial() {
    let mut state = State::default();
    assert!(happens(&mut state, "VOICE_SETTINGS_UPDATE", json!({ "mute": true })));
    assert!(!happens(&mut state, "VOICE_SETTINGS_UPDATE", json!({ "deaf": false })));
    assert!(state.mute && !state.deaf);
}

#[test]
fn long_text_is_cut_between_characters() {
    assert_eq!(line(&json!("é".repeat(500)), 80).chars().count(), 80);
    assert_eq!(line(&json!(" a \t b "), 80), "a b");
}
