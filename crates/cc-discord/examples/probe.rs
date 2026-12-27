//! What the running Discord lets another program see. **It shows a question in Discord**, which somebody has to allow.
//!
//! `probe <client id> [seconds to listen]`
//!
//! Only reads.
//! It joins nothing and opens nothing. Prints which fields arrive and how often, never
//! names or messages. The token is forgotten at the end.

use cc_discord::{Discord, Error, Proof, exchange};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(10);
const SCOPES: [&[&str]; 2] = [&["identify", "rpc", "rpc.notifications.read"], &["identify", "rpc"]];

fn main() -> Result<(), Error> {
    let mut args = std::env::args().skip(1);
    let Some(id) = args.next() else {
        println!("probe <client id> [seconds to listen]");
        return Ok(());
    };
    let seconds = args.next().and_then(|s| s.parse().ok()).unwrap_or(20);

    let mut discord = Discord::connect(&id)?;
    println!("connected, Discord says who is signed in: {}", discord.user().is_some());
    let (code, proof) = authorize(&mut discord, &id)?;
    let token = exchange(&id, &code, &proof)?;
    println!("got a token");
    let who = discord.call("AUTHENTICATE", json!({ "access_token": token.secret() }), SOON)?;
    println!("signed in, allowed: {}", who["scopes"]);

    report("GET_GUILDS", &discord.call("GET_GUILDS", json!({}), SOON));
    report("subscribe NOTIFICATION_CREATE", &discord.subscribe("NOTIFICATION_CREATE", json!({})).map(|_| json!("ok")));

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
