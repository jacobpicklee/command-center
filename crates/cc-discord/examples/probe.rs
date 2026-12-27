//! What the running Discord lets another program see. **It shows a question in Discord**, which somebody has to allow.
//!
//! `probe <client id> [seconds to listen] [mute]`
//!
//! Only reads, unless `mute` is given: then it mutes an open microphone for a second and unmutes it again.
//! It joins nothing and opens nothing. Prints which fields arrive and how often, never
//! names or messages. The token is forgotten at the end.

use cc_discord::{Discord, Error, Proof, exchange};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(10);
const SCOPES: [&[&str]; 3] = [
    &["identify", "rpc", "rpc.voice.read", "rpc.voice.write", "rpc.notifications.read"],
    &["identify", "rpc"],
    &["identify", "rpc.voice.read"],
];

fn main() -> Result<(), Error> {
    let mut args = std::env::args().skip(1);
    let Some(id) = args.next() else {
        println!("probe <client id> [seconds to listen] [mute]");
        return Ok(());
    };
    let seconds = args.next().and_then(|s| s.parse().ok()).unwrap_or(20);
    let mute = args.next().is_some_and(|word| word == "mute");

    let mut discord = Discord::connect(&id)?;
    println!("connected, Discord says who is signed in: {}", discord.user().is_some());
    let (code, proof) = authorize(&mut discord, &id)?;
    let token = exchange(&id, &code, &proof)?;
    println!("got a token");
    let who = discord.call("AUTHENTICATE", json!({ "access_token": token.secret() }), SOON)?;
    println!("signed in, allowed: {}", who["scopes"]);

    report("GET_VOICE_SETTINGS", &discord.call("GET_VOICE_SETTINGS", json!({}), SOON));
    report("GET_GUILDS", &discord.call("GET_GUILDS", json!({}), SOON));
    let call = discord.call("GET_SELECTED_VOICE_CHANNEL", json!({}), SOON);
    report("GET_SELECTED_VOICE_CHANNEL", &call);
    for event in ["NOTIFICATION_CREATE", "VOICE_CHANNEL_SELECT", "VOICE_SETTINGS_UPDATE", "VOICE_CONNECTION_STATUS"] {
        report(&format!("subscribe {event}"), &discord.subscribe(event, json!({})).map(|_| json!("ok")));
    }
    if let Some(person) = call.as_ref().ok().and_then(|call| call["voice_states"].get(0)) {
        println!("  each person: {}, voice_state {}", shape(person), shape(&person["voice_state"]));
    }
    match call.as_ref().ok().and_then(|call| call["id"].as_str()) {
        Some(channel) => {
            for event in
                ["VOICE_STATE_CREATE", "VOICE_STATE_UPDATE", "VOICE_STATE_DELETE", "SPEAKING_START", "SPEAKING_STOP"]
            {
                let answer = discord.subscribe(event, json!({ "channel_id": channel }));
                report(&format!("subscribe {event}"), &answer.map(|_| json!("ok")));
            }
        }
        None => println!("not in a call, so who is in it and who speaks stays untested"),
    }

    if mute {
        try_mute(&mut discord)?;
    }

    println!("listening for {seconds} seconds");
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut seen: BTreeMap<String, (u32, String)> = BTreeMap::new();
    while let Some(event) = discord.next(until.saturating_duration_since(Instant::now()))? {
        let entry = seen.entry(event.name).or_insert_with(|| (0, shape(&event.data)));
        entry.0 += 1;
    }
    for (name, (times, shape)) in seen {
        println!("  {name} x{times}: {shape}");
    }
    println!("done");
    Ok(())
}

/// Mutes for a second and puts it back. Never opens a microphone that was closed.
fn try_mute(discord: &mut Discord) -> Result<(), Error> {
    let before = discord.call("GET_VOICE_SETTINGS", json!({}), SOON)?;
    if before["mute"] != json!(false) || before["deaf"] != json!(false) {
        println!("mute: skipped, already muted or deafened");
        return Ok(());
    }
    let muted = set_mute(discord, true);
    std::thread::sleep(Duration::from_secs(1));
    let back = set_mute(discord, false).or_else(|_| set_mute(discord, false));
    println!("mute: Discord says muted = {muted:?}");
    println!("unmute: Discord says muted = {back:?}");
    Ok(())
}

/// Sets it, and answers what Discord reports when asked afterwards.
fn set_mute(discord: &mut Discord, on: bool) -> Result<Value, Error> {
    discord.call("SET_VOICE_SETTINGS", json!({ "mute": on }), SOON)?;
    Ok(discord.call("GET_VOICE_SETTINGS", json!({}), SOON)?["mute"].take())
}

/// Asks for everything first, and for less if Discord does not hand that out.
fn authorize(discord: &mut Discord, id: &str) -> Result<(String, Proof), Error> {
    let mut last = Error::TimedOut;
    for scopes in SCOPES {
        let proof = Proof::new()?;
        println!("asking for {scopes:?}: allow it in Discord");
        let args = json!({
            "client_id": id,
            "scopes": scopes,
            "code_challenge": proof.challenge()?,
            "code_challenge_method": "S256",
        });
        match discord.call("AUTHORIZE", args, Duration::from_secs(180)) {
            Ok(answer) => {
                let code = answer["code"].as_str().ok_or(Error::Garbled("no code"))?;
                return Ok((code.to_owned(), proof));
            }
            Err(error @ Error::Refused(..)) => {
                println!("  {error}");
                last = error;
            }
            Err(error) => return Err(error),
        }
    }
    Err(last)
}

fn report(what: &str, answer: &Result<Value, Error>) {
    match answer {
        Ok(value) => println!("{what}: {}", shape(value)),
        Err(error) => println!("{what}: {error}"),
    }
}

/// The names of the fields and how long lists are, without what is in them.
fn shape(value: &Value) -> String {
    match value {
        Value::Object(fields) => {
            let fields: Vec<String> = fields
                .iter()
                .map(|(name, value)| match value {
                    Value::Array(list) => format!("{name}[{}]", list.len()),
                    Value::Null => format!("{name}=null"),
                    _ => name.clone(),
                })
                .collect();
            format!("{{{}}}", fields.join(", "))
        }
        Value::Array(list) => format!("[{}]", list.len()),
        Value::Null => "null".into(),
        _ => "ok".into(),
    }
}
