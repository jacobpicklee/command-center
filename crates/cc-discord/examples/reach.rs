//! Which further permissions Discord gives an app. **It shows up to three questions in Discord.**
//!
//! `reach <client id> [messages, video or friends]`
//!
//! Only reads, and prints only counts and names of fields. The tokens are forgotten at the end.

use cc_discord::{Discord, Error, Proof, exchange};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(10);

fn main() {
    let Some(id) = std::env::args().nth(1) else { return println!("reach <client id>") };
    let only = std::env::args().nth(2);
    for (what, scopes, look) in [
        ("messages", &["identify", "rpc", "messages.read"][..], messages as fn(&mut Discord, &str)),
        ("video", &["identify", "rpc", "rpc.video.read", "rpc.screenshare.read"][..], video),
        ("friends", &["identify", "rpc", "relationships.read"][..], friends),
    ] {
        if only.as_ref().is_some_and(|only| only != what) {
            continue;
        }
        println!("== {what}: asking for {scopes:?}");
        match enter(&id, scopes) {
            Ok((mut discord, token)) => look(&mut discord, &token),
            Err(error) => println!("  not allowed: {error}"),
        }
    }
    println!("done");
}

fn enter(id: &str, scopes: &[&str]) -> Result<(Discord, String), Error> {
    let mut discord = Discord::connect(id)?;
    let proof = Proof::new()?;
    let question = json!({
        "client_id": id,
        "scopes": scopes,
        "code_challenge": proof.challenge()?,
        "code_challenge_method": "S256",
    });
    let answer = discord.call("AUTHORIZE", question, Duration::from_secs(120))?;
    let token = exchange(id, answer["code"].as_str().ok_or(Error::Garbled("no code"))?, &proof)?;
    let who = discord.call("AUTHENTICATE", json!({ "access_token": token.secret() }), SOON)?;
    println!("  allowed: {}", who["scopes"]);
    Ok((discord, token.secret().to_owned()))
}

fn messages(discord: &mut Discord, _: &str) {
    let guilds = discord.call("GET_GUILDS", json!({}), SOON).unwrap_or_default();
    let (mut read, mut with, mut texts, mut heard) = (0, 0, 0, None);
    for guild in guilds["guilds"].as_array().into_iter().flatten().take(3) {
        let list = match discord.call("GET_CHANNELS", json!({ "guild_id": guild["id"] }), SOON) {
            Ok(list) => list,
            Err(error) => {
                println!("  GET_CHANNELS: {error}");
                continue;
            }
        };
        let channels = list["channels"].as_array().cloned().unwrap_or_default();
        println!("  a server with {} channels", channels.len());
        for channel in channels.iter().filter(|channel| channel["type"] == 0).take(4) {
            match discord.call("GET_CHANNEL", json!({ "channel_id": channel["id"] }), SOON) {
                Ok(channel) => {
                    let list = channel["messages"].as_array().cloned().unwrap_or_default();
                    let text = |m: &&Value| m["content"].as_str().is_some_and(|text| !text.is_empty());
                    read += 1;
                    with += usize::from(!list.is_empty());
                    texts += list.iter().filter(text).count();
                }
                Err(error) => println!("  GET_CHANNEL: {error}"),
            }
            heard = Some(discord.subscribe("MESSAGE_CREATE", json!({ "channel_id": channel["id"] })));
        }
    }
    println!("  read {read} text channels, {with} had messages, {texts} messages with text");
    println!("  hearing of new messages in a channel: {heard:?}");
}

fn video(discord: &mut Discord, _: &str) {
    for event in ["VIDEO_STATE_UPDATE", "SCREENSHARE_STATE_UPDATE"] {
        println!("  subscribe {event}: {:?}", discord.subscribe(event, json!({})));
    }
}

fn friends(discord: &mut Discord, token: &str) {
    println!("  subscribe RELATIONSHIP_UPDATE: {:?}", discord.subscribe("RELATIONSHIP_UPDATE", json!({})));
    let bearer = format!("Bearer {token}");
    let list = cc_net::Client::new().and_then(|net| {
        net.get("https://discord.com/api/v10/users/@me/relationships", &[("Authorization", &bearer)], 4 << 20)
    });
    match list {
        Ok(answer) => {
            let list: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
            println!("  the list: status {}, {:?} entries", answer.status, list.as_array().map(Vec::len));
            let mut types: BTreeMap<String, u32> = BTreeMap::new();
            for one in list.as_array().into_iter().flatten() {
                *types.entry(one["type"].to_string()).or_default() += 1;
            }
            let names = |value: &Value| value.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>());
            println!("  by type {types:?}, fields {:?}, user {:?}", names(&list[0]), names(&list[0]["user"]));
        }
        Err(error) => println!("  the list: {error}"),
    }
    listen(discord);
}

/// Whether the ones who are online already are told too, or only what changes.
fn listen(discord: &mut Discord) {
    let until = Instant::now() + Duration::from_secs(40);
    let started = Instant::now();
    let (mut soon, mut later) = (0, 0);
    let mut kinds: BTreeMap<String, u32> = BTreeMap::new();
    let mut shown = false;
    while let Ok(Some(event)) = discord.next(until.saturating_duration_since(Instant::now())) {
        if event.name != "RELATIONSHIP_UPDATE" {
            continue;
        }
        if started.elapsed() < Duration::from_secs(3) {
            soon += 1
        } else {
            later += 1
        }
        let presence = &event.data["presence"];
        *kinds.entry(format!("type {} {}", event.data["type"], presence["status"])).or_default() += 1;
        if !std::mem::replace(&mut shown, true) {
            let names = |value: &Value| value.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>());
            println!(
                "  fields {:?}, user {:?}, presence {:?}",
                names(&event.data),
                names(&event.data["user"]),
                names(presence)
            );
        }
    }
    println!("  told within 3 seconds: {soon}, later: {later}, {kinds:?}");
}
