//! What Discord's library tells about friends, and what it costs. **It shows a question in Discord.**
//!
//! `friends <client id> [seconds]`
//!
//! Sends nothing. Prints only counts, never names or messages. The token is forgotten at the end.

use cc_discord::{Discord, Error, Proof, exchange, helper};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(10);
const SCOPES: [&str; 9] = [
    "identify",
    "rpc",
    "rpc.voice.read",
    "rpc.voice.write",
    "rpc.notifications.read",
    "messages.read",
    "relationships.read",
    "openid",
    "sdk.social_layer",
];

fn library() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/discord/discord_partner_sdk.dll")
}

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(id) = args.first() else {
        println!("friends <client id> [seconds]");
        return Ok(());
    };
    if id == "--helper" {
        std::process::exit(helper::run(args.get(1).map_or("", |id| id), &library()));
    }
    let seconds = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(40);

    let mut discord = Discord::connect(id)?;
    let proof = Proof::new()?;
    println!("asking for {SCOPES:?}: allow it in Discord");
    let question = json!({
        "client_id": id,
        "scopes": SCOPES,
        "code_challenge": proof.challenge()?,
        "code_challenge_method": "S256",
    });
    let answer = discord.call("AUTHORIZE", question, Duration::from_secs(180))?;
    let token = exchange(id, answer["code"].as_str().ok_or(Error::Garbled("no code"))?, &proof)?;
    let who = discord.call("AUTHENTICATE", json!({ "access_token": token.secret() }), SOON)?;
    println!("one sign-in for both, allowed: {}", who["scopes"]);

    let broken = |e: std::io::Error| Error::Closed(e.to_string());
    let mut child = Command::new(std::env::current_exe().map_err(broken)?)
        .args(["--helper", id])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(broken)?;
    let (Some(mut to), Some(from)) = (child.stdin.take(), child.stdout.take()) else { return Ok(()) };
    writeln!(to, "{}", json!({ "token": token.secret() })).map_err(broken)?;
    let started = Instant::now();
    let (sender, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(from).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    // What Discord itself announces, to compare.
    discord.subscribe("NOTIFICATION_CREATE", json!({}))?;
    let mut known: Vec<String> = Vec::new();
    let mut asked = false;
    let until = started + Duration::from_secs(seconds);
    while Instant::now() < until {
        let at = started.elapsed().as_secs_f32();
        if let Some(event) = discord.next(Duration::from_millis(100))? {
            let (channel, message) = (&event.data["channel_id"], &event.data["message"]);
            let author = message["author"]["id"].as_str().unwrap_or_default().to_owned();
            let friend = known.contains(&author);
            let about = match discord.call("GET_CHANNEL", json!({ "channel_id": channel }), SOON) {
                Ok(channel) => format!(
                    "channel type {}, {:?} messages in it",
                    channel["type"],
                    channel["messages"].as_array().map(Vec::len)
                ),
                Err(error) => error.to_string(),
            };
            println!("{at:5.1}s  Discord announces {}: from a friend {friend}, {about}", event.name);
        }
        let Ok(line) = lines.try_recv() else { continue };
        let news: Value = serde_json::from_str(&line).unwrap_or_default();
        if let Some(friends) = news["friends"].as_array() {
            known = friends.iter().filter_map(|friend| friend["id"].as_str().map(str::to_owned)).collect();
            let mut by: BTreeMap<String, u32> = BTreeMap::new();
            friends.iter().for_each(|friend| *by.entry(friend["status"].to_string()).or_default() += 1);
            println!("{at:5.1}s  {} friends, by status {by:?}, me {}", friends.len(), news["me"]["status"]);
            if !std::mem::replace(&mut asked, !friends.is_empty()) {
                for friend in friends {
                    writeln!(to, "{}", json!({ "read": friend["id"] })).map_err(broken)?;
                }
            }
        } else if let Some(messages) = news["messages"].as_array() {
            println!("{at:5.1}s  history: {} messages", messages.len());
        } else if news["unread"].is_string() {
            println!("{at:5.1}s  history: {}", news["unread"]);
        } else if news["message"].is_object() {
            let from = known.iter().any(|id| *id == news["message"]["author"]);
            println!("{at:5.1}s  the library tells of a message, from a friend {from}");
        } else {
            println!("{at:5.1}s  {news}");
        }
    }
    println!("helper is process {}, still running: {}", child.id(), matches!(child.try_wait(), Ok(None)));
    let cost = format!(
        "$p = Get-Process -Id {}; 'private {{0:n1}} MB, {{1:n2}} s of processor time, {{2}} threads' -f \
         ($p.PrivateMemorySize64/1MB), $p.CPU, $p.Threads.Count",
        child.id()
    );
    let _ = Command::new("pwsh").args(["-NoProfile", "-Command", &cost]).status();
    drop(to);
    let ended = Instant::now();
    while matches!(child.try_wait(), Ok(None)) && ended.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("it ended {} ms after its input did: {:?}", ended.elapsed().as_millis(), child.try_wait().ok().flatten());
    let _ = child.kill();
    Ok(())
}
