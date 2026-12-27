//! Pictures of every state in `target/shots/chat-*.png`, with invented people: `cargo run -p cc-chat --example shots`

use cc_chat::{CONNECT, friends, notes, talk, voice};
use cc_core::{Canvas, Id, Result, TextField, Widget, shot};
use cc_discord::{Call, Chat, Friend, Friends, Link, Note, Person, Said, State, Status};
use std::path::Path;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

const NAMES: [&str; 5] = ["Balou", "Clement Flapdoodle the Third of Somewhere", "Hazel", "Mira", "éric"];

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let on = || State { link: Link::On, ..State::default() };
    let call = call(4);
    let many = Call { people: (0..40).map(|n| person(n, NAMES[n % 5])).collect(), ..call.clone() };
    let refused = Some("Discord refused: no permission to do this here (4003)".into());
    let long = Some(Call { name: "A very long name of a voice channel that goes on".into(), ..call.clone() });

    draw_voice("call", None, &State { call: Some(call.clone()), ..on() })?;
    draw_voice("muted", Some(voice::MUTE), &State { call: Some(call.clone()), mute: true, ..on() })?;
    draw_voice("deafened", Some(voice::LEAVE), &State { call: long, deaf: true, error: refused, ..on() })?;
    draw_voice("many", Some(voice::DEAFEN), &State { call: Some(many), ..on() })?;
    draw_voice("no-call", None, &on())?;
    draw_voice("off", None, &State::default())?;
    draw_voice("logged-out", None, &State { link: Link::LoggedOut, ..on() })?;
    draw_voice("sign-in", Some(CONNECT), &State { link: Link::SignedOut, ..on() })?;
    draw_voice("asking", None, &State { link: Link::Asking, ..on() })?;
    let why = "Discord closed the connection: the pipe has been ended, and that is a long story".into();
    draw_voice("failed", None, &State { link: Link::Failed(why), ..on() })?;

    draw_notes("messages", Some(notes::NOTE + 1), &State { notes: messages(3), ..on() })?;
    draw_notes("messages-many", Some(notes::CLEAR), &State { notes: messages(12), ..on() })?;
    draw_notes("messages-none", None, &on())?;
    draw_notes("messages-sign-in", None, &State { link: Link::SignedOut, notes: messages(8), ..on() })?;

    let few = || Friends::On(NAMES.iter().enumerate().map(|(n, name)| friend(n, name)).collect());
    let lots = Friends::On((0..40).map(|n| friend(n % 3, NAMES[n % 5])).collect());
    draw_friends("friends", Some(friends::FRIEND + 1), false, &State { friends: few(), ..on() })?;
    draw_friends("friends-all", Some(friends::OFFLINE), true, &State { friends: few(), ..on() })?;
    draw_friends("friends-many", None, true, &State { friends: lots, ..on() })?;
    draw_friends("friends-none", None, false, &State { friends: Friends::On(Vec::new()), ..on() })?;
    draw_friends("friends-allow", None, false, &State { friends: Friends::NotAllowed, ..on() })?;

    let texts = [
        "are you coming?",
        "yes! give me ten minutes, I still have to find my other shoe and feed the cat",
        "ok 👍",
        "line one\nline two",
        "https://example.com/a/very/long/address/that/does/not/break/anywhere/at/all.html",
    ];
    let said = |n: usize| Said {
        id: n.to_string(),
        mine: n % 2 == 1,
        text: texts[n % texts.len()].into(),
        at: if n < 3 { "Sat 9:12 PM".into() } else { "9:41 PM".into() },
    };
    let chat = |count| Chat {
        with: "1".into(),
        said: (0..count).map(said).collect(),
        loading: false,
        sending: false,
        error: None,
    };
    draw_talk("talk", "", None, &chat(4))?;
    draw_talk("talk-long", "on my way", Some(talk::CLOSE), &chat(12))?;
    draw_talk("talk-empty", "", None, &chat(0))?;
    draw_talk(
        "talk-failed",
        "hello",
        None,
        &Chat { error: Some("Not sent: You are being rate limited (429)".into()), ..chat(2) },
    )
}

fn friend(n: usize, name: &str) -> Friend {
    let status = [Status::Online, Status::Idle, Status::Busy, Status::Offline][n.min(3)];
    Friend { id: n.to_string(), name: name.into(), status, unread: if n == 2 { 2 } else { 0 } }
}

fn draw_friends(name: &str, hover: Option<Id>, all: bool, state: &State) -> Result<()> {
    let view = friends::View::new(state, all, 0);
    picture(name, hover, friends::SIZE, |c| friends::paint(&view, c))
}

fn draw_talk(name: &str, text: &str, hover: Option<Id>, chat: &Chat) -> Result<()> {
    let mut field = TextField::default();
    field.set(text);
    let friend = friend(1, "Mira");
    let view = talk::View { friend: &friend, chat, field: &field, scroll: 0.0 };
    picture(name, hover, talk::SIZE, |c| talk::paint(&view, c))
}

fn person(n: usize, name: &str) -> Person {
    Person { id: n.to_string(), name: name.into(), mute: n == 2 || n == 3, deaf: n == 3, talking: n == 0 }
}

fn call(people: usize) -> Call {
    let people = NAMES.iter().take(people).enumerate().map(|(n, name)| person(n, name)).collect();
    Call { channel: "1".into(), name: "General".into(), people }
}

fn messages(count: usize) -> Vec<Note> {
    let texts = [
        ("Mira", "are you coming?"),
        ("Hazel (#plans, The Garden Club)", "@you can you bring the blue one tomorrow, or is that too much to carry?"),
        ("Balou", "ok 👍"),
    ];
    let note = |n: usize| {
        let (title, body) = texts[n % texts.len()];
        Note { channel: "1".into(), title: title.into(), body: body.into(), at: format!("9:{:02} PM", 59 - n) }
    };
    (0..count).map(note).collect()
}

fn draw_voice(name: &str, hover: Option<Id>, state: &State) -> Result<()> {
    let view = voice::View::new(state);
    picture(name, hover, voice::SIZE, |c| voice::paint(&view, c))
}

fn draw_notes(name: &str, hover: Option<Id>, state: &State) -> Result<()> {
    let view = notes::View::new(state);
    picture(name, hover, notes::SIZE, |c| notes::paint(&view, c))
}

fn picture(name: &str, hover: Option<Id>, (w, h): (f32, f32), paint: impl FnOnce(&Canvas)) -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
    std::fs::create_dir_all(&dir)?;
    shot::png(&dir.join(format!("chat-{name}.png")), w, h, hover, shot::DESKTOP, |c| {
        Widget::paint_frame(c);
        paint(c);
    })
}
