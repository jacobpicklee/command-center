//! The state machine, with invented answers instead of a game.

use crate::flow::*;
use cc_play::{Check, Error, GameFile, Progress, Status};
use std::time::{Duration, Instant};

const A: &str = "ash";
const B: &str = "birch";
const C: &str = "cedar";
const D: &str = "dogwood";

fn flow() -> Flow {
    Flow::new([A, B, C, D].map(String::from).to_vec())
}

fn found(outdated: usize) -> Check {
    let file = |i| GameFile { path: format!("{i}.dat"), sha1: [0; 20], url: String::new() };
    Check { files: 76, outdated: (0..outdated).map(file).collect(), bytes: outdated as u64 * 100 }
}

fn look(result: cc_play::Result<Check>) -> Look {
    Look { installed: true, running: false, result }
}

fn failed<T>(why: &str) -> cc_play::Result<T> {
    Err(Error::Failed(why.into()))
}

/// The number of the check that was just asked for, and for whom.
fn checking(f: &mut Flow) -> (Serial, String) {
    match f.take_effects().pop() {
        Some(Effect::Check { serial, account, .. }) => (serial, account),
        other => panic!("no check but {other:?}"),
    }
}

fn updating(f: &mut Flow) -> Serial {
    match f.take_effects().pop() {
        Some(Effect::Update { serial, .. }) => serial,
        other => panic!("no update but {other:?}"),
    }
}

fn starting(f: &mut Flow) -> (Serial, String) {
    match f.take_effects().pop() {
        Some(Effect::Start { serial, account }) => (serial, account),
        other => panic!("no start but {other:?}"),
    }
}

/// Checked just now, with this many files to update.
fn checked(outdated: usize, now: Instant) -> Flow {
    let mut f = flow();
    f.opened();
    let (serial, _) = checking(&mut f);
    f.checked(serial, look(Ok(found(outdated))), now);
    assert_eq!(f.take_effects(), []);
    f
}

/// Starts `name`, which has to be next.
fn starts(f: &mut Flow, name: &str, pid: u32) -> (Serial, usize) {
    let (serial, who) = starting(f);
    assert_eq!((who.as_str(), f.doing(name)), (name, Doing::Starting));
    f.started(serial, Ok(pid));
    assert_eq!((f.doing(name), f.pid_of(name)), (Doing::Playing, Some(pid)));
    let spot = f.take_effects().into_iter().find_map(|e| match e {
        Effect::Place { serial: s, pid: p, spot } if s == serial && p == pid => Some(spot),
        _ => None,
    });
    (serial, spot.expect("a place"))
}

#[test]
fn opening_the_page_asks_and_checks() {
    let now = Instant::now();
    let mut f = flow();
    assert_eq!(f.take_effects(), [], "nothing before that");
    f.opened();
    let effects = f.take_effects();
    let [Effect::Status(status), Effect::Check { serial, account, everything: false }] = &effects[..] else {
        panic!("{effects:?}")
    };
    assert_eq!(account, A);
    f.progress(*serial, Progress::Checking { done: 3, of: 76 }, now);
    assert!(matches!(f.work(), Work::Checking { files: (3, 76), .. }));
    f.got_status(*status, Ok(Status { version: "v1".into(), ..Default::default() }));
    f.checked(*serial, look(Ok(found(0))), now);
    assert!(matches!(f.work(), Work::Nothing));
    assert_eq!(f.take_effects(), [], "and that is all");
    assert_eq!(f.status().unwrap().as_ref().unwrap().version, "v1");
    assert_eq!(f.found().unwrap().check.files, 76);
}

#[test]
fn closing_stops_the_check_and_old_answers_count_for_nothing() {
    let now = Instant::now();
    let mut f = flow();
    f.opened();
    let (old, _) = checking(&mut f);
    f.closed(false);
    assert_eq!(f.take_effects(), [Effect::Stop]);
    f.opened();
    let (new, _) = checking(&mut f);
    assert_ne!(old, new);
    f.checked(old, look(failed("old")), now);
    f.progress(old, Progress::Checking { done: 9, of: 9 }, now);
    assert!(matches!(f.work(), Work::Checking { files: (0, 0), .. }));
    assert_eq!((f.trouble(), f.installed()), (None, None));
    f.checked(new, look(Ok(found(0))), now);
    assert!(f.found().is_some());
    f.got_status(99, failed("not ours"));
    assert!(f.status().is_none());
}

#[test]
fn closing_leaves_a_check_that_is_seen_elsewhere() {
    let mut f = flow();
    f.opened();
    let (serial, _) = checking(&mut f);
    f.closed(true);
    assert_eq!(f.take_effects(), []);
    f.checked(serial, look(Ok(found(0))), Instant::now());
    assert!(f.found().is_some());
}

#[test]
fn a_second_opening_does_not_start_a_second_check() {
    let mut f = flow();
    f.opened();
    f.take_effects();
    f.opened();
    f.check(true);
    assert_eq!(f.take_effects(), []);
}

#[test]
fn nobody_to_check_for() {
    let mut f = Flow::new(Vec::new());
    f.opened();
    assert!(matches!(f.take_effects()[..], [Effect::Status(_)]));
    assert_eq!(f.trouble(), None, "a new user did nothing wrong");
    f.set_accounts(vec![A.into()]);
    f.signed_in(A);
    assert_eq!(checking(&mut f).1, A);
}

#[test]
fn signing_in_while_the_page_is_closed_checks_nothing() {
    let mut f = flow();
    f.signed_in(A);
    assert_eq!(f.take_effects(), []);
}

#[test]
fn play_starts_at_once_after_a_recent_check() {
    let now = Instant::now();
    let mut f = checked(0, now);
    f.play([A], now + Duration::from_secs(299));
    starts(&mut f, A, 7);
    assert_eq!(f.take_effects(), []);
}

#[test]
fn play_checks_first_if_the_last_one_is_old() {
    let now = Instant::now();
    let mut f = checked(0, now);
    let later = now + Duration::from_secs(300);
    f.play([A], later);
    let (serial, _) = checking(&mut f);
    assert_eq!(f.doing(A), Doing::Waiting);
    f.checked(serial, look(Ok(found(0))), later);
    starts(&mut f, A, 7);
}

#[test]
fn play_joins_the_check_that_is_going_on() {
    let now = Instant::now();
    let mut f = flow();
    f.opened();
    let (serial, _) = checking(&mut f);
    f.play([B], now);
    f.closed(false);
    assert_eq!(f.take_effects(), [], "neither a second check nor an end to this one");
    f.checked(serial, look(Ok(found(0))), now);
    starts(&mut f, B, 7);
}

#[test]
fn play_updates_and_then_starts() {
    let now = Instant::now();
    let mut f = checked(3, now);
    f.play([A, B], now);
    let serial = updating(&mut f);
    assert!(f.is_updating());
    assert_eq!((f.doing(A), f.doing(B)), (Doing::Waiting, Doing::Waiting));
    f.closed(false);
    assert_eq!(f.take_effects(), [], "an update goes on without the page");
    // Longer than a check stays fresh.
    let later = now + Duration::from_secs(900);
    f.updated(serial, Updated::Done, later);
    assert!(f.found().unwrap().check.outdated.is_empty());
    starts(&mut f, A, 7);
}

#[test]
fn play_during_an_update_waits_and_can_be_taken_back() {
    let now = Instant::now();
    let mut f = checked(3, now);
    f.update();
    let serial = updating(&mut f);
    f.play([A, B, C], now);
    f.play([B], now);
    f.take_back([A]);
    assert_eq!((f.doing(A), f.doing(B), f.doing(C)), (Doing::Nothing, Doing::Waiting, Doing::Waiting));
    f.updated(serial, Updated::Done, now);
    starts(&mut f, B, 7);
    f.rested(now);
    starts(&mut f, C, 8);
    f.rested(now);
    assert_eq!(f.take_effects(), [], "each only once");
}

#[test]
fn cancelling_an_update() {
    let now = Instant::now();
    let mut f = checked(3, now);
    f.play([A], now);
    let serial = updating(&mut f);
    f.cancel_update();
    f.cancel_update();
    assert_eq!(f.take_effects(), [Effect::Stop], "once");
    assert!(matches!(f.work(), Work::Updating { stopping: true, .. }));
    f.update();
    f.check(false);
    assert_eq!(f.take_effects(), [], "the old one has to end first");
    f.updated(serial, Updated::Failed(Error::Stopped), now);
    assert_eq!((f.take_effects(), f.trouble()), (vec![], None));
    assert_eq!(f.found().unwrap().check.outdated.len(), 3, "still to do");
    f.update();
    updating(&mut f);
}

#[test]
fn play_while_a_cancelled_update_ends_starts_it_again() {
    let now = Instant::now();
    let mut f = checked(3, now);
    f.update();
    let serial = updating(&mut f);
    f.cancel_update();
    f.play([A], now);
    f.take_effects();
    f.updated(serial, Updated::Failed(Error::Stopped), now);
    updating(&mut f);
    assert_eq!(f.doing(A), Doing::Waiting);
}

#[test]
fn installing_cannot_be_cancelled() {
    let now = Instant::now();
    let mut f = checked(3, now);
    f.update();
    let serial = updating(&mut f);
    f.progress(serial, Progress::Installing, now);
    f.cancel_update();
    assert_eq!(f.take_effects(), []);
}

#[test]
fn a_failed_update_does_not_start_an_old_game() {
    let now = Instant::now();
    let mut f = checked(3, now);
    f.play([A], now);
    let serial = updating(&mut f);
    f.updated(serial, Updated::Failed(Error::Failed("12 MB are missing".into())), now);
    assert_eq!(f.take_effects(), []);
    assert_eq!(f.trouble(), Some(&Trouble::Update("12 MB are missing".into())));
    assert_eq!(f.doing(A), Doing::Nothing);
}

#[test]
fn after_a_failed_update_the_list_is_not_trusted() {
    let now = Instant::now();
    let fails = || {
        let mut f = checked(3, now);
        f.update();
        let serial = updating(&mut f);
        f.updated(serial, Updated::Failed(Error::Failed("a file arrived damaged".into())), now);
        f
    };
    let mut f = fails();
    f.try_again();
    assert_eq!(f.trouble(), None);
    let (serial, _) = checking(&mut f);
    f.checked(serial, look(Ok(found(2))), now);
    updating(&mut f);

    // The check alone does not begin an update the next time.
    let mut f = fails();
    f.try_again();
    let (serial, _) = checking(&mut f);
    f.checked(serial, look(failed("offline")), now);
    f.check(false);
    let (serial, _) = checking(&mut f);
    f.checked(serial, look(Ok(found(2))), now);
    assert_eq!(f.take_effects(), []);

    let mut f = fails();
    f.play([A], now);
    let (serial, _) = checking(&mut f);
    f.checked(serial, look(Ok(found(0))), now);
    starts(&mut f, A, 7);
}

#[test]
fn a_running_game_is_not_updated() {
    let now = Instant::now();
    // Started by somebody else, as the check saw.
    let mut f = flow();
    f.play([A], now);
    let (serial, _) = checking(&mut f);
    f.checked(serial, Look { installed: true, running: true, result: Ok(found(3)) }, now);
    starts(&mut f, A, 7);
    assert!(!f.can_update());
    f.update();
    assert_eq!(f.take_effects(), []);
    // One of ours plays: the next one needs no check, even a day later.
    f.play([B], now + Duration::from_secs(86_400));
    starts(&mut f, B, 8);

    // Started by somebody else after the check.
    let mut f = checked(3, now);
    f.play([A], now);
    let serial = updating(&mut f);
    f.updated(serial, Updated::Running, now);
    starts(&mut f, A, 7);

    // The same, but nobody waits.
    let mut f = checked(3, now);
    f.update();
    let serial = updating(&mut f);
    f.updated(serial, Updated::Running, now);
    assert!(matches!(f.trouble(), Some(Trouble::Update(_))));
}

#[test]
fn playing_needs_no_check_even_while_one_goes_on() {
    let now = Instant::now();
    let mut f = checked(0, now);
    f.play([A], now);
    starts(&mut f, A, 7);
    f.opened();
    checking(&mut f);
    f.play([B], now);
    starts(&mut f, B, 8);
}

#[test]
fn a_failed_check_is_only_told_if_starting_fails_too() {
    let now = Instant::now();
    let mut f = flow();
    f.play([A], now);
    let (serial, _) = checking(&mut f);
    f.checked(serial, look(failed("offline")), now);
    assert_eq!(f.trouble(), None);
    let (serial, _) = starting(&mut f);
    f.started(serial, failed("no answer"));
    assert_eq!(f.failed(), [(A.to_string(), "no answer".to_string())]);
    assert_eq!(f.unchecked(), Some("offline"));
    // The next try checks again.
    f.play([A], now);
    assert!(f.failed().is_empty());
    let (serial, _) = checking(&mut f);
    assert_eq!(f.unchecked(), None);
    f.checked(serial, look(Ok(found(0))), now);
    starts(&mut f, A, 7);
}

#[test]
fn a_failed_check_without_a_game_or_without_play() {
    let now = Instant::now();
    let mut f = flow();
    f.play([A], now);
    let (serial, _) = checking(&mut f);
    f.checked(serial, Look { installed: false, running: false, result: failed("offline") }, now);
    assert_eq!((f.trouble(), f.doing(A)), (Some(&Trouble::Check("offline".into())), Doing::Nothing));
    assert!(!f.can_play());
    f.opened();
    let (serial, _) = checking(&mut f);
    f.checked(serial, look(failed("offline")), now);
    assert_eq!(f.trouble(), Some(&Trouble::Check("offline".into())));
    assert_eq!(f.take_effects(), []);
}

#[test]
fn not_installed() {
    let now = Instant::now();
    let mut f = flow();
    f.play([A], now);
    let (serial, _) = checking(&mut f);
    f.checked(serial, Look { installed: false, running: false, result: Ok(found(76)) }, now);
    assert_eq!((f.take_effects(), f.doing(A)), (vec![], Doing::Nothing), "Play does not load the whole game");
    assert!(!f.can_play());
    f.update();
    let serial = updating(&mut f);
    assert!(f.can_play(), "waits for the installation");
    f.play([A], now);
    f.updated(serial, Updated::Done, now);
    assert_eq!(f.installed(), Some(true));
    starts(&mut f, A, 7);
}

#[test]
fn a_group_starts_in_order_with_a_pause() {
    let now = Instant::now();
    let mut f = checked(0, now);
    f.play([C, A, D, B], now);
    for (i, name) in [C, A, D, B].into_iter().enumerate() {
        let (_, spot) = starts(&mut f, name, 10 + i as u32);
        assert_eq!(spot, i, "each in its corner");
        if i < 3 {
            assert_eq!(f.take_effects(), [], "not at once");
            f.rested(now);
        }
    }
    assert_eq!(f.playing(), 4);
}

#[test]
fn the_pause_is_asked_for_and_kept() {
    let now = Instant::now();
    let mut f = checked(0, now);
    f.play([A, B], now);
    let (serial, _) = starting(&mut f);
    f.started(serial, Ok(7));
    assert_eq!(f.take_effects().last(), Some(&Effect::Rest(Duration::from_secs(2))));
    f.play([C], now);
    assert_eq!(f.take_effects(), []);
    f.rested(now);
    starts(&mut f, B, 8);
}

#[test]
fn a_group_skips_who_plays_and_fills_the_free_corners() {
    let now = Instant::now();
    let mut f = checked(0, now);
    f.play([A, B], now);
    let (first, _) = starts(&mut f, A, 1);
    f.rested(now);
    starts(&mut f, B, 2);
    f.ended(first);
    assert_eq!(f.doing(A), Doing::Nothing);
    f.play([A, B, C], now);
    assert_eq!(starts(&mut f, A, 3).1, 0, "the corner that became free");
    f.rested(now);
    assert_eq!(starts(&mut f, C, 4).1, 2);
    f.rested(now);
    assert_eq!(f.take_effects(), []);
}

#[test]
fn one_that_fails_does_not_stop_the_group() {
    let now = Instant::now();
    let mut f = checked(0, now);
    f.play([A, B, C], now);
    let (serial, _) = starting(&mut f);
    f.started(serial, failed("banned"));
    f.rested(now + Duration::from_secs(3600));
    let (serial, name) = starting(&mut f);
    assert_eq!(name, B, "no new check in the middle of a group");
    f.started(serial, Err(Error::SignedOut));
    f.rested(now);
    assert_eq!(starts(&mut f, C, 3).1, 0);
    assert_eq!(f.failed().len(), 2);
    assert_eq!(f.doing(B), Doing::SignedOut);
    f.play([B], now);
    assert_eq!(f.take_effects(), [], "has to sign in first");
    f.signed_in(B);
    assert_eq!(f.doing(B), Doing::Nothing);
}

#[test]
fn a_game_that_ends_before_it_counts_as_started() {
    let now = Instant::now();
    let mut f = checked(0, now);
    f.play([A], now);
    let (serial, _) = starting(&mut f);
    f.ended(serial);
    f.started(serial, Ok(7));
    assert_eq!((f.doing(A), f.take_effects()), (Doing::Nothing, vec![]));
    assert_eq!(f.failed().len(), 1);
}

#[test]
fn the_next_account_checks_if_the_first_is_signed_out() {
    let now = Instant::now();
    let mut f = flow();
    f.play([B], now);
    let (serial, first) = checking(&mut f);
    assert_eq!(first, A);
    f.checked(serial, look(Err(Error::SignedOut)), now);
    assert_eq!(f.doing(A), Doing::SignedOut);
    let (serial, second) = checking(&mut f);
    assert_eq!((second.as_str(), f.doing(B)), (B, Doing::Waiting));
    f.checked(serial, look(Ok(found(0))), now);
    starts(&mut f, B, 7);
}

#[test]
fn nobody_is_signed_in() {
    let now = Instant::now();
    let mut f = flow();
    f.check(true);
    for _ in 0..4 {
        let effects = f.take_effects();
        let [Effect::Check { serial, everything: true, .. }] = effects[..] else { panic!("{effects:?}") };
        f.checked(serial, look(Err(Error::SignedOut)), now);
    }
    assert_eq!((f.take_effects(), f.trouble()), (vec![], Some(&Trouble::SignedOut)));
    f.play([A, B], now);
    assert_eq!(f.take_effects(), []);
    f.opened();
    assert!(matches!(f.take_effects()[..], [Effect::Status(_)]));
    f.signed_in(C);
    assert_eq!(f.trouble(), None);
    assert_eq!(checking(&mut f).1, C);
    f.set_accounts(Vec::new());
    assert_eq!(f.trouble(), None);
}

#[test]
fn accounts_come_go_and_change_names() {
    let now = Instant::now();
    let mut f = checked(3, now);
    f.update();
    let serial = updating(&mut f);
    f.play([A, B, C], now);
    f.renamed(A, "alder");
    f.set_accounts(["alder", C].map(String::from).to_vec());
    assert_eq!((f.doing("alder"), f.doing(B), f.doing(C)), (Doing::Waiting, Doing::Nothing, Doing::Waiting));
    f.updated(serial, Updated::Done, now);
    let (serial, name) = starting(&mut f);
    assert_eq!(name, "alder");
    f.renamed("alder", A);
    f.started(serial, Ok(7));
    f.renamed(A, "aspen");
    assert_eq!(f.doing("aspen"), Doing::Playing);
    f.play(["nobody"], now);
    assert_eq!(f.doing("nobody"), Doing::Nothing);
}

#[test]
fn the_speed_comes_from_the_progress() {
    let now = Instant::now();
    let mut f = checked(3, now);
    f.update();
    let serial = updating(&mut f);
    for s in 0..3 {
        let step = Progress::Downloading { done: 1, of: 3, bytes: s * 1000, of_bytes: 9000 };
        f.progress(serial, step, now + Duration::from_secs(s));
    }
    let Work::Updating { rate, step, .. } = f.work() else { panic!() };
    assert_eq!(rate.speed(), Some(1000));
    assert!(matches!(step, Some(Progress::Downloading { bytes: 2000, .. })));
}
