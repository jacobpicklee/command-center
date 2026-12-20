use super::*;
use crate::tests::{Folder, Peer, Run, fixture, has_ended, parts, signed_in, snapshot, soloist_of};
use crate::{Position, Track};
use serde_json::json;
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;

const SECOND: Duration = Duration::from_secs(1);

/// A folder in which this very process is the running Soloist.
fn here() -> (Folder, TcpListener) {
    let folder = Folder::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    folder.claim(std::process::id(), &listener);
    (folder, listener)
}

/// Connected, with `queue` entries "entry:1" and so on after "track:0".
fn connected(queue: usize) -> (Folder, TcpListener, Run, Peer) {
    let (folder, listener) = here();
    let run = Run::new(folder.settings(), parts("plays"));
    assert_eq!(run.states.recv().unwrap(), State::default(), "starting comes first");
    let mut peer = Peer::accept(&listener);
    peer.greet(snapshot("track:0", "playing", true));
    peer.say(upcoming(0, queue));
    run.until(|s| s.playback.queue.len() == queue && s.link == Link::On);
    (folder, listener, run, peer)
}

fn upcoming(current: usize, last: usize) -> Value {
    let entry = |n| json!({"uid": format!("entry:{n}"), "item": {"uri": format!("track:{n}")}});
    json!({"type": "queue_changed", "upcoming": (current + 1..=last).map(entry).collect::<Vec<_>>()})
}

fn to_entry(n: usize) -> Command {
    Command::SkipTo { index: n - 1, id: format!("entry:{n}") }
}

#[test]
fn commands_go_out_and_changes_come_back() {
    let (_folder, _listener, run, mut peer) = connected(0);
    run.send(Command::Volume(22));
    assert_eq!(peer.expect("set_volume")["volume"], 22);
    peer.say(json!({"type": "volume_changed", "volume": 22}));
    assert_eq!(run.until(|s| s.playback.volume == 22).error, None);
}

#[test]
fn nothing_is_reported_twice() {
    let (_folder, _listener, run, mut peer) = connected(0);
    for _ in 0..3 {
        peer.say(json!({"type": "volume_changed", "volume": 42}));
        peer.say(json!({"type": "something_new"}));
    }
    assert!(run.states.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn a_ping_is_answered() {
    let (_folder, _listener, _run, mut peer) = connected(0);
    peer.raw(&[0x89, 2, b'h', b'i']);
    assert_eq!(peer.frame(), Some((10, b"hi".to_vec())));
}

#[test]
fn a_jump_is_exactly_as_many_confirmed_skips() {
    let (_folder, _listener, run, mut peer) = connected(3);
    run.send(to_entry(3));
    for current in 1..=3 {
        peer.expect("skip_next");
        peer.say(json!({"type": "command_result", "command": "skip_next"}));
        peer.expect_silence(); // being accepted is not enough
        peer.say(json!({"type": "track_changed", "item": {"uri": format!("track:{current}")}}));
        peer.expect("get_state");
        peer.say(snapshot(&format!("track:{current}"), "playing", true));
        peer.say(upcoming(current, 3));
    }
    peer.expect("get_state");
    peer.expect("get_queue");
    peer.expect_silence();
    assert!(run.until(|s| s.jumping).playback.queue.len() == 3);
    let done = run.until(|s| !s.jumping);
    assert_eq!((&*done.playback.track.uri, done.playback.queue.len(), done.error), ("track:3", 0, None));
}

#[test]
fn a_jump_stops_when_a_skip_is_refused() {
    let (_folder, _listener, run, mut peer) = connected(3);
    run.send(to_entry(3));
    peer.expect("skip_next");
    peer.say(json!({"type": "error", "message": "skip rejected"}));
    run.until(|s| s.jumping);
    assert!(run.until(|s| !s.jumping).error.unwrap().contains("could not complete"));
    peer.expect_silence();
    // The next command that works takes the error away.
    run.send(Command::Pause);
    peer.expect("pause");
    peer.say(json!({"type": "command_result", "command": "pause"}));
    run.until(|s| s.error.is_none());
}

#[test]
fn another_command_ends_a_jump_but_the_volume_does_not() {
    let (_folder, _listener, run, mut peer) = connected(3);
    run.send(to_entry(3));
    run.send(to_entry(1)); // not a second one at the same time
    run.send(Command::Volume(5));
    peer.expect("skip_next");
    peer.expect("set_volume");
    run.until(|s| s.jumping);
    run.send(Command::Pause);
    peer.expect("pause");
    run.until(|s| !s.jumping);
    run.send(Command::SkipTo { index: 0, id: "entry:2".into() });
    assert!(run.until(|s| s.error.is_some()).error.unwrap().contains("queue changed"));
    peer.expect_silence();
}

#[test]
fn nothing_is_sent_before_somebody_signed_in() {
    let (folder, listener) = here();
    let mut run = Run::new(folder.settings(), parts("plays"));
    let mut peer = Peer::accept(&listener);
    peer.say(json!({"type": "auth_state", "logged_in": false, "is_active": false, "device_name": "Test"}));
    let state = run.until_on();
    assert!(!state.playback.logged_in && state.playback.device_name == "Test");
    run.send(Command::Pause);
    assert!(run.until(|s| s.error.is_some()).error.unwrap().contains("Pair Soloist"));
    run.stop();
    assert_eq!(peer.hear(), None);
}

#[test]
fn asks_once_what_is_allowed_after_a_change() {
    let (_folder, _listener, run, mut peer) = connected(0);
    peer.say(json!({"type": "playback_changed", "status": "paused"}));
    peer.expect("get_state");
    let mut paused = snapshot("track:0", "paused", true);
    paused["available_actions"] = json!({"play": {}});
    peer.say(paused);
    let state = run.until(|s| s.playback.status == Status::Paused && !s.playback.available_actions.contains("pause"));
    assert!(state.playback.can(crate::Can::Play));
    for event in [
        json!({"type": "playback_changed", "status": "paused"}),
        json!({"type": "volume_changed", "volume": 30}),
        json!({"type": "options_changed", "options": {"shuffle": true}}),
    ] {
        peer.say(event);
    }
    peer.expect_silence();
}

#[test]
fn asks_for_the_rest_of_the_queue() {
    let (_folder, _listener, run, mut peer) = connected(40);
    let count = |n| move |s: &State| s.playback.queue.len() == n;
    // The first ten after a skip. The others are still known.
    peer.say(upcoming(1, 11));
    run.until(count(39));
    assert_eq!(peer.expect("get_queue")["limit"], 100);
    peer.say(upcoming(1, 45));
    run.until(count(44));
    // Something else entirely, and ten are all there is.
    peer.say(upcoming(100, 110));
    run.until(count(10));
    peer.expect("get_queue");
    peer.say(upcoming(100, 110));
    peer.say(upcoming(100, 103));
    run.until(count(3));
    peer.expect_silence();
}

#[test]
fn shows_a_silent_soloist_after_a_moment() {
    let (folder, listener) = here();
    let run = Run::new(folder.settings(), parts("plays"));
    let mut peer = Peer::accept(&listener);
    peer.say(signed_in());
    assert!(run.until_on().playback.logged_in);
}

#[test]
fn connects_again_and_keeps_the_last_state_meanwhile() {
    let (_folder, listener, run, mut peer) = connected(1);
    peer.raw(&[0x88, 0]);
    drop(peer);
    let lost = run.until(|s| matches!(s.link, Link::Failed(_)));
    assert_eq!(lost.playback.track.uri, "track:0");
    run.send(Command::Pause); // is not kept for later
    assert!(run.until(|s| s.error.is_some()).error.unwrap().contains("disconnected"));
    let mut peer = Peer::accept(&listener);
    peer.greet(snapshot("track:7", "playing", true));
    let back = run.until_on();
    assert_eq!((&*back.playback.track.uri, back.error), ("track:7", None));
    peer.expect_silence();
}

#[test]
fn an_answer_that_is_not_json_ends_the_connection() {
    let (_folder, listener, run, mut peer) = connected(0);
    peer.text("{broken");
    run.until(|s| matches!(&s.link, Link::Failed(why) if why.contains("invalid response")));
    drop(peer);
    let mut peer = Peer::accept(&listener);
    peer.greet(snapshot("track:0", "playing", true));
    run.until_on();
}

#[test]
fn starts_its_own_after_the_other_one_is_gone() {
    let folder = Folder::new();
    let exe = std::env::current_exe().unwrap();
    let args = fixture("fake_soloist", "plays", &folder.0);
    let (other, _stderr) = crate::process::Child::start(&exe, &args, crate::process::Piped::Stderr).unwrap();
    folder.wait_for("again", "yes");
    let mut run = Run::new(folder.settings(), parts("plays"));
    run.until_on();
    drop(other);
    run.until(|s| matches!(s.link, Link::Failed(_)));
    run.until_on();
    assert_eq!(folder.read("heard.txt").matches("started").count(), 2);
    run.stop();
}

#[test]
fn does_not_start_a_second_one_beside_one_that_does_not_answer() {
    let folder = Folder::new();
    std::fs::write(folder.0.join("soloist.pid"), std::process::id().to_string()).unwrap();
    let run = Run::new(folder.settings(), parts("plays"));
    run.until(|s| matches!(&s.link, Link::Failed(why) if why.contains("already running")));
    assert_eq!(folder.read("heard.txt"), "");
}

#[test]
fn does_not_trust_a_server_nobody_vouches_for() {
    let folder = Folder::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    folder.claim(u32::MAX - 3, &listener);
    let run = Run::new(folder.settings(), parts("plays"));
    let mut peer = Peer::accept(&listener);
    peer.say(signed_in());
    run.until(|s| matches!(&s.link, Link::Failed(why) if why.contains("could not be verified")));
    assert_eq!(folder.read("heard.txt"), "");
}

#[test]
fn missing_stays_missing_until_asked() {
    let folder = Folder::new();
    let settings = Settings { executable: "there-is-no-such-program.exe".into(), ..folder.settings() };
    let mut run = Run::new(settings, parts("plays"));
    run.until(|s| s.link == Link::Missing);
    run.soloist.as_ref().unwrap().output_changed();
    assert!(run.states.recv_timeout(Duration::from_millis(900)).is_err(), "no retry");
    run.soloist.as_ref().unwrap().retry();
    run.until(|s| s.link == Link::Starting);
    run.until(|s| s.link == Link::Missing);
    assert!(run.stop() < SECOND);
}

#[test]
fn a_failed_start_is_tried_again_ever_more_slowly() {
    let folder = Folder::new();
    let mut run = Run::new(folder.settings(), parts("no key"));
    let state = run.until(|s| matches!(s.link, Link::Failed(_)));
    let Link::Failed(why) = state.link else { unreachable!() };
    assert!(why.contains("code 3") && why.contains("API key") && !why.contains("secret"), "{why}");
    folder.wait_for("heard.txt", "started volume=None\nstarted volume=None\nstarted volume=None");
    assert!(run.stop() < SECOND);
    let tries = folder.read("heard.txt").len();
    thread::sleep(Duration::from_millis(1_500));
    assert_eq!(folder.read("heard.txt").len(), tries, "nothing goes on after the end");
}

#[test]
fn a_soloist_that_dies_is_started_again() {
    let folder = Folder::new();
    let run = Run::new(folder.settings(), parts("plays"));
    run.until_on();
    run.send(Command::Previous); // the pretended one ends itself at this
    run.until(|s| matches!(&s.link, Link::Failed(why) if why.contains("exited")));
    run.until_on();
}

#[test]
fn another_output_starts_ours_again_where_it_was() {
    let folder = Folder::new();
    std::fs::write(folder.0.join("volume.txt"), "17").unwrap();
    let mut run = Run::new(folder.settings(), parts("plays"));
    run.until_on();
    let first = soloist_of(&folder);
    run.soloist.as_ref().unwrap().output_changed();
    run.until(|s| s.link == Link::Starting);
    assert!(has_ended(&first, SECOND));
    run.until_on();
    folder.wait_for("heard.txt", "\"play\"");
    run.stop();
    let heard = folder.read("heard.txt");
    assert!(heard.starts_with("started volume=Some(17)"), "{heard}");
    let (_, second) = heard.split_once("volume=Some(42)").expect("the volume it had last");
    let seek = second.lines().find(|l| l.contains("seek")).unwrap();
    let to = serde_json::from_str::<Value>(seek).unwrap()["position_ms"].as_u64().unwrap();
    assert!((10_000..15_000).contains(&to), "{to}");
    assert!(second.find("seek") < second.find("\"play\""));
    assert_eq!(folder.read("volume.txt"), "42", "saved when leaving");
}

#[test]
fn leaves_at_once_while_soloist_starts() {
    let folder = Folder::new();
    let mut run = Run::new(folder.settings(), parts("silent"));
    folder.wait_for("silent.txt", "ready");
    std::fs::write(folder.0.join("soloist.pid"), folder.read("silent.txt").replace("ready", "")).unwrap();
    let soloist = soloist_of(&folder);
    let took = run.stop();
    assert!(took < SECOND, "{took:?}");
    assert!(has_ended(&soloist, Duration::ZERO));
}

#[test]
fn leaves_at_once_during_the_handshake() {
    let (folder, listener) = here();
    let mut run = Run::new(folder.settings(), parts("plays"));
    let _silent = listener.accept().unwrap();
    thread::sleep(Duration::from_millis(100));
    let took = run.stop();
    assert!(took < SECOND, "{took:?}");
}

#[test]
fn leaves_at_once_between_two_tries() {
    let (folder, listener, mut run, peer) = connected(0);
    drop((peer, listener));
    run.until(|s| matches!(s.link, Link::Failed(_)));
    thread::sleep(Duration::from_millis(100));
    let took = run.stop();
    assert!(took < SECOND, "{took:?}");
    drop(folder);
}

#[test]
fn leaves_at_once_right_after_the_start() {
    for wait in [0, 5, 20, 60] {
        let folder = Folder::new();
        let mut run = Run::new(folder.settings(), parts("plays"));
        thread::sleep(Duration::from_millis(wait));
        let took = run.stop();
        assert!(took < SECOND, "{took:?}");
    }
}

fn with_cover(track: &str, url: &str) -> Value {
    let mut state = snapshot(track, "playing", true);
    state["item"]["decorations"]["visual_identity"] = json!({"cover": [{"size": "large", "url": url}]});
    state
}

#[test]
fn the_cover_follows_the_track() {
    const PLACE: &str = "https://i.scdn.co/image/";
    let (folder, listener) = here();
    let (asked_tx, asked) = mpsc::channel();
    let picture = |name: u8| Image { w: 1, h: 1, bgra: vec![name, 0, 0, 255] };
    // "a" comes at once, "b" never does, whatever the last letter says is the colour.
    let cover: Arc<Load> = Arc::new(move |url: &str, stop: &AtomicBool| {
        let name = *url.as_bytes().last().unwrap();
        asked_tx.send(name).unwrap();
        while name == b'b' && !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(5));
        }
        (name != b'x').then(|| picture(name))
    });
    let mut run = Run::new(folder.settings(), Parts { cover, ..parts("plays") });
    let mut peer = Peer::accept(&listener);
    peer.greet(with_cover("track:a", &format!("{PLACE}a")));
    let shows = |track: &str, name: u8| {
        let state = run.until(|s| s.playback.track.uri == track && s.cover.is_some());
        assert_eq!(*state.cover.unwrap(), picture(name));
    };
    shows("track:a", b'a');
    peer.say(with_cover("track:b", &format!("{PLACE}b")));
    assert_eq!(run.until(|s| s.playback.track.uri == "track:b").cover, None, "never the one of another track");
    assert_eq!((asked.recv().unwrap(), asked.recv().unwrap()), (b'a', b'b'));
    peer.say(with_cover("track:c", &format!("{PLACE}c"))); // does not wait for "b"
    shows("track:c", b'c');
    peer.say(with_cover("track:d", &format!("{PLACE}c")));
    assert!(run.until(|s| s.playback.track.uri == "track:d").cover.is_some(), "the same album");
    assert_eq!(asked.recv().unwrap(), b'c');
    peer.say(with_cover("track:e", "https://example.com/e"));
    assert_eq!(run.until(|s| s.playback.track.uri == "track:e").cover, None);
    peer.say(with_cover("track:x", &format!("{PLACE}x")));
    assert_eq!(run.until(|s| s.playback.track.uri == "track:x").cover, None);
    peer.say(with_cover("track:b", &format!("{PLACE}b")));
    run.until(|s| s.playback.track.uri == "track:b");
    assert_eq!(asked.recv().unwrap(), b'x', "nobody asked for the one from elsewhere");
    assert_eq!(asked.recv().unwrap(), b'b');
    let took = run.stop(); // while "b" loads
    assert!(took < SECOND, "{took:?}");
}

#[test]
fn only_the_newest_volume_is_sent() {
    let commands = [Command::Volume(1), Command::Play, Command::Volume(2), Command::Pause, Command::Volume(3)];
    let mut waiting: VecDeque<Message> = commands.map(Message::Command).into();
    keep_newest_volume(&mut waiting);
    let left: Vec<Command> = waiting
        .into_iter()
        .map(|m| if let Message::Command(command) = m { command } else { panic!("not a command") })
        .collect();
    assert_eq!(left, [Command::Play, Command::Pause, Command::Volume(3)]);
    keep_newest_volume(&mut VecDeque::new());
}

#[test]
fn the_volume_file_may_hold_anything() {
    let folder = Folder::new();
    let settings = folder.settings();
    assert_eq!(load_volume(&settings), None);
    for (text, expected) in [("55\n", Some(55)), ("0", Some(0)), ("101", None), ("loud", None), ("", None)] {
        std::fs::write(&settings.volume_file, text).unwrap();
        assert_eq!(load_volume(&settings), expected, "{text}");
    }
}

fn playing() -> Playback {
    Playback {
        logged_in: true,
        is_active: true,
        status: Status::Playing,
        track: Track { uri: "track:a".into(), duration_ms: 200_000, ..Default::default() },
        position: Position { position_ms: 10_000, timestamp_ms: 1000, speed: 1.0 },
        ..Default::default()
    }
}

#[test]
fn remembers_only_what_plays_here() {
    let now = Instant::now();
    let resume = Resume::from(&playing(), 3000, now).unwrap();
    assert_eq!((&*resume.uri, resume.position_ms, resume.until), ("track:a", 12_000, now + RESUME_WITHIN));
    for other in [
        Playback { status: Status::Paused, ..playing() },
        Playback { is_active: false, ..playing() },
        Playback { logged_in: false, ..playing() },
        Playback::default(),
    ] {
        assert!(Resume::from(&other, 3000, now).is_none());
    }
}

#[test]
fn goes_on_only_where_it_makes_sense() {
    let resume = Resume::from(&playing(), 3000, Instant::now()).unwrap();
    let again = |uri: &str| Playback {
        logged_in: true,
        status: Status::Paused,
        track: Track { uri: uri.into(), ..Default::default() },
        ..Default::default()
    };
    assert!(!resume.ready(&again("")), "no track yet");
    assert!(!resume.ready(&Playback { logged_in: false, ..again("track:a") }));
    assert!(resume.ready(&again("track:a")));
    assert_eq!(resume.commands(&again("track:a")), [Command::Seek(12_000), Command::Play]);
    assert_eq!(resume.commands(&again("track:b")), [Command::Play], "no seeking in another track");
    assert_eq!(resume.commands(&Playback { is_active: true, ..again("track:a") }), []);
}
