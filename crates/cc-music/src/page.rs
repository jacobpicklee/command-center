//! The Music page in the overlay: how the connection is, where Soloist is, its key, and signing in
//! for playlists.

use crate::player::Note;
use cc_core::theme::*;
use cc_core::{Button, Canvas, Id, Input, Look, Page, Rect, Style, TextField};
use cc_soloist::Link;

pub const RETRY: Id = 1;
pub const PATH: Id = 2;
pub const SAVE_PATH: Id = 3;
pub const KEY: Id = 4;
pub const SAVE_KEY: Id = 5;
pub const CLIENT_ID: Id = 6;
pub const SIGN_IN: Id = 7;
pub const SIGN_OUT: Id = 8;
pub const GIVE_UP: Id = 9;

const ENTRY: f32 = 468.0;
const SMALL: Style = Style::new(11.5, OVERLAY1);
const LABEL: Style = Style::new(12.0, SUBTEXT0);
const VALUE: Style = Style::new(13.0, TEXT);

/// What is known about the music, as text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub link: Link,
    pub logged_in: bool,
    /// Who plays, such as "Spotify, on this PC".
    pub player: String,
    /// What Spotify calls this PC.
    pub device: String,
    pub signed_in: SignedIn,
}

/// To Spotify's Web API, for playlists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignedIn {
    /// And why it did not work, if somebody tried.
    No(Option<String>),
    /// The browser is open.
    Waiting,
    Yes,
}

impl Default for SignedIn {
    fn default() -> SignedIn {
        SignedIn::No(None)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Path,
    Key,
    ClientId,
}

/// What the page asks the module for.
#[derive(Debug, PartialEq, Eq)]
pub enum Wish {
    /// Use this `soloist.exe`.
    Path(String),
    /// Hand this key to Soloist.
    Key(String),
    /// Through this app of the user's.
    SignIn(String),
    SignOut,
    /// Do not wait for the browser any longer.
    GiveUp,
    Retry,
}

/// The three fields and what became of them.
#[derive(Clone)]
pub struct Form {
    path: TextField,
    key: TextField,
    client_id: TextField,
    pub focus: Option<Focus>,
    /// A key is on its way to Soloist.
    pub busy: bool,
    /// What became of the last key.
    pub result: Option<Result<(), String>>,
}

impl Form {
    pub fn new(path: &str, client_id: &str) -> Form {
        let field = |text: &str| {
            let mut field = TextField::default();
            field.set(text);
            field
        };
        Form {
            path: field(path),
            client_id: field(client_id),
            key: TextField::secret(),
            focus: None,
            busy: false,
            result: None,
        }
    }

    /// The page was closed. Only the answer to a key that is still on its way is worth keeping.
    pub fn reset(&mut self, path: &str, client_id: &str) {
        *self = Form { busy: self.busy, ..Form::new(path, client_id) };
    }

    /// Enter in a field does the same as the button beside it.
    pub fn input(&mut self, input: &Input) -> Option<Wish> {
        const TAB: u16 = 0x09;
        const ENTER: u16 = 0x0D;
        match *input {
            Input::Key { vk: TAB, .. } => {
                self.focus = Some(match self.focus {
                    Some(Focus::Path) => Focus::Key,
                    Some(Focus::Key) => Focus::ClientId,
                    _ => Focus::Path,
                });
            }
            Input::Key { vk: ENTER, .. } => match self.focus {
                Some(Focus::Path) => return self.submit_path(),
                Some(Focus::Key) => return self.submit_key(),
                Some(Focus::ClientId) => return self.submit_client_id(),
                None => {}
            },
            Input::Click { id: RETRY, button: Button::Left, .. } => return Some(Wish::Retry),
            Input::Click { id: PATH, button: Button::Left, .. } => self.focus = Some(Focus::Path),
            Input::Click { id: KEY, button: Button::Left, .. } => self.focus = Some(Focus::Key),
            Input::Click { id: CLIENT_ID, button: Button::Left, .. } => self.focus = Some(Focus::ClientId),
            Input::Click { id: SIGN_IN, button: Button::Left, .. } => return self.submit_client_id(),
            Input::Click { id: SIGN_OUT, button: Button::Left, .. } => return Some(Wish::SignOut),
            Input::Click { id: GIVE_UP, button: Button::Left, .. } => return Some(Wish::GiveUp),
            Input::Click { id: SAVE_PATH, button: Button::Left, .. } => return self.submit_path(),
            Input::Click { id: SAVE_KEY, button: Button::Left, .. } => return self.submit_key(),
            Input::Key { .. } | Input::Char(_) => match self.focus {
                Some(Focus::Path) => drop(self.path.input(input)),
                Some(Focus::Key) => drop(self.key.input(input)),
                Some(Focus::ClientId) => drop(self.client_id.input(input)),
                None => {}
            },
            _ => {}
        }
        None
    }

    /// Explorer copies paths with quotes around them.
    fn submit_path(&mut self) -> Option<Wish> {
        let path = self.path.text().trim().trim_matches('"').trim().to_string();
        self.path.set(&path);
        (!path.is_empty()).then_some(Wish::Path(path))
    }

    fn submit_client_id(&mut self) -> Option<Wish> {
        let id = self.client_id.text().trim().to_string();
        self.client_id.set(&id);
        (!id.is_empty()).then_some(Wish::SignIn(id))
    }

    fn submit_key(&mut self) -> Option<Wish> {
        let key = self.key.text().trim().to_string();
        if key.is_empty() || self.busy {
            return None;
        }
        self.key = TextField::secret();
        self.busy = true;
        self.result = None;
        Some(Wish::Key(key))
    }
}

pub struct View {
    pub info: Info,
    pub form: Form,
}

/// In [`Page::AREA`].
pub fn paint(view: &View, c: &Canvas) {
    let View { info, form } = view;
    let mut r = Page::AREA;
    c.text("Music", r.take_top(34.0), Style::new(19.0, TEXT).bold());
    c.text("Spotify on this PC, through Soloist", r.take_top(22.0), Style::new(12.0, OVERLAY1));
    r.take_top(10.0);
    card(info, c, &mut r);

    r.take_top(12.0);
    c.text("Where soloist.exe is", r.take_top(24.0), LABEL);
    let path_look = if form.path.is_empty() { Look::Off } else { Look::Plain };
    let mut line = r.take_top(40.0);
    c.entry(PATH, line.take_left(ENTRY), &form.path, "soloist.exe", form.focus == Some(Focus::Path));
    c.push(SAVE_PATH, line.take_right(128.0).center(128.0, 36.0), '\u{f00c}', "Use this", path_look);
    c.text("The full path, or only the name if it is on PATH", r.take_top(22.0), SMALL);

    r.take_top(8.0);
    c.text("Soloist API key", r.take_top(24.0), LABEL);
    let key_look = match form.busy || form.key.is_empty() {
        true => Look::Off,
        false => Look::Primary,
    };
    let mut line = r.take_top(40.0);
    c.entry(KEY, line.take_left(ENTRY), &form.key, "Paste the key", form.focus == Some(Focus::Key));
    c.push(SAVE_KEY, line.take_right(128.0).center(128.0, 36.0), '\u{f084}', "Save key", key_look);
    let (text, color) = match &form.result {
        _ if form.busy => ("Handing it to Soloist…", OVERLAY1),
        None => (
            "Goes straight to Soloist, which keeps it. Both come from developer.spotify.com/documentation/soloist, and Spotify \
             asks for a Premium account.",
            OVERLAY1,
        ),
        // One that runs already has read the old key.
        Some(Ok(())) if info.link == Link::On => ("Saved. Soloist uses it from its next start.", GREEN),
        Some(Ok(())) => ("Saved. Connecting again.", GREEN),
        Some(Err(why)) => (why.as_str(), RED),
    };
    r.take_top(6.0);
    c.paragraph(text, r.take_top(34.0), SMALL.color(color), 2);

    r.take_top(8.0);
    c.text("Client ID, for playlists and liked songs", r.take_top(24.0), LABEL);
    let mut line = r.take_top(40.0);
    c.entry(CLIENT_ID, line.take_left(ENTRY), &form.client_id, "Paste the ID", form.focus == Some(Focus::ClientId));
    let button = line.take_right(128.0).center(128.0, 36.0);
    let (text, color) = match &info.signed_in {
        SignedIn::Yes => {
            c.push(SIGN_OUT, button, '\u{f08b}', "Sign out", Look::Plain);
            ("Signed in. Spotify asks again after half a year.", GREEN)
        }
        SignedIn::Waiting => {
            c.push(GIVE_UP, button, '\u{f00d}', "Cancel", Look::Plain);
            ("Waiting for you to agree in the browser…", OVERLAY1)
        }
        SignedIn::No(why) => {
            let look = if form.client_id.is_empty() { Look::Off } else { Look::Plain };
            c.push(SIGN_IN, button, '\u{f090}', "Sign in", look);
            match why {
                Some(why) => (why.as_str(), RED),
                None => ("From developer.spotify.com/dashboard. Redirect URI: http://127.0.0.1:8989/login", OVERLAY1),
            }
        }
    };
    c.text(text, r.take_top(26.0), SMALL.color(color));
}

fn card(info: &Info, c: &Canvas, r: &mut Rect) {
    const LINE: f32 = 28.0;
    let (dot, state) = match &info.link {
        Link::On => (GREEN, "Connected"),
        Link::Starting => (YELLOW, "Connecting…"),
        Link::Missing => (RED, "Not found"),
        Link::Failed(_) => (RED, "Not connected"),
    };
    // What to do about it, if anything.
    let help = match &info.link {
        Link::On if info.logged_in => None,
        Link::Starting => None,
        Link::Missing => Some("soloist.exe is not there. Say below where it is.".to_string()),
        link => Some(Note::about(link, info.logged_in, &info.device).text),
    };
    let inner = r.w - 32.0;
    let help_height = help.as_ref().map_or(0.0, |h| cc_core::paragraph_height(h, inner, &LABEL, 2) + 10.0);
    let card = r.take_top(16.0 + 3.0 * LINE + help_height);
    c.fill(card, 8.0, MANTLE);
    let mut r = card.inset(16.0, 8.0);

    let mut line = r.take_top(LINE);
    c.text("Soloist", line.take_left(90.0), LABEL);
    if matches!(info.link, Link::Missing | Link::Failed(_)) {
        c.link(RETRY, line.take_right(90.0), "Try again");
    }
    c.fill(line.take_left(8.0).center(8.0, 8.0), 4.0, dot);
    line.take_left(8.0);
    c.text(state, line, VALUE);
    let device = format!("“{}” in Spotify's list of devices", info.device);
    for (label, value) in [("Playing", &info.player), ("This PC", &device)] {
        let mut line = r.take_top(LINE);
        c.text(label, line.take_left(90.0), LABEL);
        c.text(value, line, VALUE);
    }
    if let Some(help) = help {
        r.take_top(4.0);
        c.paragraph(&help, r, LABEL, 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(id: Id) -> Input {
        Input::Click { id, button: Button::Left, x: 0.0, y: 0.0, double: false }
    }
    fn key(vk: u16) -> Input {
        Input::Key { vk, ctrl: false, shift: false, alt: false }
    }
    fn write(form: &mut Form, text: &str) {
        text.chars().for_each(|c| assert_eq!(form.input(&Input::Char(c)), None));
    }

    #[test]
    fn the_path_is_cleaned_up() {
        let mut form = Form::new("", "");
        assert_eq!(form.input(&click(SAVE_PATH)), None, "empty");
        form.input(&click(PATH));
        write(&mut form, "\"C:\\Tools\\soloist.exe\" ");
        assert_eq!(form.input(&key(0x0D)), Some(Wish::Path("C:\\Tools\\soloist.exe".into())));
        assert_eq!(form.path.text(), "C:\\Tools\\soloist.exe");
    }

    #[test]
    fn the_key_does_not_stay() {
        let mut form = Form::new("soloist.exe", "");
        write(&mut form, "nowhere");
        form.input(&key(0x09));
        form.input(&key(0x09));
        assert_eq!(form.focus, Some(Focus::Key));
        assert_eq!(form.input(&key(0x0D)), None, "empty");
        write(&mut form, " invented ");
        assert_eq!(form.input(&click(SAVE_KEY)), Some(Wish::Key("invented".into())));
        assert!(form.key.is_empty() && form.busy);
        write(&mut form, "another");
        assert_eq!(form.input(&key(0x0D)), None, "one at a time");
        form.reset("soloist.exe", "");
        assert!(form.key.is_empty() && form.busy, "the answer is still to come");
        assert_eq!(form.path.text(), "soloist.exe");
    }

    #[test]
    fn signing_in_and_out() {
        let mut form = Form::new("soloist.exe", "");
        assert_eq!(form.input(&click(SIGN_IN)), None, "empty");
        form.input(&click(CLIENT_ID));
        write(&mut form, " abc ");
        assert_eq!(form.input(&key(0x0D)), Some(Wish::SignIn("abc".into())));
        assert_eq!(form.input(&click(GIVE_UP)), Some(Wish::GiveUp));
        assert_eq!(form.input(&click(SIGN_OUT)), Some(Wish::SignOut));
    }

    #[test]
    fn everything_fits_on_the_page() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
        let long = "Something went wrong and the reason for it takes quite a few words to explain. ".repeat(4);
        let info = Info { link: Link::Failed(long.clone()), ..Default::default() };
        let mut form = Form::new("soloist.exe", "id");
        form.result = Some(Err(long));
        write(&mut form, "");
        let view = View { info, form };
        let (w, h) = Page::OVERLAY;
        let areas = cc_core::shot::render(w, h, 1.0, None, |c| paint(&view, c)).unwrap().1;
        let ids: Vec<Id> = areas.iter().map(|a| a.0).collect();
        assert_eq!(ids, [RETRY, PATH, SAVE_PATH, KEY, CLIENT_ID, SIGN_IN], "no key, so nothing to save");
        for (id, r) in areas {
            assert_eq!(r.intersect(&Page::AREA), r, "{id}");
        }
    }
}
