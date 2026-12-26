//! Pictures of every state, with invented names: `cargo run -p cc-games --example shots`

use cc_core::theme::{BASE, MANTLE, RADIUS};
use cc_core::{Bitmap, Canvas, GameAccount, GameGroup, Id, Image, Page, Rect, Result, Widget, shot};
use cc_games::flow::{Effect, Flow, Look, Serial, Updated};
use cc_games::form::{Field, Form};
use cc_games::text::Words;
use cc_games::view::{self, Body, Main, More, View, paint};
use cc_games::widget;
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
    forms()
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

fn cats() -> GameGroup {
    GameGroup { game: String::new(), name: "CATS".into(), accounts: all() }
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

/// The number of the work that was just asked for.
fn serial(flow: &mut Flow) -> Serial {
    let last = flow.take_effects().into_iter().next_back();
    match last {
        Some(Effect::Check { serial, .. } | Effect::Update { serial, .. } | Effect::Start { serial, .. }) => serial,
        _ => panic!("nothing was asked for"),
    }
}

fn main_view(flow: &Flow, accounts: &[GameAccount], groups: &[GameGroup]) -> View {
    let mut main = Main::new(flow, accounts, groups, WORDS, Instant::now());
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
    save(name, hover, &main_view(flow, &four(), &[cats()]))?;
    save_widget(name, hover, &widget::View::new(flow, &four(), &[cats()], WORDS, Instant::now()))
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
    page("ready-hover-group", Some(view::GROUP), &ready)?;
    page("ready-hover-check", Some(view::CHECK_AGAIN), &ready)?;
    let unknown = Flow::new(all());
    page("unknown", Some(widget::SETUP), &unknown)?;

    let (mut flow, check) = opened(all(), Ok(online()));
    flow.progress(check, Progress::Checking { done: 12, of: 76 }, now);
    page("checking", None, &flow)?;

    let mut flow = checked(files(5, 486 * MB));
    page("update", None, &flow)?;
    flow.play(ACCOUNTS.map(|a| a.0), now);
    let update = serial(&mut flow);
    flow.take_back([ACCOUNTS[3].0]);
    for s in 0..3 {
        let step = Progress::Downloading { done: 2, of: 5, bytes: (130 + s * 41) * MB, of_bytes: 486 * MB };
        flow.progress(update, step, now + Duration::from_secs(s));
    }
    page("updating", None, &flow)?;
    page("updating-hover-waiting", Some(view::GROUP_PLAY), &flow)?;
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
    flow.play(ACCOUNTS.map(|a| a.0), now);
    let first = serial(&mut flow);
    page("starting", None, &flow)?;
    flow.started(first, Ok(1));
    flow.rested(now);
    let second = serial(&mut flow);
    flow.started(second, Ok(2));
    flow.take_back(ACCOUNTS.map(|a| a.0));
    page("running", None, &flow)?;
    flow.play([ACCOUNTS[2].0], now);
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
    save_widget("empty", None, &widget::View::new(&flow, &[], &[], WORDS, now))?;
    save("empty", None, &main_view(&flow, &[], &[]))
}

/// Very many, and very long.
fn crowded() -> Result<()> {
    let long = "The Extraordinarily Long Name Of Somebody".to_string();
    let mut accounts = four();
    accounts.extend((1..20).map(|i| GameAccount { game: String::new(), name: format!("{long} {i}"), slot: Some(5) }));
    let names: Vec<String> = accounts.iter().map(|a| a.name.clone()).collect();
    let (mut flow, check) = opened(names.clone(), Ok(Status { version: long.repeat(3), ..online() }));
    let sentence = "Something that takes far more words to explain than anybody would want to read. ";
    flow.checked(check, Look { result: Err(Error::Failed(sentence.repeat(5))), ..files(0, 0) }, Instant::now());
    let groups = [cats(), GameGroup { name: long.repeat(2), accounts: names, ..cats() }];
    let mut view = main_view(&flow, &accounts, &groups);
    save("many", None, &view)?;
    let mut small = widget::View::new(&flow, &accounts, &groups, WORDS, Instant::now());
    save_widget("many", None, &small)?;
    small.scroll = small.max_scroll();
    save_widget("many-scrolled", None, &small)?;
    let most = view::max_scroll(&view);
    if let Body::Main(main) = &mut view.body {
        main.scroll = most;
    }
    save("many-scrolled", None, &view)
}

fn forms() -> Result<()> {
    let form = |name: &str, hover, form: Form, accounts: Vec<String>, locked| {
        save(name, hover, &View { words: WORDS, body: Body::Form { form: Box::new(form), accounts, locked } })
    };
    let mut add = Form::new_account();
    form("add-empty", None, add.clone(), all(), false)?;
    add.user.set("marigold");
    form("add-hint", None, add.clone(), all(), false)?;
    add.password.set("0123456789");
    add.name.set("Marigold");
    add.focus = Field::Password;
    form("add", None, add.clone(), all(), false)?;
    form("add-busy", None, Form { busy: Some(1), ..add.clone() }, all(), false)?;
    add.failed("Confirm the new device in the e-mail that Corporate Clash has sent you, and try again.".into());
    form("add-failed", None, add, all(), false)?;

    form("sign-in", None, Form::sign_in("Hazel"), all(), false)?;
    let edit = Form::account("Hazel", None, WORDS);
    form("edit", None, edit.clone(), all(), false)?;
    form("edit-sure", None, Form { sure: true, ..edit.clone() }, all(), false)?;
    form("edit-locked", None, edit, all(), true)?;

    let picked = [ACCOUNTS[2].0, ACCOUNTS[0].0].map(String::from);
    form("group", Some(view::PICK + 1), Form::group("CATS", &picked), all(), false)?;
    let many: Vec<String> = (1..30).map(|i| format!("Somebody {i}")).collect();
    let mut crowd = Form::group("Everybody", &many[..6]);
    crowd.error = "There is already one called Everybody".into();
    crowd.scroll = 60.0;
    form("group-many", None, crowd, many, false)?;

    let folder = r"C:\Users\somebody\AppData\Local\Corporate Clash".to_string();
    let more =
        |on| View { words: WORDS, body: Body::More(More { folder: folder.clone(), installed: on, can_check: on }) };
    save("more", Some(view::OPEN_FOLDER), &more(true))?;
    save("more-off", None, &more(false))
}
