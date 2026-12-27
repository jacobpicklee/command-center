//! The process that holds Discord's library, so that neither its memory nor a crash of it is ours.
//!
//! It gets lines of JSON on its standard input and answers on its standard output. When the input ends, so does it: that
//! happens too when the program is killed. The token comes that way and is never an argument, as others can read those.

use crate::sdk::{Message, News, READY, Sdk, User};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

/// A status often comes with more of them.
const SETTLE: Duration = Duration::from_millis(150);
const MOST_MESSAGES: i32 = 50;

/// Runs until the input ends. `library` is Discord's DLL.
pub fn run(app: &str, library: &Path) -> i32 {
    let (sender, news) = channel();
    let lines = sender.clone();
    let reader = move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if lines.send(News::Line(line)).is_err() {
                break;
            }
        }
        // Without asking the library, which may hang.
        std::process::exit(0);
    };
    if std::thread::Builder::new().name("input".into()).spawn(reader).is_err() {
        return 1;
    }
    let sdk = match Sdk::load(library, app.parse().unwrap_or(0), sender) {
        Ok(sdk) => sdk,
        Err(why) => {
            say(json!({ "failed": why }));
            return 1;
        }
    };
    let (mut connected, mut changed) = (false, false);
    let mut told = Value::Null;
    loop {
        let one =
            if changed { news.recv_timeout(SETTLE) } else { news.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        match one {
            Err(RecvTimeoutError::Disconnected) => return 0,
            Err(RecvTimeoutError::Timeout) => {
                changed = false;
                let list = json!({
                    "me": sdk.me().map(|me| user(&me)),
                    "friends": sdk.friends().iter().map(user).collect::<Vec<_>>(),
                });
                if list != told {
                    say(list.clone());
                    told = list;
                }
            }
            Ok(News::Line(line)) => order(&sdk, &serde_json::from_str(&line).unwrap_or_default()),
            Ok(News::Token(Ok(()))) if !connected => {
                connected = true;
                sdk.connect();
            }
            Ok(News::Token(Ok(()))) => {}
            Ok(News::Token(Err(why))) => say(json!({ "failed": why })),
            Ok(News::Status(status, error, detail)) => {
                changed |= status == READY;
                say(json!({ "status": status, "error": error, "detail": detail }));
            }
            Ok(News::Changed) => changed = true,
            Ok(News::History(with, Ok(list))) => {
                say(json!({ "with": with.to_string(), "messages": list.iter().map(message).collect::<Vec<_>>() }));
            }
            Ok(News::History(with, Err(why))) => say(json!({ "with": with.to_string(), "unread": why })),
            Ok(News::Recent(Ok(list))) => {
                let one = |(with, last): &(u64, u64)| json!({ "with": with.to_string(), "last": last.to_string() });
                say(json!({ "recent": list.iter().map(one).collect::<Vec<_>>() }));
            }
            // The next connection asks again.
            Ok(News::Recent(Err(_))) => {}
            Ok(News::Sent(to, Ok(id))) => say(json!({ "sent": to.to_string(), "id": id.to_string() })),
            Ok(News::Sent(to, Err(why))) => say(json!({ "sent": to.to_string(), "error": why })),
            Ok(News::Message(one)) => say(json!({ "message": message(&one) })),
        }
    }
}

fn order(sdk: &Sdk, order: &Value) {
    let id = |name: &str| order[name].as_str().and_then(|id| id.parse::<u64>().ok());
    if let Some(token) = order["token"].as_str() {
        sdk.set_token(token);
    } else if let Some(with) = id("read") {
        sdk.read(with, MOST_MESSAGES);
    } else if order["recent"].as_bool() == Some(true) {
        sdk.recent();
    } else if let (Some(to), Some(text)) = (id("send"), order["text"].as_str()) {
        sdk.send(to, text);
    } else if let Some(on) = order["showing"].as_bool() {
        sdk.showing_chat(on);
    }
}

/// Ids are text, as they are too large for a number in JSON.
fn user(user: &User) -> Value {
    json!({ "id": user.id.to_string(), "name": user.name, "status": user.status })
}

fn message(one: &Message) -> Value {
    json!({
        "id": one.id.to_string(),
        "author": one.author.to_string(),
        "recipient": one.recipient.to_string(),
        "text": one.text,
        "at": one.at,
    })
}

fn say(line: Value) {
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}
