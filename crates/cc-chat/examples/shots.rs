//! Pictures of every state in `target/shots/chat-*.png`, with invented people: `cargo run -p cc-chat --example shots`

use cc_chat::{friends, notes, servers, talk};
use cc_core::{Canvas, Id, Result, TextField, Widget, shot};
use cc_discord::{Channels, Chat, Friend, Friends, Link, Note, Place, Said, State, Status};
use std::path::Path;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

const NAMES: [&str; 5] = ["Balou", "Clement Flapdoodle the Third of Somewhere", "Hazel", "Mira", "éric"];

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let on = || State { link: Link::On, ..State::default() };
    draw_notes("messages", Some(notes::NOTE + 1), &State { notes: messages(3), ..on() })?;
    draw_notes("messages-many", Some(notes::CLEAR), &State { notes: messages(12), ..on() })?;
    draw_notes("messages-none", None, &on())?;
    draw_notes("off", None, &State::default())?;
    draw_notes("logged-out", None, &State { link: Link::LoggedOut, ..on() })?;
    draw_notes("asking", None, &State { link: Link::Asking, ..on() })?;
    let why = "Discord closed the connection: the pipe has been ended, and that is a long story".into();
    draw_notes("failed", None, &State { link: Link::Failed(why), ..on() })?;
    draw_notes("messages-sign-in", None, &State { link: Link::SignedOut, notes: messages(8), ..on() })?;

    let few = || Friends::On(NAMES.iter().enumerate().map(|(n, name)| friend(n, name)).collect());
    let lots = Friends::On((0..40).map(|n| friend(n % 3, NAMES[n % 5])).collect());
    draw_friends("friends", Some(friends::FRIEND + 1), false, &State { friends: few(), ..on() })?;
    draw_friends("friends-all", Some(friends::OFFLINE), true, &State { friends: few(), ..on() })?;
    draw_friends("friends-many", None, true, &State { friends: lots, ..on() })?;
    draw_friends("friends-none", None, false, &State { friends: Friends::On(Vec::new()), ..on() })?;
    draw_friends("friends-allow", None, false, &State { friends: Friends::NotAllowed, ..on() })?;

    let places = |names: &[&str]| -> Vec<Place> {
        names.iter().enumerate().map(|(n, name)| Place { id: n.to_string(), name: (*name).into() }).collect()
    };
    let servers = places(&["Book Club", "Garden", "The Society for Very Long Names of Servers and Other Things"]);
    let list =
        places(&["announcements", "🎉-party", "general", "a-channel-with-quite-a-long-name-for-this-place", "x", "y"]);
    let channels = |list, loading, error| {
        let channels = Some(Channels { server: "1".into(), list, loading, error });
        State { servers: servers.clone(), channels, ..on() }
    };
    let refused = Some("Discord refused: no permission to do this here (4003)".into());
    draw_servers("servers", Some(servers::PLACE + 1), &State { servers: servers.clone(), ..on() })?;
    draw_servers("servers-inside", Some(servers::BACK), &channels(list, false, None))?;
    draw_servers("servers-loading", None, &channels(Vec::new(), true, None))?;
    draw_servers("servers-refused", None, &channels(Vec::new(), false, refused))?;
    draw_servers("servers-none", None, &on())?;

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

fn draw_servers(name: &str, hover: Option<Id>, state: &State) -> Result<()> {
    let view = servers::View::new(state, 0);
    picture(name, hover, servers::SIZE, |c| servers::paint(&view, c))
}

fn draw_talk(name: &str, text: &str, hover: Option<Id>, chat: &Chat) -> Result<()> {
    let mut field = TextField::default();
    field.set(text);
    let friend = friend(1, "Mira");
    let view = talk::View { friend: &friend, chat, field: &field, scroll: 0.0 };
    picture(name, hover, talk::SIZE, |c| talk::paint(&view, c))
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
