use super::*;
use Wow::{Forever, Retail};

const CLIENT: isize = 7;
const GAME: isize = 9;

fn log(lines: &[&str]) -> Option<Client> {
    let mut client = Client::default();
    lines.iter().for_each(|line| client.read(line));
    Some(client)
}

const READY: [&str; 2] = [
    "I [BNLogin] {Main} Logged into Battle.net successfully.",
    "I [GameController] {Main} GameController initialization complete",
];

fn ready_and(more: &str) -> Option<Client> {
    log(&[READY[0], READY[1], more])
}

fn process(kind: Kind, window: Option<isize>) -> Process {
    Process { id: Id::default(), kind, window, hung: false }
}

fn game(wow: Wow, window: Option<isize>) -> Vec<Process> {
    vec![process(Kind::Game(Some(wow)), window)]
}

struct Bench {
    flow: Flow,
    start: Instant,
    /// What runs.
    seen: Seen,
}

impl Bench {
    fn new() -> Bench {
        Bench { flow: Flow::default(), start: Instant::now(), seen: Seen::default() }
    }
    fn with(seen: Seen) -> Bench {
        let mut b = Bench { seen, ..Bench::new() };
        b.at(0);
        b
    }
    /// What to do after so many seconds.
    fn at(&mut self, second: u64) -> Vec<Effect> {
        self.flow.saw(self.seen.clone(), self.start + secs(second));
        self.flow.take_effects()
    }
    fn play(&mut self, wow: Wow, second: u64) {
        self.flow.play(wow, self.start + secs(second));
        assert_eq!(self.flow.take_effects(), [Effect::AskNewest(wow), Effect::Look]);
        self.flow.told_newest(wow, Some("new".into()));
        self.flow.take_effects();
        self.seen.build = Some("new".into());
    }
    fn client(&mut self, minimized: bool, says: Option<Client>) {
        self.seen.client = Some(Window { window: Some(CLIENT), minimized });
        self.seen.says = says;
    }
    fn title(&self) -> &str {
        self.flow.trouble().map_or("", |t| &t.title)
    }
}

/// Up to the running game, with a Battle.net that we started.
fn played() -> Bench {
    let mut b = Bench::with(Seen::default());
    b.play(Forever, 0);
    assert_eq!(b.at(0), [Effect::StartClient]);
    assert_eq!(b.flow.row(Forever), Row::Busy(Step::SigningIn));
    assert_eq!(b.flow.row(Retail), Row::Blocked(""));
    assert_eq!(b.at(1), [], "only once");
    b.client(false, None);
    assert_eq!(b.at(2), []);
    b.client(false, log(&READY[..1]));
    assert_eq!(b.at(3), []);
    b.client(false, log(&READY));
    assert_eq!(b.at(4), [Effect::Minimize(CLIENT), Effect::Launch(Forever)]);
    assert_eq!(b.flow.row(Forever), Row::Busy(Step::Starting));
    b.flow.cancel();
    assert_eq!(b.flow.row(Forever), Row::Busy(Step::Starting), "too late");
    b.client(true, log(&READY));
    b.seen.games = game(Forever, None);
    assert_eq!(b.at(6), []);
    assert_eq!(b.at(50), [], "slow, not left over");
    b.seen.games = game(Forever, Some(GAME));
    assert_eq!(b.at(55), []);
    assert_eq!((b.flow.row(Forever), b.flow.row(Retail)), (Row::Playing, Row::Blocked("Forever")));
    assert_eq!(b.flow.again(), None, "nothing to wait for");
    b
}

#[test]
fn everything_closed_until_everything_is_closed() {
    let mut b = played();
    b.seen.games = game(Forever, None);
    assert_eq!(b.at(100), [], "it is saving");
    assert!(b.flow.again().is_some());
    b.seen.games.clear();
    assert_eq!(b.at(105), [Effect::Close(CLIENT)]);
    assert_eq!(b.at(106), [], "only once");
    b.seen = Seen::default();
    b.at(107);
    assert_eq!((b.flow.again(), b.flow.wants()), (None, (false, None)));
}

#[test]
fn battle_net_stays_while_it_is_needed() {
    let mut b = played();
    b.seen.games.clear();
    b.client(true, ready_and("[InstallManager] {Main} Update started: wow"));
    assert_eq!(b.at(100), []);
    assert!(b.flow.again().is_some(), "waits for the update");
    b.client(true, log(&READY));
    assert_eq!(b.at(200), [Effect::Close(CLIENT)]);

    let mut b = played();
    b.seen.games.clear();
    b.client(false, log(&READY));
    assert_eq!((b.at(100), b.flow.again()), (vec![], None), "the user has opened it");
    b.client(true, log(&READY));
    assert_eq!(b.at(101), [], "and keeps it");

    // It was open before.
    let mut b = Bench::new();
    b.client(false, log(&READY));
    b.play(Retail, 0);
    assert_eq!(b.at(0), [Effect::Launch(Retail)]);
    b.seen.games = game(Retail, Some(GAME));
    assert_eq!(b.at(9), []);
    b.seen.games.clear();
    assert_eq!((b.at(99), b.flow.again()), (vec![], None));
}

#[test]
fn play_while_it_closes_starts_it_again() {
    let mut b = played();
    b.seen.games.clear();
    b.at(100);
    b.play(Retail, 101);
    assert_eq!(b.at(101), []);
    b.client(true, ready_and("[Main] {Main} Shutting down Backend"));
    assert_eq!(b.at(102), []);
    b.seen.client = None;
    b.seen.says = None;
    assert_eq!(b.at(103), [Effect::StartClient]);
}

#[test]
fn only_one_game_at_a_time() {
    let mut b = Bench::with(Seen { games: game(Retail, Some(GAME)), ..Seen::default() });
    assert_eq!((b.flow.row(Forever), b.flow.row(Retail)), (Row::Blocked("Retail"), Row::Playing));
    b.flow.play(Retail, b.start);
    assert_eq!(b.flow.take_effects(), [Effect::ToFront(GAME), Effect::Look]);

    b.seen.games = vec![process(Kind::Game(None), Some(GAME))];
    b.at(1);
    assert_eq!(b.flow.row(Forever), Row::Blocked("Another WoW"));

    // Somebody was faster than us.
    let mut b = Bench::new();
    b.play(Forever, 0);
    b.seen.games = game(Retail, Some(GAME));
    assert_eq!(b.at(0), []);
    assert_eq!(b.flow.row(Forever), Row::Blocked("Retail"));
}

#[test]
fn left_overs_are_ended_and_starting_ones_are_not() {
    let mut b = Bench::with(Seen { games: game(Retail, None), ..Seen::default() });
    b.play(Forever, 5);
    assert_eq!(b.at(6), []);
    assert_eq!(b.flow.row(Forever), Row::Busy(Step::CleaningUp));
    assert_eq!(b.at(29), []);
    assert_eq!(b.at(30), [Effect::End(b.seen.games[0].id)]);
    assert_eq!(b.at(31), [], "only once");
    b.seen.games.clear();
    assert_eq!(b.at(32), [Effect::StartClient]);

    // It had its window just in time.
    let mut b = Bench::with(Seen { games: game(Retail, None), ..Seen::default() });
    b.seen.games = game(Retail, Some(GAME));
    assert_eq!(b.at(29), []);
    b.seen.games = game(Retail, None);
    assert_eq!((b.at(31), b.at(60)), (vec![], vec![]), "counted anew");

    // Voice chat belongs to a game that runs.
    let helper = process(Kind::Helper, None);
    let mut b = Bench::with(Seen { games: game(Retail, Some(GAME)), ..Seen::default() });
    b.seen.games.push(helper.clone());
    assert_eq!((b.at(1), b.at(100)), (vec![], vec![]));
    b.seen.games = vec![helper.clone()];
    assert_eq!(b.at(101), []);
    assert_eq!(b.at(131), [Effect::End(helper.id)]);

    // One that cannot be ended.
    let mut b = Bench::with(Seen { games: game(Retail, None), ..Seen::default() });
    b.play(Forever, 0);
    b.at(0);
    b.at(30);
    b.at(45);
    assert_eq!((b.title(), b.flow.row(Forever)), ("An old WoW does not close", Row::Play));
}

#[test]
fn a_frozen_game_is_only_closed_on_request() {
    let mut b = Bench::with(Seen { games: game(Retail, Some(GAME)), ..Seen::default() });
    b.seen.games[0].hung = true;
    assert_eq!((b.at(1), b.at(20)), (vec![], vec![]));
    assert_eq!(b.flow.row(Retail), Row::Playing, "it may only be loading");
    b.flow.force_close(Retail);
    assert_eq!((b.at(20), b.flow.again().is_some()), (vec![Effect::Look], true));
    assert_eq!(b.at(1000), []);
    assert_eq!((b.flow.row(Retail), b.flow.row(Forever)), (Row::Frozen, Row::Blocked("Retail")));
    assert!(b.flow.again().is_some(), "it may react again");
    b.flow.force_close(Retail);
    assert_eq!(b.flow.take_effects(), [Effect::Look]);
    assert_eq!(b.at(1001), [Effect::End(b.seen.games[0].id)]);
    assert_eq!(b.at(1002), []);

    b.flow.force_close(Retail);
    b.flow.take_effects();
    b.seen.games[0].hung = false;
    assert_eq!(b.at(1003), [], "it reacts again");
    b.seen.games[0].hung = true;
    assert_eq!(b.at(1004), [], "that was another time");
    assert_eq!(b.flow.row(Retail), Row::Playing, "counted anew");
}

#[test]
fn signing_in_by_hand() {
    let mut b = Bench::with(Seen::default());
    b.play(Forever, 0);
    b.at(0);
    b.client(false, log(&[]));
    assert_eq!(b.at(44), []);
    assert_eq!(b.at(45), [Effect::ToFront(CLIENT)]);
    assert_eq!(b.flow.row(Forever), Row::Busy(Step::SignIn));
    assert_eq!(b.at(500), [], "as long as it takes");
    b.client(false, log(&READY));
    assert_eq!(b.at(501), [Effect::Minimize(CLIENT), Effect::Launch(Forever)]);
}

#[test]
fn updates() {
    // Battle.net updates by itself.
    let mut b = Bench::new();
    b.play(Forever, 0);
    b.seen.build = Some("old".into());
    b.client(false, log(&READY));
    assert_eq!(b.at(0), []);
    b.client(false, ready_and("[InstallManager] {Main} Update started: wowf"));
    assert_eq!((b.at(40), b.at(4000)), (vec![], vec![]));
    assert_eq!(b.flow.row(Forever), Row::Busy(Step::Updating));
    b.seen.build = Some("new".into());
    assert_eq!(b.at(4001), [], "not done yet");
    b.client(false, ready_and("[InstallManager] {Main} Update completed: wowf"));
    assert_eq!(b.at(4002), [Effect::Launch(Forever)]);

    // It does not.
    let mut b = Bench::new();
    b.play(Forever, 0);
    b.seen.build = Some("old".into());
    b.client(false, log(&READY));
    assert_eq!((b.at(0), b.at(44)), (vec![], vec![]));
    assert_eq!(b.at(45), [Effect::ToFront(CLIENT)]);
    assert_eq!(b.flow.row(Forever), Row::Busy(Step::StartUpdate));
    assert_eq!(b.at(99), []);
    b.seen.build = Some("new".into());
    assert_eq!(b.at(100), [Effect::Launch(Forever)]);

    // It fails.
    let mut b = Bench::new();
    b.play(Forever, 0);
    let failed = "[ProductState] {Main} InstallState (wowf): currentOperation=Update currentOperationStatus=Failed";
    b.client(false, ready_and(failed));
    assert_eq!(b.at(0), [Effect::ToFront(CLIENT)]);
    assert_eq!((b.title(), b.flow.row(Forever)), ("The update did not work", Row::Play));
    b.flow.dismiss();
    assert_eq!(b.title(), "");

    // Nobody knows the newest build: Battle.net does.
    let mut b = Bench::new();
    b.play(Forever, 0);
    b.flow.told_newest(Forever, None);
    b.client(false, log(&READY));
    b.flow.take_effects();
    assert_eq!(b.at(0), [Effect::Launch(Forever)]);
}

#[test]
fn battle_net_shows_when_it_has_to() {
    let mut b = Bench::new();
    b.client(false, None);
    b.play(Forever, 0);
    assert_eq!((b.at(0), b.at(4)), (vec![], vec![]));
    assert_eq!(b.at(5), [Effect::ToFront(CLIENT)]);
    assert_eq!(b.title(), "Press Play in Battle.net");

    // It must not be asked then: a second copy would open.
    let mut b = Bench::new();
    b.client(false, ready_and("[Main] {Main} Running in multiple-instance mode"));
    b.play(Forever, 0);
    assert_eq!(b.at(0), [Effect::ToFront(CLIENT)]);
    assert_eq!(b.title(), "Battle.net allows several copies");

    let mut b = Bench::new();
    b.client(false, log(&READY));
    b.play(Forever, 0);
    assert_eq!(b.at(0), [Effect::Launch(Forever)]);
    assert_eq!((b.at(44), b.at(45)), (vec![], vec![Effect::ToFront(CLIENT)]));
    assert_eq!(b.title(), "Battle.net did not start the game");

    let mut b = Bench::with(Seen::default());
    b.play(Forever, 0);
    b.at(0);
    assert_eq!((b.at(19), b.at(20)), (vec![], vec![]));
    assert_eq!(b.title(), "Battle.net does not open");
}

#[test]
fn cancelling_starts_nothing() {
    let mut b = Bench::new();
    b.play(Forever, 0);
    b.flow.cancel();
    assert_eq!(b.flow.take_effects(), [Effect::Look]);
    b.client(false, log(&READY));
    assert_eq!(b.at(1), []);
    b.flow.told_newest(Forever, Some("late".into()));
    assert_eq!((b.flow.take_effects(), b.flow.row(Forever)), (vec![], Row::Play));
}
