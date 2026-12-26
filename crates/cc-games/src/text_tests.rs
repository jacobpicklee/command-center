use super::*;
use crate::flow::{Effect, Look, Serial, Updated};
use cc_play::{Check, Error, GameFile};

const WORDS: Words = Words { game: "Game", character: "toon", most: 6 };

fn found(outdated: usize, bytes: u64) -> Check {
    let file = GameFile { path: "a".into(), sha1: [0; 20], url: String::new() };
    Check { files: 67, outdated: vec![file; outdated], bytes }
}

/// The server answered, and the check brought this.
fn after(installed: bool, result: cc_play::Result<Check>, now: Instant) -> Flow {
    let mut flow = Flow::new(vec!["Hazel".into(), "Basil".into()]);
    flow.opened();
    for effect in flow.take_effects() {
        match effect {
            Effect::Status(serial) => {
                let status = Status { version: "v1.2".into(), players: Some(12), ..Default::default() };
                flow.got_status(serial, Ok(status));
            }
            Effect::Check { serial, .. } => {
                flow.checked(serial, Look { installed, running: false, result: result.clone() }, now)
            }
            _ => {}
        }
    }
    flow
}

/// The number of the work that was just asked for.
fn serial(flow: &mut Flow) -> Serial {
    match flow.take_effects().pop() {
        Some(Effect::Update { serial, .. } | Effect::Start { serial, .. } | Effect::Check { serial, .. }) => serial,
        other => panic!("{other:?}"),
    }
}

fn button(flow: &Flow) -> Option<(&'static str, bool)> {
    card(flow)?.button.map(|b| (b.word, b.on))
}

/// Says this instead of a status.
fn answered(status: cc_play::Result<Status>) -> Flow {
    let mut flow = Flow::new(Vec::new());
    flow.opened();
    let Some(Effect::Status(serial)) = flow.take_effects().pop() else { panic!() };
    flow.got_status(serial, status);
    flow
}

#[test]
fn the_widget_says_it_in_a_word_or_two() {
    let now = Instant::now();
    let mut flow = after(true, Ok(found(0, 0)), now);
    assert_eq!(brief(&flow, now), ("Up to date".into(), true));
    assert_eq!(brief(&flow, now + KNOWN_FOR), (CHECK.into(), true), "that was long ago");
    flow.check(false);
    assert_eq!(brief(&flow, now), ("Checking files".into(), false));
    let check = serial(&mut flow);
    flow.progress(check, Progress::Checking { done: 1, of: 3 }, now);
    assert_eq!(brief(&flow, now).0, "Checking, 33%");
    assert_eq!(brief(&after(true, Ok(found(2, 1)), now), now), (String::new(), false), "there is a card");
    assert_eq!((character(Some(1), WORDS), character(None, WORDS)), ("Toon 2".into(), "Pick in game".into()));
    let group = |accounts, playing| group_in_short(accounts, playing, WORDS);
    assert_eq!(
        [group(0, 0), group(1, 0), group(3, 0), group(3, 2)],
        ["No accounts yet", "1 toon", "3 toons", "2 of 3 toons playing"]
    );
}

#[test]
fn up_to_date_and_playing() {
    let now = Instant::now();
    let mut flow = after(true, Ok(found(0, 0)), now);
    assert_eq!(status(&flow, WORDS), "v1.2, up to date    12 toons online");
    assert_eq!(card(&flow), None);
    assert_eq!(foot(&flow, now), ("67 files checked just now".into(), true));
    assert_eq!(foot(&flow, now + Duration::from_secs(400)).0, "67 files checked 6 minutes ago");
    flow.play(["Hazel"], now);
    let s = serial(&mut flow);
    flow.started(s, Ok(1));
    assert_eq!(status(&flow, WORDS), "v1.2, up to date    1 of your toons playing");
}

#[test]
fn an_update_from_found_to_done() {
    let now = Instant::now();
    let mut flow = after(true, Ok(found(5, 486 * MB)), now);
    assert_eq!(status(&flow, WORDS), "v1.2 is out    12 toons online");
    assert_eq!(card(&flow).unwrap().detail, "5 files, 486 MB");
    assert_eq!(button(&flow), Some(("Update", true)));
    flow.update();
    let s = serial(&mut flow);
    assert_eq!(card(&flow).unwrap().title, "Updating");
    for i in 0..3 {
        let step = Progress::Downloading { done: 2, of: 5, bytes: (130 + i * 41) * MB, of_bytes: 486 * MB };
        flow.progress(s, step, now + Duration::from_secs(i));
    }
    let c = card(&flow).unwrap();
    assert_eq!((&*c.title, &*c.detail), ("Updating, file 3 of 5", "212 of 486 MB"));
    assert_eq!((&*c.side, button(&flow)), ("41 MB/s, 7 s left", Some(("Cancel", true))));
    assert!((c.bar.unwrap() - 0.436).abs() < 0.001);
    assert_eq!(foot(&flow, now).0, "The game folder changes once every file is here and checked");
    flow.progress(s, Progress::Installing, now);
    assert_eq!(button(&flow), None);
    flow.updated(s, Updated::Done, now);
    assert_eq!(card(&flow), None);
}

#[test]
fn stopping() {
    let now = Instant::now();
    let mut flow = after(true, Ok(found(5, 1)), now);
    flow.update();
    flow.cancel_update();
    let c = card(&flow).unwrap();
    assert_eq!((&*c.title, c.button), ("Stopping", None));
}

#[test]
fn not_installed_or_in_use() {
    let now = Instant::now();
    let mut flow = after(false, Ok(found(67, 1_800_000_000)), now);
    assert_eq!(status(&flow, WORDS), "v1.2, not installed    12 toons online");
    assert_eq!(card(&flow).unwrap().detail, "1.7 GB to download");
    assert_eq!(button(&flow), Some(("Install", true)));
    flow.update();
    assert_eq!(card(&flow).unwrap().title, "Installing");

    // Somebody plays an old version.
    let mut flow = after(true, Ok(found(5, 1)), now);
    flow.play(["Hazel"], now);
    let s = serial(&mut flow);
    flow.updated(s, Updated::Running, now);
    let s = serial(&mut flow);
    flow.started(s, Ok(1));
    assert_eq!(button(&flow), Some(("Update", false)));
    assert!(card(&flow).unwrap().detail.ends_with("Close the game to install it"));
}

#[test]
fn what_went_wrong() {
    let now = Instant::now();
    let why = || Err(Error::Failed("No connection".into()));
    let flow = after(true, why(), now);
    assert_eq!(button(&flow), Some(("Check again", true)));
    assert!(card(&flow).unwrap().bad);
    assert_eq!(foot(&flow, now), (String::new(), true));

    let mut flow = Flow::new(vec!["Hazel".into(), "Basil".into()]);
    flow.play(["Hazel", "Basil"], now);
    let s = serial(&mut flow);
    flow.checked(s, Look { installed: true, running: false, result: why() }, now);
    assert_eq!(card(&flow), None, "not worth a word if the game starts");
    let s = serial(&mut flow);
    flow.started(s, Err(Error::Failed("The server does not answer.".into())));
    let c = card(&flow).unwrap();
    assert_eq!(c.title, "Hazel did not start");
    assert_eq!(c.detail, "The server does not answer. The files could not be checked either: No connection");
    flow.rested(now);
    let s = serial(&mut flow);
    flow.started(s, Err(Error::SignedOut));
    assert_eq!(card(&flow).unwrap().title, "Basil and 1 more did not start");
    flow.dismiss();
    assert_eq!(card(&flow), None);
}

#[test]
fn what_the_server_says() {
    assert_eq!(status(&Flow::new(Vec::new()), WORDS), "");
    let flow = answered(Err(Error::Failed("offline".into())));
    assert_eq!(status(&flow, WORDS), "No answer from the server");
    assert_eq!(news(&flow), (None, None));
    let closed = Status { closed: Some("Maintenance".into()), notice: Some("New".into()), ..Default::default() };
    assert_eq!(news(&answered(Ok(closed))), (Some("Closed: Maintenance".into()), Some("New".into())));
}

#[test]
fn rows() {
    assert_eq!(account(Doing::Nothing, Some(0), WORDS), "toon 1", "people count from 1");
    assert_eq!(account(Doing::Nothing, None, WORDS), "pick in game");
    assert_eq!(account(Doing::Nothing, Some(255), WORDS), "toon 256");
    assert_eq!(group(4, 0, WORDS), "4 toons, one in each corner of the screen");
    assert_eq!(group(4, 2, WORDS), "2 of 4 toons playing");
    assert_eq!(group(1, 0, WORDS), "1 toon");
}

#[test]
fn numbers() {
    assert_eq!([0, 1, 900 * KB, MB, 486 * MB].map(size), ["0 KB", "1 KB", "900 KB", "1 MB", "486 MB"]);
    assert_eq!(size(1_800_000_000), "1.7 GB");
    assert_eq!(part(300 * MB, 1_800_000_000), "0.3 of 1.7 GB");
    assert_eq!(part(1, 900 * KB), "1 of 900 KB");
    assert_eq!([7, 61, 3599, 7500].map(|s| time(Duration::from_secs(s))), ["7 s", "2 min", "60 min", "2 h 5 min"]);
    let ages = [59, 60, 3600, 10_800, 90_000].map(|s| age(Duration::from_secs(s)));
    assert_eq!(ages, ["just now", "a minute ago", "an hour ago", "3 hours ago", "more than a day ago"]);
}
