//! Shows the page with invented data, to look at it in a browser: `cargo run -p cc-remote --example page -- 60`
//!
//! Runs for that many seconds at http://127.0.0.1:47801. The buttons do nothing to this PC.

use cc_remote::http::Response;
use cc_remote::page;
use cc_remote::server::Server;
use std::sync::Arc;
use std::time::Duration;

const STATE: &str = r#"{"locked": false, "memory": {"used": 19542101196, "total": 34359738368},
    "sound": {"volume": 42, "muted": false}, "song": {"title": "Rainy window", "artist": "Sample artist", "playing": true},
    "apps": [
        {"id": "1", "name": "A game with a rather long name that does not end", "memory": 3865470566, "processes": 7, "window": true},
        {"id": "2", "name": "Microsoft Edge", "memory": 1717986918, "processes": 13, "window": true},
        {"id": "3", "name": "Discord", "memory": 858993459, "processes": 6, "window": false},
        {"id": "C:\\Riot\\RiotClientServices.exe", "name": "<b>Riot</b> Client", "memory": 644245094, "processes": 6, "window": true},
        {"id": "C:\\Riot\\Riot Client.exe", "name": "<b>Riot</b> Client", "memory": 536870912, "processes": 5, "window": false},
        {"id": "6", "name": "Notepad", "memory": 83886080, "processes": 1, "window": true},
        {"id": "7", "name": "Updater", "memory": 41943040, "processes": 1, "window": false},
        {"id": "8", "name": "Mouse settings", "memory": 31457280, "processes": 1, "window": false},
        {"id": "9", "name": "Sound settings", "memory": 20971520, "processes": 2, "window": false}]}"#;

fn main() -> std::io::Result<()> {
    let seconds = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(60);
    let server = Server::start(
        47801,
        Arc::new(|request| match request.path.as_str() {
            "/state" => Response::ok("application/json", STATE),
            "/do" => {
                println!("{}", String::from_utf8_lossy(&request.body));
                Response::ok("application/json", "{}")
            }
            path => page::file(path).unwrap_or_else(|| Response::error(404, "nothing here")),
        }),
    )?;
    println!("http://127.0.0.1:{} for {seconds} seconds", server.port());
    std::thread::sleep(Duration::from_secs(seconds));
    Ok(())
}
