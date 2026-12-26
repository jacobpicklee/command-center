//! Pictures of every state, with invented names: `cargo run -p cc-games --example shots`

use cc_core::theme::{BASE, MANTLE, RADIUS};
use cc_core::{Bitmap, Canvas, GameAccount, Id, Image, Page, Rect, Result, Widget, shot};
use cc_games::flow::{Effect, Flow, Look, Serial, Updated};
use cc_games::form::{Field, Form};
use cc_games::text::Words;
use cc_games::view::{self, Body, Main, More, View, paint};
use cc_games::widget;
use cc_games::wow::{flow as wow_flow, view as wow_view};
use cc_play::wow::{Client, Id as ProcessId, Kind, Wow};
use cc_play::{Check, Error, GameFile, Progress, Status};
use std::path::Path;
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

const WORDS: Words = Words { game: "Corporate Clash", character: "toon", most: 6 };
const ACCOUNTS: [(&str, Option<u8>); 4] =
    [("Marigold", Some(0)), ("Clement Flapdoodle", Some(0)), ("Hazel", Some(2)), ("Basil Softpaws", None)];
const MB: u64 = 1 << 20;

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    main_pages()?;
    crowded()?;
    forms()?;
    wow()
}

fn save(name: &str, hover: Option<Id>, view: &View) -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
    std::fs::create_dir_all(&dir)?;
    let (w, h) = Page::OVERLAY;
    shot::png(&dir.join(format!("cc-games-{name}.png")), w, h, hover, shot::DESKTOP, |c| {
        frame(c);
        c.clipped(Page::AREA, |c| paint(view, c));
    })
}

/// About what the overlay draws around a page.
fn frame(c: &Canvas) {
    c.panel();
    c.fill(Rect::new(1.0, 1.0, 216.0, 558.0), RADIUS - 1.0, MANTLE);
    c.fill(Rect::new(204.0, 1.0, 14.0, 558.0), 0.0, BASE);
}

fn all() -> Vec<String> {
    ACCOUNTS.iter().map(|(name, _)| name.to_string()).collect()
}

fn files(outdated: usize, bytes: u64) -> Look {
    let file = GameFile { path: "a.dat".into(), sha1: [0; 20], url: String::new() };
    let check = Check { files: 76, outdated: vec![file; outdated], bytes };
    Look { installed: true, running: false, result: Ok(check) }
}

fn online() -> Status {
    Status { version: "v1.12.3".into(), players: Some(12), ..Status::default() }
}

/// A game that was just opened, and what its check will bring.
fn opened(accounts: Vec<String>, status: cc_play::Result<Status>) -> (Flow, Serial) {
    let mut flow = Flow::new(accounts);
    flow.opened();
    let mut check = 0;
    for effect in flow.take_effects() {
        match effect {
            Effect::Status(serial) => flow.got_status(serial, status.clone()),
            Effect::Check { serial, .. } => check = serial,
            _ => {}
        }
    }
    (flow, check)
}

fn checked(look: Look) -> Flow {
    let (mut flow, serial) = opened(all(), Ok(online()));
    flow.checked(serial, look, Instant::now());
    flow
}

fn play_all(flow: &mut Flow, now: Instant) {
    ACCOUNTS.iter().for_each(|(name, _)| flow.play(name, now));
}

/// The number of the work that was just asked for.
fn serial(flow: &mut Flow) -> Serial {
    let last = flow.take_effects().into_iter().next_back();
    match last {
        Some(Effect::Check { serial, .. } | Effect::Update { serial, .. } | Effect::Start { serial, .. }) => serial,
        _ => panic!("nothing was asked for"),
    }
}

fn main_view(flow: &Flow, accounts: &[GameAccount]) -> View {
    let mut main = Main::new(flow, accounts, WORDS, Instant::now());
    let icon = Image::from_bytes(cc_play::GAMES[0].icon(), 64).and_then(|i| Bitmap::new(&i));
    main.icon = icon.ok();
    View { words: WORDS, body: Body::Main(Box::new(main)) }
}

fn four() -> Vec<GameAccount> {
    let account = |(name, slot): &(&str, _)| GameAccount { game: String::new(), name: name.to_string(), slot: *slot };
    ACCOUNTS.iter().map(account).collect()
}

/// The page and the widget in this state.
fn page(name: &str, hover: Option<Id>, flow: &Flow) -> Result<()> {
    save(name, hover, &main_view(flow, &four()))?;
    save_widget(name, hover, &widget::View::new(flow, &four(), WORDS, Instant::now()))
}

fn save_widget(name: &str, hover: Option<Id>, view: &widget::View) -> Result<()> {
    let icon = Image::from_bytes(cc_play::GAMES[0].icon(), 40).and_then(|i| Bitmap::new(&i)).ok();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/shots/cc-games-widget-{name}.png"));
    let (w, h) = view.size();
    shot::png(&path, w, h, hover, shot::DESKTOP, |c| {
        Widget::paint_frame(c);
        widget::paint(view, icon.as_ref(), c);
    })
}

fn main_pages() -> Result<()> {
    let now = Instant::now();
    let ready = checked(files(0, 0));
    page("ready", None, &ready)?;
    page("ready-hover-play", Some(view::ACCOUNT_PLAY + 1), &ready)?;
    page("ready-hover-account", Some(view::ACCOUNT + 1), &ready)?;
    page("ready-hover-check", Some(view::CHECK_AGAIN), &ready)?;
    let unknown = Flow::new(all());
    page("unknown", Some(widget::SETUP), &unknown)?;

    let (mut flow, check) = opened(all(), Ok(online()));
    flow.progress(check, Progress::Checking { done: 12, of: 76 }, now);
    page("checking", None, &flow)?;

    let mut flow = checked(files(5, 486 * MB));
    page("update", None, &flow)?;
    play_all(&mut flow, now);
    let update = serial(&mut flow);
    flow.take_back(ACCOUNTS[3].0);
    for s in 0..3 {
        let step = Progress::Downloading { done: 2, of: 5, bytes: (130 + s * 41) * MB, of_bytes: 486 * MB };
        flow.progress(update, step, now + Duration::from_secs(s));
    }
    page("updating", None, &flow)?;
    page("updating-hover-row", Some(view::ACCOUNT_PLAY + 1), &flow)?;
    flow.progress(update, Progress::Installing, now);
    page("moving", None, &flow)?;
    flow.updated(update, Updated::Failed(Error::Failed("There are 212 MB missing on drive C.".into())), now);
    page("update-failed", None, &flow)?;

    let mut flow = checked(Look { installed: false, ..files(76, 1_800_000_000) });
    page("install", None, &flow)?;
    flow.update();
    serial(&mut flow);
    flow.cancel_update();
    page("stopping", None, &flow)?;

    let mut flow = checked(files(0, 0));
    play_all(&mut flow, now);
    let first = serial(&mut flow);
    page("starting", None, &flow)?;
    flow.started(first, Ok(1));
    flow.rested(now);
    let second = serial(&mut flow);
    flow.started(second, Ok(2));
    ACCOUNTS.iter().for_each(|(name, _)| flow.take_back(name));
    page("running", None, &flow)?;
    flow.play(ACCOUNTS[2].0, now);
    flow.rested(now);
    let third = serial(&mut flow);
    flow.started(third, Err(Error::SignedOut));
    page("signed-out", Some(view::ACCOUNT_PLAY + 2), &flow)?;

    let offline = || Err(Error::Failed("There is no connection to corporateclash.net. Is the PC online?".into()));
    let (mut flow, check) = opened(all(), offline().map(|()| online()));
    flow.checked(check, Look { result: offline().map(|()| Check::default()), ..files(0, 0) }, now);
    page("offline", None, &flow)?;

    let closed = Status {
        closed: Some("The servers are being updated. They will be back at 8 pm.".into()),
        notice: Some("The official launcher has changed. Updating may not work until command-center knows how.".into()),
        ..online()
    };
    let (mut flow, check) = opened(all(), Ok(closed));
    flow.checked(check, files(5, 486 * MB), now);
    page("closed", None, &flow)?;

    let (flow, _) = opened(Vec::new(), Ok(online()));
    save_widget("empty", None, &widget::View::new(&flow, &[], WORDS, now))?;
    save("empty", None, &main_view(&flow, &[]))
}

/// Very many, and very long.
fn crowded() -> Result<()> {
    let long = "The Extraordinarily Long Name Of Somebody".to_string();
    let mut accounts = four();
    accounts.extend((1..20).map(|i| GameAccount { game: String::new(), name: format!("{long} {i}"), slot: Some(5) }));
    let names: Vec<String> = accounts.iter().map(|a| a.name.clone()).collect();
    let (mut flow, check) = opened(names, Ok(Status { version: long.repeat(3), ..online() }));
    let sentence = "Something that takes far more words to explain than anybody would want to read. ";
    flow.checked(check, Look { result: Err(Error::Failed(sentence.repeat(5))), ..files(0, 0) }, Instant::now());
    let mut view = main_view(&flow, &accounts);
    save("many", None, &view)?;
    let mut small = widget::View::new(&flow, &accounts, WORDS, Instant::now());
    save_widget("many", None, &small)?;
    small.scroll = small.max_scroll();
    save_widget("many-scrolled", None, &small)?;
    let most = view::max_scroll(&view);
    if let Body::Main(main) = &mut view.body {
        main.scroll = most;
    }
    save("many-scrolled", None, &view)
}

/// The widget of World of Warcraft.
fn wow() -> Result<()> {
    use wow_flow::{Flow, Process, Seen, Window};
    let now = Instant::now();
    let save = |name: &str, hover: Option<Id>, flow: &Flow| {
        let view = wow_view::View::new(flow, &Wow::ALL);
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/shots/cc-games-wow-{name}.png"));
        let (w, h) = view.size();
        shot::png(&path, w, h, hover, shot::DESKTOP, |c| {
            Widget::paint_frame(c);
            wow_view::paint(&view, None, c);
        })
    };
    save("ready", None, &Flow::default())?;
    save("ready-hover", Some(wow_view::PLAY + 1), &Flow::default())?;

    // From Play to the game.
    let mut flow = Flow::default();
    flow.play(Wow::Forever, now);
    save("looking", None, &flow)?;
    flow.told_newest(Wow::Forever, Some("new".into()));
    let mut seen = Seen { client: Some(Window::default()), says: Some(Client::default()), ..Seen::default() };
    flow.saw(seen.clone(), now);
    save("signing-in", Some(wow_view::PLAY), &flow)?;
    flow.saw(seen.clone(), now + Duration::from_secs(60));
    save("sign-in", None, &flow)?;
    let mut client = Client::default();
    client.read("I [BNLogin] {Main} Logged into Battle.net successfully.");
    client.read("I [GameController] {Main} GameController initialization complete");
    seen.says = Some(client);
    seen.build = Some("old".into());
    flow.saw(seen.clone(), now);
    save("updating", None, &flow)?;
    flow.saw(seen.clone(), now + Duration::from_secs(60));
    save("start-update", None, &flow)?;
    seen.build = Some("new".into());
    flow.saw(seen, now);
    save("starting", None, &flow)?;

    let game = |window, hung| {
        let process = Process { id: ProcessId::default(), kind: Kind::Game(Some(Wow::Retail)), window, hung };
        let mut flow = Flow::default();
        let seen = Seen { games: vec![process], ..Seen::default() };
        flow.saw(seen.clone(), now);
        flow.saw(seen, now + Duration::from_secs(25));
        flow
    };
    save("playing", None, &game(Some(1), false))?;
    save("playing-hover", Some(wow_view::PLAY + 1), &game(Some(1), false))?;
    save("frozen", None, &game(Some(1), true))?;
    let mut flow = game(None, false);
    flow.play(Wow::Forever, now);
    flow.saw(
        Seen {
            games: vec![Process {
                id: ProcessId::default(),
                kind: Kind::Game(Some(Wow::Retail)),
                window: None,
                hung: false,
            }],
            ..Seen::default()
        },
        now,
    );
    save("cleaning-up", None, &flow)?;

    let mut client = Client::default();
    client.read("I [Main] {Main} Running in multiple-instance mode");
    let mut flow = Flow::default();
    flow.play(Wow::Forever, now);
    flow.told_newest(Wow::Forever, None);
    flow.saw(Seen { client: Some(Window::default()), says: Some(client), ..Seen::default() }, now);
    save("trouble", None, &flow)
}

fn forms() -> Result<()> {
    let form = |name: &str, hover, form: Form, locked| {
        save(name, hover, &View { words: WORDS, body: Body::Form { form: Box::new(form), locked } })
    };
    let mut add = Form::new_account();
    form("add-empty", None, add.clone(), false)?;
    add.user.set("marigold");
    form("add-hint", None, add.clone(), false)?;
    add.password.set("0123456789");
    add.name.set("Marigold");
    add.focus = Field::Password;
    form("add", None, add.clone(), false)?;
    form("add-busy", None, Form { busy: Some(1), ..add.clone() }, false)?;
    add.failed("Confirm the new device in the e-mail that Corporate Clash has sent you, and try again.".into());
    form("add-failed", None, add, false)?;

    form("sign-in", None, Form::sign_in("Hazel"), false)?;
    let edit = Form::account("Hazel", None, WORDS);
    form("edit", None, edit.clone(), false)?;
    form("edit-sure", None, Form { sure: true, ..edit.clone() }, false)?;
    form("edit-locked", None, edit, true)?;

    let folder = r"C:\Users\somebody\AppData\Local\Corporate Clash".to_string();
    let more =
        |on| View { words: WORDS, body: Body::More(More { folder: folder.clone(), installed: on, can_check: on }) };
    save("more", Some(view::OPEN_FOLDER), &more(true))?;
    save("more-off", None, &more(false))
}
