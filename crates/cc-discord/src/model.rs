//! What is known about the messages, and what each piece of news changes. Without Windows.

use crate::friends::{Chat, Friends};
use crate::{Event, Link};
use serde_json::Value;

/// More messages than this push out the oldest.
const MOST_NOTES: usize = 20;

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub link: Link,

    /// The newest first.
    pub notes: Vec<Note>,
    pub friends: Friends,
    pub chat: Option<Chat>,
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
        State { link: Link::Off, notes: Vec::new(), friends: Friends::Off, chat: None }
    }
}

impl State {
    /// Whether anything is different now. `at` is the time, for a new message.
    pub fn apply(&mut self, event: &Event, at: impl FnOnce() -> String) -> bool {
        let data = &event.data;
        match event.name.as_str() {
            "NOTIFICATION_CREATE" => {
                let Some(channel) = id(&data["channel_id"]) else { return false };
                let (title, body) = (line(&data["title"], 80), line(&data["body"], 200));
                self.notes.insert(0, Note { channel, title, body, at: at() });
                self.notes.truncate(MOST_NOTES);
                true
            }
            _ => false,
        }
    }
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
