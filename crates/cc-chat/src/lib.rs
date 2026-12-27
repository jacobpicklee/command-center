//! Discord on the desktop: widgets with new messages, friends and servers, and a panel to write to one of them.
//!
//! Discord tells us everything through `cc-discord`. It does not tell when it starts, so its first window makes us
//! connect.

#[doc(hidden)]
pub mod friends;
#[doc(hidden)]
pub mod notes;
mod panel;
#[doc(hidden)]
pub mod servers;
#[doc(hidden)]
pub mod talk;

use cc_core::{
    Button, Canvas, Ctx, Event, Id, Input, Module, Rect, Result, Style, System, Widget, WidgetInput, log, theme,
};
use cc_discord::{Link, Session, State};
use cc_wins::Tracker;
use panel::{After, Panel};
use std::path::PathBuf;
use std::rc::Rc;

/// The app that Discord knows us as. It is public: Discord shows it to everybody who is asked.
const APP: &str = "1586702943615324172";
const NOTES: &str = "discord-messages";
const FRIENDS: &str = "discord-friends";
const SERVERS: &str = "discord-servers";

/// The argument that makes this program the helper for friends, which [`helper`] then is.
pub use cc_discord::HELPER;

/// Never returns before the program that started it has gone, or does not want it any more.
pub fn helper() -> i32 {
    let Some(folder) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from)) else { return 1 };
    cc_discord::helper::run(APP, &folder.join("discord_partner_sdk.dll"))
}

/// Both widgets have it: allows us in Discord, or tries again.
pub const CONNECT: Id = 1;

pub const WIDTH: f32 = 340.0;
pub(crate) const PAD_X: f32 = 16.0;
pub(crate) const PAD_Y: f32 = 14.0;
pub(crate) const HEAD: f32 = 24.0;
pub(crate) const DISCORD: char = '\u{f1ff}';
/// Discord's logo may only have its own colours.
const BLURPLE: cc_core::Color = cc_core::Color::hex(0x5865f2);

enum Msg {
    State(Box<State>),
    Windows,
}

struct Chat {
    ctx: Ctx,
    state: State,
    session: Session,
    /// `None` until a widget is seen. Without widgets there is nothing to do.
    tracker: Option<Tracker>,
    started: bool,
    /// Discord's windows, to notice when that changes.
    windows: Vec<isize>,
    notes: Offer<notes::View>,
    friends: Offer<friends::View>,
    servers: Offer<servers::View>,
    /// Also those who are not there.
    all: bool,
    friends_at: Scroll,
    servers_at: Scroll,
    panel: Option<Panel>,
}

/// How far a list is scrolled.
#[derive(Default)]
struct Scroll {
    top: usize,
    /// Parts of a row not used yet.
    rest: f32,
}

impl Scroll {
    fn turn(&mut self, delta: f32) {
        self.rest -= delta;
        let rows = self.rest.trunc();
        self.rest -= rows;
        self.top = self.top.saturating_add_signed(rows as isize);
    }
}

/// What a widget shows, and whether anybody can see it.
struct Offer<V> {
    seen: bool,
    shown: Option<V>,
}

impl<V: PartialEq + Clone> Offer<V> {
    const NEW: Offer<V> = Offer { seen: false, shown: None };

    /// `Some` if it has to be drawn. The first time is what puts the widget on the list.
    fn change(&mut self, view: V) -> Option<V> {
        if self.shown.as_ref() == Some(&view) || (!self.seen && self.shown.is_some()) {
            return None;
        }
        self.shown = Some(view.clone());
        Some(view)
    }
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let session =
        Session::start(APP, std::env::current_exe()?, ctx.poster().callback(|state| Msg::State(Box::new(state))))?;
    let mut chat = Chat {
        ctx: ctx.clone(),
        state: State::default(),
        session,
        tracker: None,
        started: false,
        windows: Vec::new(),
        notes: Offer::NEW,
        friends: Offer::NEW,
        servers: Offer::NEW,
        all: false,
        friends_at: Scroll::default(),
        servers_at: Scroll::default(),
        panel: None,
    };
    chat.show();
    Ok(Box::new(chat))
}

impl Module for Chat {
    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) => match m.downcast::<Msg>().map(|m| *m) {
                Ok(Msg::State(state)) => {
                    self.state = *state;
                    self.show();
                    if let Some(panel) = &mut self.panel
                        && !panel.update(&self.state)
                    {
                        self.close();
                    }
                }
                Ok(Msg::Windows) => self.windows_changed(),
                Err(_) => {}
            },
            Event::Widget(id @ (NOTES | FRIENDS | SERVERS), input) => self.widget(id, input),
            Event::Surface(id, input) => {
                let Some(panel) = self.panel.as_mut().filter(|panel| panel.id() == id) else { return };
                match panel.input(input) {
                    After::Nothing => {}
                    After::Send(to, text) => self.session.say(&to, &text),
                    After::Close => self.close(),
                }
            }
            Event::System(System::DisplayChanged) => self.close(),
            Event::System(System::ConfigChanged) => self.want_friends(),
            _ => {}
        }
    }
}

impl Chat {
    fn widget(&mut self, id: &str, input: WidgetInput) {
        match input {
            WidgetInput::Shown { .. } => {
                self.seen(id, true);
                self.start();
                self.want_friends();
                self.show();
            }
            WidgetInput::Hidden => self.seen(id, false),
            WidgetInput::Input(Input::Click { id: at, button: Button::Left, .. }) => match id {
                NOTES => self.click_note(at),
                SERVERS => self.click_server(at),
                _ => self.click_friend(at),
            },
            WidgetInput::Input(Input::Wheel { delta, .. }) => {
                match id {
                    FRIENDS => self.friends_at.turn(delta),
                    // There can be hundreds of channels.
                    SERVERS => self.servers_at.turn(delta * 3.0),
                    _ => return,
                }
                self.show();
            }
            WidgetInput::Input(_) => {}
        }
    }

    fn seen(&mut self, id: &str, seen: bool) {
        match id {
            NOTES => self.notes.seen = seen,
            SERVERS => self.servers.seen = seen,
            _ => self.friends.seen = seen,
        }
    }

    /// Covered by a game they stay connected, but not once the widget is turned off.
    fn want_friends(&mut self) {
        let off = self.ctx.config().widgets.off.iter().any(|id| id == FRIENDS);
        self.session.friends(self.started && !off);
    }

    fn close(&mut self) {
        if self.panel.take().is_some() {
            self.session.chat(None);
        }
    }

    fn start(&mut self) {
        if std::mem::replace(&mut self.started, true) {
            return;
        }
        // Without it, Discord has to run before we do.
        self.tracker = Tracker::start(self.ctx.poster().callback(|()| Msg::Windows))
            .inspect_err(|e| log!("cannot follow the windows of Discord: {e}"))
            .ok();
        self.windows = self.discord_windows();
        self.session.connect();
    }

    fn windows_changed(&mut self) {
        let windows = self.discord_windows();
        let new = windows.iter().any(|window| !self.windows.contains(window));
        self.windows = windows;
        if new && matches!(self.state.link, Link::Off | Link::Failed(_)) {
            self.session.connect();
        }
    }

    fn discord_windows(&self) -> Vec<isize> {
        let windows = self.tracker.iter().flat_map(|tracker| tracker.windows());
        windows.filter(|window| cc_discord::is_discord(&window.exe)).map(|window| window.hwnd).collect()
    }

    fn click_note(&mut self, id: Id) {
        match id {
            CONNECT => self.session.sign_in(),
            notes::CLEAR => self.session.forget_all(),
            _ => {
                // What was on the screen, which is not always the newest state.
                let row = id.checked_sub(notes::NOTE).and_then(|row| self.notes.shown.as_ref()?.note(row as usize));
                let Some(note) = row else { return };
                self.session.open(&note.channel);
                self.session.forget(note);
                self.to_discord();
            }
        }
    }

    fn click_server(&mut self, id: Id) {
        match id {
            CONNECT => self.session.sign_in(),
            servers::BACK => {
                self.servers_at = Scroll::default();
                self.session.server(None);
            }
            _ => {
                let Some(view) = &self.servers.shown else { return };
                let Some(place) = view.place(id) else { return };
                if view.inside {
                    self.session.open(&place.id);
                    self.to_discord();
                } else {
                    self.session.server(Some(&place.id));
                    self.servers_at = Scroll::default();
                }
            }
        }
    }

    fn to_discord(&self) {
        if let Some(window) = self.windows.first() {
            cc_wins::activate(*window);
        }
    }

    fn click_friend(&mut self, id: Id) {
        match id {
            CONNECT => self.session.sign_in(),
            friends::OFFLINE => {
                self.all = !self.all;
                self.friends_at = Scroll::default();
                self.show();
            }
            _ => {
                let Some(friend) = self.friends.shown.as_ref().and_then(|view| view.friend(id)).cloned() else {
                    return;
                };
                self.session.chat(Some(&friend.id));
                match Panel::open(&self.ctx, friend) {
                    Ok(panel) => self.panel = panel,
                    Err(e) => {
                        log!("no conversation: {e}");
                        self.close();
                    }
                }
            }
        }
    }

    fn show(&mut self) {
        let view = servers::View::new(&self.state, self.servers_at.top);
        self.servers_at.top = view.top;
        if let Some(view) = self.servers.change(view) {
            self.ctx.show_widget(Widget {
                id: SERVERS,
                name: "Discord servers",
                about: "opens a channel in Discord",
                size: servers::SIZE,
                paint: Rc::new(move |c| servers::paint(&view, c)),
            });
        }
        let view = friends::View::new(&self.state, self.all, self.friends_at.top);
        self.friends_at.top = view.top;
        if let Some(view) = self.friends.change(view) {
            self.ctx.show_widget(Widget {
                id: FRIENDS,
                name: "Discord friends",
                about: "who is online, and messages to them",
                size: friends::SIZE,
                paint: Rc::new(move |c| friends::paint(&view, c)),
            });
        }
        if let Some(view) = self.notes.change(notes::View::new(&self.state)) {
            self.ctx.show_widget(Widget {
                id: NOTES,
                name: "Discord messages",
                about: "new messages and mentions",
                size: notes::SIZE,
                paint: Rc::new(move |c| notes::paint(&view, c)),
            });
        }
    }
}

/// What there is to say instead of the content, and the word on the button if a click helps.
#[derive(Clone, Debug, PartialEq)]
pub struct Hint {
    pub text: String,
    pub button: Option<&'static str>,
}

impl Hint {
    /// `None` while connected.
    pub fn new(link: &Link) -> Option<Hint> {
        let (text, button) = match link {
            Link::On => return None,
            Link::Off => ("Discord is not running".into(), None),
            Link::Connecting => ("Connecting…".into(), None),
            Link::LoggedOut => ("Waiting for you to sign in to Discord".into(), None),
            Link::SignedOut => ("Shows your friends and messages here".into(), Some("Connect")),
            Link::Asking => ("Click Authorize in Discord".into(), None),
            Link::Failed(why) => (why.clone(), Some("Try again")),
        };
        Some(Hint { text, button })
    }

    /// Alone in the middle of the widget.
    pub(crate) fn fill(&self, r: Rect, c: &Canvas) {
        const BUTTON: f32 = 32.0;
        const GAP: f32 = 12.0;
        let style = Style::new(12.5, theme::SUBTEXT0).center();
        let h = cc_core::paragraph_height(&self.text, r.w, &style, 3);
        let all = h + if self.button.is_some() { GAP + BUTTON } else { 0.0 };
        let mut r = r.center(r.w, all);
        c.paragraph(&self.text, r.take_top(h), style, 3);
        if let Some(button) = self.button {
            r.take_top(GAP);
            c.push(CONNECT, r.center(112.0, BUTTON), DISCORD, button, cc_core::Look::Primary);
        }
    }

    /// In one line, next to something else.
    pub(crate) fn paint(&self, mut r: Rect, c: &Canvas) {
        if let Some(button) = self.button {
            let side = r.take_right(104.0);
            c.push(CONNECT, side.center(104.0, 32.0), DISCORD, button, cc_core::Look::Primary);
            r.take_right(10.0);
        }
        let style = Style::new(12.5, theme::SUBTEXT0);
        let h = cc_core::paragraph_height(&self.text, r.w, &style, 2);
        c.paragraph(&self.text, Rect { y: r.y + ((r.h - h) / 2.0).max(0.0).round(), h, ..r }, style, 2);
    }
}

pub(crate) fn head(title: &str, r: &mut Rect, c: &Canvas) {
    c.glyph(DISCORD, r.take_left(22.0), 18.0, BLURPLE);
    r.take_left(8.0);
    c.text(title, *r, Style::new(14.0, theme::TEXT).bold());
}

/// Which rows of a list are on the screen, if not all are.
pub(crate) fn part(top: usize, most: usize, all: usize) -> Option<String> {
    (all > most).then(|| format!("{}–{} of {all}", top + 1, top + most))
}

/// Why there is nothing else to see.
pub(crate) fn nothing(text: &str, r: Rect, c: &Canvas) {
    let style = Style::new(12.5, theme::SUBTEXT0).center();
    let h = cc_core::paragraph_height(text, r.w, &style, 3);
    c.paragraph(text, r.center(r.w, h), style, 3);
}

/// The first letter of a name, as pictures of people would have to come from a server.
pub(crate) fn initial(name: &str, r: Rect, c: &Canvas) {
    c.fill(r, r.w / 2.0, theme::SURFACE1);
    let first: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
    c.text(&first, r, Style::new((r.w * 0.5).round(), theme::SUBTEXT1).bold().center());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_widget_nobody_sees_is_not_drawn_again() {
        let mut offer = Offer::NEW;
        assert_eq!(offer.change(1), Some(1));
        assert_eq!(offer.change(2), None);
        offer.seen = true;
        assert_eq!(offer.change(2), Some(2));
        assert_eq!(offer.change(2), None);
    }

    #[test]
    fn small_turns_of_the_wheel_add_up() {
        let mut scroll = Scroll::default();
        scroll.turn(-0.5);
        assert_eq!(scroll.top, 0);
        scroll.turn(-0.5);
        assert_eq!(scroll.top, 1);
        scroll.turn(5.0);
        assert_eq!(scroll.top, 0);
    }

    #[test]
    fn a_button_only_where_a_click_helps() {
        let button = |link| Hint::new(&link).map(|hint| hint.button.is_some());
        assert_eq!(button(Link::On), None);
        assert_eq!(button(Link::Off), Some(false));
        assert_eq!(button(Link::Asking), Some(false));
        assert_eq!(button(Link::LoggedOut), Some(false));
        assert_eq!(button(Link::SignedOut), Some(true));
        assert_eq!(button(Link::Failed("no".into())), Some(true));
    }
}
