//! What is known about the call and the messages, and what each piece of news changes. Without Windows.

use crate::friends::{Chat, Friends};
use crate::{Event, Link};
use serde_json::Value;

/// More messages than this push out the oldest.
const MOST_NOTES: usize = 20;
/// A stage can have thousands of listeners.
const MOST_PEOPLE: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub link: Link,
    pub mute: bool,
    pub deaf: bool,
    pub call: Option<Call>,
    /// The newest first.
    pub notes: Vec<Note>,
    pub friends: Friends,
    pub chat: Option<Chat>,
    /// Why the last click did nothing.
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Call {
    pub channel: String,
    /// Empty if Discord has no name for it, as for a call with a friend.
    pub name: String,
    /// In the order of their names.
    pub people: Vec<Person>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub mute: bool,
    pub deaf: bool,
    pub talking: bool,
}

/// Something Discord told the user about: a message to them, or one that mentions them.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub channel: String,
    pub title: String,
    pub body: String,
    /// When it came, as Windows writes the time.
    pub at: String,
}

impl Default for State {
    fn default() -> State {
        State {
            link: Link::Off,
            mute: false,
            deaf: false,
            call: None,
            notes: Vec::new(),
            friends: Friends::Off,
            chat: None,
            error: None,
        }
    }
}

impl State {
    /// Whether anything is different now. `at` is the time, for a new message.
    pub fn apply(&mut self, event: &Event, at: impl FnOnce() -> String) -> bool {
        let data = &event.data;
        match event.name.as_str() {
            "VOICE_SETTINGS_UPDATE" => self.settings(data),
            "NOTIFICATION_CREATE" => {
                let Some(channel) = id(&data["channel_id"]) else { return false };
                let (title, body) = (line(&data["title"], 80), line(&data["body"], 200));
                self.notes.insert(0, Note { channel, title, body, at: at() });
                self.notes.truncate(MOST_NOTES);
                true
            }
            "VOICE_STATE_CREATE" | "VOICE_STATE_UPDATE" => self.call.as_mut().is_some_and(|call| {
                // Somebody who went to another channel: their going is an event of its own.
                let elsewhere = id(&data["channel_id"]).is_some_and(|channel| channel != call.channel);
                !elsewhere && person(data).is_some_and(|person| call.put(person))
            }),
            "VOICE_STATE_DELETE" => self.call.as_mut().is_some_and(|call| {
                let before = call.people.len();
                if let Some(gone) = id(&data["user"]["id"]) {
                    call.people.retain(|person| person.id != gone);
                }
                call.people.len() != before
            }),
            "SPEAKING_START" => self.talks(data, true),
            "SPEAKING_STOP" => self.talks(data, false),
            _ => false,
        }
    }

    /// From the settings as a whole, or from what changed.
    pub fn settings(&mut self, data: &Value) -> bool {
        let before = (self.mute, self.deaf);
        self.mute = data["mute"].as_bool().unwrap_or(self.mute);
        self.deaf = data["deaf"].as_bool().unwrap_or(self.deaf);
        before != (self.mute, self.deaf)
    }

    fn talks(&mut self, data: &Value, talking: bool) -> bool {
        let Some(who) = id(&data["user_id"]) else { return false };
        let person = self.call.as_mut().and_then(|call| call.people.iter_mut().find(|person| person.id == who));
        person.is_some_and(|person| std::mem::replace(&mut person.talking, talking) != talking)
    }
}

impl Call {
    /// From the answer to `GET_SELECTED_VOICE_CHANNEL`, which is nothing outside a call.
    pub fn read(data: &Value) -> Option<Call> {
        let mut call = Call { channel: id(&data["id"])?, name: line(&data["name"], 80), people: Vec::new() };
        for data in data["voice_states"].as_array().into_iter().flatten() {
            if let Some(person) = person(data) {
                call.put(person);
            }
        }
        Some(call)
    }

    fn put(&mut self, mut person: Person) -> bool {
        if let Some(at) = self.people.iter().position(|known| known.id == person.id) {
            let known = self.people.remove(at);
            person.talking = known.talking && !person.mute;
            let same = known == person;
            self.insert(person);
            return !same;
        }
        if self.people.len() == MOST_PEOPLE {
            return false;
        }
        self.insert(person);
        true
    }

    fn insert(&mut self, person: Person) {
        let key = |person: &Person| (person.name.to_lowercase(), person.id.clone());
        let at = self.people.partition_point(|other| key(other) < key(&person));
        self.people.insert(at, person);
    }
}

fn person(data: &Value) -> Option<Person> {
    let (user, voice) = (&data["user"], &data["voice_state"]);
    let on = |name: &str| voice[name].as_bool().unwrap_or(false);
    let names = [&data["nick"], &user["global_name"], &user["username"]];
    let name = names.into_iter().map(|name| line(name, 40)).find(|name| !name.is_empty());
    Some(Person {
        id: id(&user["id"])?,
        name: name.unwrap_or_else(|| "Somebody".into()),
        mute: on("mute") || on("self_mute") || on("suppress"),
        deaf: on("deaf") || on("self_deaf"),
        talking: false,
    })
}

/// Discord's ids are numbers, written as text. They go back to Discord, so nothing else is let through.
pub(crate) fn id(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    (!text.is_empty() && text.len() <= 20 && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.to_owned())
}

/// What a stranger wrote, as one line of at most that many characters.
pub(crate) fn line(value: &Value, most: usize) -> String {
    let text = value.as_str().unwrap_or_default();
    let words = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|word| !word.is_empty());
    let mut line = String::new();
    for word in words {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
        if line.len() > most * 4 {
            break;
        }
    }
    line.chars().take(most).collect()
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
