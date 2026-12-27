//! Friends and conversations: what the helper process says, and what that changes.

use crate::model::line;
use crate::sdk::READY;
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

/// The first argument of the helper process. Its program has to call [`crate::helper::run`] then.
pub const HELPER: &str = "--discord-friends";

const MOST_FRIENDS: usize = 1000;
const MOST_SAID: usize = 50;
const MOST_TALKS: usize = 20;
/// Conversations to catch up on at once.
const MOST_MISSED: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub enum Friends {
    /// Nobody asked for them, or there is no connection.
    Off,
    Connecting,
    /// The sign-in is from before we asked for this. [`crate::Session::sign_in`] asks.
    NotAllowed,
    /// Who is there first, then by name.
    On(Vec<Friend>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Friend {
    pub id: String,
    pub name: String,
    pub status: Status,
    /// Messages since the conversation was last open.
    pub unread: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Online,
    Idle,
    Busy,
    Offline,
}

/// The conversation that is open.
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    pub with: String,
    /// The newest last.
    pub said: Vec<Said>,
    pub loading: bool,
    pub sending: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub id: String,
    pub mine: bool,
    pub text: String,
    pub at: String,
}

#[derive(Default)]
struct Talk {
    with: String,
    said: Vec<Said>,
    unread: u32,
    /// Discord was asked for what came before.
    asked: bool,
    loading: bool,
    /// Something came after this time, in milliseconds since 1970, while there was no connection.
    missed: Option<u64>,
    /// What is on its way.
    sending: Option<String>,
    error: Option<String>,
}

/// Everything known, without Windows. Nothing of it is kept on the disk.
pub struct Social {
    me: String,
    pub link: Friends,
    /// The one used last is last.
    talks: Vec<Talk>,
    open: Option<String>,
    /// What the helper has to do now.
    pub orders: Vec<Value>,
    ready: bool,
    /// When a connection last showed that it works.
    heard: Option<u64>,
    /// What came after this may be missing.
    since: Option<u64>,
    /// Writes milliseconds since 1970 as the user wants times written.
    clock: fn(u64) -> String,
}

impl Social {
    pub fn new(clock: fn(u64) -> String) -> Social {
        Social {
            me: String::new(),
            link: Friends::Off,
            talks: Vec::new(),
            open: None,
            orders: Vec::new(),
            ready: false,
            heard: None,
            since: None,
            clock,
        }
    }

    /// Takes one line of the helper. Whether anything is different now.
    pub fn apply(&mut self, news: &Value) -> bool {
        if let Some(why) = news["failed"].as_str() {
            self.link = Friends::Failed(why.chars().take(200).collect());
        } else if let Some(status) = news["status"].as_i64() {
            self.ready = status == i64::from(READY);
            if self.ready
                && let Some(heard) = self.heard
            {
                self.since = Some(self.since.map_or(heard, |since| since.min(heard)));
                self.orders.push(json!({ "recent": true }));
            }
            // Every other status is on the way to a connection, or back to one.
            let error = news["error"].as_i64().unwrap_or(0);
            if status != 0 || error == 0 {
                return false;
            }
            self.link = Friends::Failed(format!("Discord ended the connection ({})", news["detail"]));
        } else if let Some(list) = news["friends"].as_array() {
            self.me = id(&news["me"]["id"]).unwrap_or_default();
            let mut friends: Vec<Friend> = list.iter().take(MOST_FRIENDS).filter_map(friend).collect();
            friends.sort_by_cached_key(|one| (one.status == Status::Offline, one.name.to_lowercase(), one.id.clone()));
            self.link = Friends::On(friends);
            self.works();
        } else if let Some(list) = news["recent"].as_array() {
            self.catch_up(list);
            return false;
        } else if let Some(with) = id(&news["with"]) {
            let list: Vec<Said> = news["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|one| self.said(one))
                .map(|s| s.1)
                .collect();
            let open = self.open.as_ref() == Some(&with);
            let talk = self.talk(&with);
            talk.loading = false;
            if let Some(since) = talk.missed.take()
                && !open
            {
                // Whoever answered has read what came before.
                let answer = talk.said.iter().chain(&list).filter(|said| said.mine).map(key).max();
                let new = |said: &&Said| {
                    !said.mine
                        && sent(&said.id) > since
                        && answer.as_ref().is_none_or(|answer| key(said) > *answer)
                        && talk.said.iter().all(|known| known.id != said.id)
                };
                talk.unread += list.iter().filter(new).count() as u32;
            }
            for said in list {
                talk.put(said);
            }
        } else if let Some(to) = id(&news["sent"]) {
            let at = (self.clock)(now());
            let talk = self.talk(&to);
            let text = talk.sending.take().unwrap_or_default();
            match (news["error"].as_str(), id(&news["id"])) {
                (None, Some(id)) => talk.put(Said { id, mine: true, text, at }),
                (why, _) => {
                    talk.error = Some(format!("Not sent: {}", line(&json!(why.unwrap_or("no answer")), 120)));
                }
            }
        } else if news["message"].is_object() {
            let Some((with, said)) = self.said(&news["message"]) else { return false };
            let open = self.open.as_ref() == Some(&with);
            let talk = self.talk(&with);
            let new = !said.mine && !open && talk.said.iter().all(|known| known.id != said.id);
            talk.unread += u32::from(new);
            talk.put(said);
            self.works();
        } else {
            return false;
        }
        true
    }

    fn works(&mut self) {
        if self.ready {
            self.heard = Some(now());
        }
    }

    /// Asks for the conversations in which something came while there was no connection.
    fn catch_up(&mut self, list: &[Value]) {
        let Some(since) = self.since.take() else { return };
        let last = |one: &Value| Some((sent(&id(&one["last"])?), id(&one["with"])?));
        let mut missed: Vec<_> = list.iter().filter_map(last).filter(|(at, _)| *at > since).collect();
        missed.sort_by(|a, b| b.cmp(a));
        for (_, with) in missed.into_iter().take(MOST_MISSED) {
            let talk = self.talk(&with);
            (talk.asked, talk.missed) = (true, Some(since));
            self.orders.push(json!({ "read": with }));
        }
    }

    /// `None` closes. Whether Discord has to be asked for what came before.
    pub fn open(&mut self, with: Option<String>) -> bool {
        self.open = with.clone();
        let Some(with) = with else { return false };
        let talk = self.talk(&with);
        (talk.unread, talk.error) = (0, None);
        let ask = !std::mem::replace(&mut talk.asked, true);
        talk.loading |= ask;
        ask
    }

    /// Whether it may go out: one at a time, so that they arrive in order.
    pub fn say(&mut self, to: &str, text: &str) -> bool {
        let talk = self.talk(to);
        if talk.sending.is_some() {
            return false;
        }
        (talk.sending, talk.error) = (Some(text.to_owned()), None);
        true
    }

    /// The helper is gone, and with it every answer that is still due.
    pub fn lost(&mut self, link: Friends) {
        self.link = link;
        self.ready = false;
        self.orders.clear();
        for talk in &mut self.talks {
            (talk.asked, talk.loading) = (false, false);
            if let Some(missed) = talk.missed.take() {
                self.since = Some(self.since.map_or(missed, |since| since.min(missed)));
            }
            if talk.sending.take().is_some() {
                talk.error = Some("It is not certain that this was sent".into());
            }
        }
    }

    pub fn friends(&self) -> Friends {
        let mut link = self.link.clone();
        if let Friends::On(friends) = &mut link {
            for friend in friends {
                friend.unread = self.talks.iter().find(|talk| talk.with == friend.id).map_or(0, |talk| talk.unread);
            }
        }
        link
    }

    pub fn chat(&self) -> Option<Chat> {
        let with = self.open.as_ref()?;
        let talk = self.talks.iter().find(|talk| talk.with == *with)?;
        Some(Chat {
            with: with.clone(),
            said: talk.said.clone(),
            loading: talk.loading,
            sending: talk.sending.is_some(),
            error: talk.error.clone(),
        })
    }

    fn talk(&mut self, with: &str) -> &mut Talk {
        let talk = match self.talks.iter().position(|talk| talk.with == with) {
            Some(at) => self.talks.remove(at),
            None => Talk { with: with.to_owned(), ..Talk::default() },
        };
        if self.talks.len() >= MOST_TALKS {
            self.talks.remove(0);
        }
        self.talks.push(talk);
        let last = self.talks.len() - 1;
        &mut self.talks[last]
    }

    /// With whom, and what.
    fn said(&self, one: &Value) -> Option<(String, Said)> {
        let (author, recipient) = (id(&one["author"])?, id(&one["recipient"])?);
        // Without a recipient it is not between two people.
        if self.me.is_empty() || recipient == "0" {
            return None;
        }
        let mine = author == self.me;
        let text: String = one["text"].as_str()?.chars().filter(|c| *c == '\n' || !c.is_control()).take(2000).collect();
        let text = if text.trim().is_empty() { "Something that only Discord can show".into() } else { text };
        let at = (self.clock)(one["at"].as_u64()?);
        Some((if mine { recipient } else { author }, Said { id: id(&one["id"])?, mine, text, at }))
    }
}

/// Milliseconds since 1970.
fn now() -> u64 {
    std::time::UNIX_EPOCH.elapsed().map_or(0, |since| since.as_millis() as u64)
}

/// The same for a message: its id has the time in it.
fn sent(id: &str) -> u64 {
    /// When Discord's time starts.
    const TO_2015: u64 = 1_420_070_400_000;
    id.parse::<u64>().map_or(0, |id| (id >> 22) + TO_2015)
}

/// Ids grow with time.
fn key(said: &Said) -> (usize, String) {
    (said.id.len(), said.id.clone())
}

impl Talk {
    fn put(&mut self, said: Said) {
        match self.said.binary_search_by_key(&key(&said), key) {
            Ok(at) => self.said[at] = said,
            Err(at) => self.said.insert(at, said),
        }
        if self.said.len() > MOST_SAID {
            self.said.remove(0);
        }
    }
}

fn friend(one: &Value) -> Option<Friend> {
    let status = match one["status"].as_i64() {
        // Online, and streaming.
        Some(0 | 6) => Status::Online,
        Some(3) => Status::Idle,
        Some(4) => Status::Busy,
        _ => Status::Offline,
    };
    let name = line(&one["name"], 40);
    let name = if name.is_empty() { "Somebody".into() } else { name };
    Some(Friend { id: id(&one["id"])?, name, status, unread: 0 })
}

fn id(value: &Value) -> Option<String> {
    crate::model::id(value)
}

/// The process with Discord's library. Dropping it ends it.
pub struct Helper {
    child: Child,
    to: ChildStdin,
}

impl Helper {
    /// `hear` gets every line, and `None` once it has ended.
    pub fn start(program: &PathBuf, hear: impl Fn(Option<Value>) + Send + 'static) -> io::Result<Helper> {
        let mut child = Command::new(program)
            .arg(HELPER)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()?;
        let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err(io::Error::other("no way to talk to it"));
        };
        let helper = Helper { child, to };
        std::thread::Builder::new().name("discord-friends".into()).spawn(move || {
            for line in BufReader::new(from).lines().map_while(Result::ok) {
                // Anything else is not from us.
                if let Ok(news) = serde_json::from_str(&line) {
                    hear(Some(news));
                }
            }
            hear(None);
        })?;
        Ok(helper)
    }

    pub fn tell(&mut self, order: Value) -> io::Result<()> {
        writeln!(self.to, "{order}")?;
        self.to.flush()
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
#[path = "friends_tests.rs"]
mod tests;
