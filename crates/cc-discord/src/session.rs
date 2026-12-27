//! Keeps the connection to Discord on a thread of its own, which sleeps until Discord or the user wants something.
//!
//! Discord does not tell when it starts. Whoever holds the session calls [`Session::connect`] when it may have.

use crate::friends::{Friends, Helper, Social};
use crate::model::{Call, State};
use crate::signal::{Signals, wait};
use crate::{Discord, Error, Proof, Result, Token, exchange, store};
use cc_base::{Callback, log, no_panic};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Globalization::{GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::core::{PCWSTR, w};

const SOON: Duration = Duration::from_secs(10);
/// For the user to find the question in Discord and answer it.
const TO_ALLOW: Duration = Duration::from_secs(180);
/// Discord's window comes before it answers other programs.
const TRIES: u32 = 8;
const BETWEEN: Duration = Duration::from_secs(3);
/// A connection that breaks sooner is not made again by itself.
const STABLE: Duration = Duration::from_secs(30);

const SCOPES: [&str; 7] = [
    "identify",
    "rpc",
    "rpc.voice.read",
    "rpc.voice.write",
    "rpc.notifications.read",
    // Friends and messages to them, in Discord's library.
    "openid",
    SOCIAL,
];
const SOCIAL: &str = "sdk.social_layer";
const ALWAYS: [&str; 3] = ["NOTIFICATION_CREATE", "VOICE_CHANNEL_SELECT", "VOICE_SETTINGS_UPDATE"];
const IN_A_CALL: [&str; 5] =
    ["VOICE_STATE_CREATE", "VOICE_STATE_UPDATE", "VOICE_STATE_DELETE", "SPEAKING_START", "SPEAKING_STOP"];

/// Nobody is signed in to Discord, or the one who was has just signed out.
const LOGGED_OUT: i64 = 1000;
/// How often to look whether somebody signed in, and for how long. Discord does not tell, and shows no new window.
const LOOK: Duration = Duration::from_secs(5);
const PATIENCE: Duration = Duration::from_secs(600);

/// `INVALID_TOKEN`: it has ended, or the user took the permission back in Discord.
const INVALID_TOKEN: i64 = 4009;

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// Discord is not running.
    Off,
    Connecting,
    /// Discord runs, but nobody is signed in to it. We connect by ourselves once somebody is.
    LoggedOut,
    /// The user has to click something first: [`Session::sign_in`].
    SignedOut,
    /// Discord shows its question.
    Asking,
    On,
    Failed(String),
}

enum Wish {
    Connect,
    SignIn,
    Mute(bool),
    Deaf(bool),
    Leave,
    Open(String),
    /// Forgets the message at this place, if it still is this one.
    Forget(crate::Note),
    ForgetAll,
    /// Whether anybody wants to see them.
    Friends(bool),
    Chat(Option<String>),
    Say {
        to: String,
        text: String,
    },
    /// What the helper with this number says. `None` is its end.
    Helper(u32, Option<Value>),
}

/// Dropping it ends the connection, without waiting for that.
pub struct Session {
    wishes: Sender<Wish>,
    signals: Signals,
}

impl Session {
    /// Does nothing until told to. `on_change` gets the whole state each time. `helper` is the program to start with
    /// [`crate::HELPER`] for the friends.
    pub fn start(client_id: &'static str, helper: PathBuf, on_change: Callback<State>) -> std::io::Result<Session> {
        let signals = Signals::new()?;
        let (wishes, inbox) = channel();
        let mut worker = Worker {
            client_id,
            on_change,
            signals: signals.clone(),
            wishes: wishes.clone(),
            inbox,
            state: State::default(),
            program: helper,
            wanted: false,
            helper: None,
            number: 0,
            social: Social::new(clock_of),
            place: String::new(),
            ask_again: false,
        };
        std::thread::Builder::new().name("discord".into()).spawn(move || {
            if !no_panic(false, || {
                worker.run();
                true
            }) {
                worker.link(Link::Failed("Something went wrong here. The log says more".into()));
            }
        })?;
        Ok(Session { wishes, signals })
    }

    /// Connects if Discord runs and has allowed it before. Never asks the user or a server.
    pub fn connect(&self) {
        self.wish(Wish::Connect);
    }

    /// Discord may ask the user for permission.
    pub fn sign_in(&self) {
        self.wish(Wish::SignIn);
    }

    pub fn mute(&self, on: bool) {
        self.wish(Wish::Mute(on));
    }

    pub fn deafen(&self, on: bool) {
        self.wish(Wish::Deaf(on));
    }

    pub fn leave(&self) {
        self.wish(Wish::Leave);
    }

    /// Shows a text channel in Discord.
    pub fn open(&self, channel: &str) {
        self.wish(Wish::Open(channel.to_owned()));
    }

    pub fn forget(&self, note: &crate::Note) {
        self.wish(Wish::Forget(note.clone()));
    }

    pub fn forget_all(&self) {
        self.wish(Wish::ForgetAll);
    }

    /// Friends cost a process of their own, so only while somebody wants to see them.
    pub fn friends(&self, wanted: bool) {
        self.wish(Wish::Friends(wanted));
    }

    /// Opens the conversation with this friend, or closes the one that is open.
    pub fn chat(&self, with: Option<&str>) {
        self.wish(Wish::Chat(with.map(str::to_owned)));
    }

    /// Sends a message as the user. **Only because the user pressed a key for it.**
    pub fn say(&self, to: &str, text: &str) {
        self.wish(Wish::Say { to: to.to_owned(), text: text.to_owned() });
    }

    fn wish(&self, wish: Wish) {
        if self.wishes.send(wish).is_ok() {
            self.signals.wake.set();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.signals.stop.set();
    }
}

struct Worker {
    client_id: &'static str,
    on_change: Callback<State>,
    signals: Signals,
    /// For the helper's news.
    wishes: Sender<Wish>,
    inbox: Receiver<Wish>,
    state: State,
    program: PathBuf,
    wanted: bool,
    helper: Option<Helper>,
    /// Counts helpers, so that late news is recognised.
    number: u32,
    social: Social,
    /// Where the sign-in of the account that Discord is signed in to is kept. Everything above is about that account.
    place: String,
    /// The user wants to allow more than the sign-in has.
    ask_again: bool,
}

impl Worker {
    fn run(&mut self) {
        while let Ok(Some(mut asks)) = self.pause(None) {
            // Asking for more than there is already.
            let mut more = false;
            // Until when to look for somebody who signs in.
            let mut patience = None;
            loop {
                let since = Instant::now();
                let end = self.connection(asks);
                if self.state.link == Link::On && since.elapsed() > STABLE {
                    patience = None;
                }
                let waits = self.state.link == Link::LoggedOut;
                match end {
                    // While somebody signs in, it may also not answer.
                    Err(error @ (Error::Refused(LOGGED_OUT, _) | Error::Closed(_) | Error::TimedOut))
                        if waits || matches!(error, Error::Refused(..)) =>
                    {
                        if !waits {
                            log!("nobody is signed in to Discord");
                            self.lost(Link::LoggedOut);
                        }
                        let until = *patience.get_or_insert_with(|| Instant::now() + PATIENCE);
                        match self.look_later(until) {
                            Err(_) => return,
                            Ok(None) => break,
                            Ok(Some(clicked)) => (asks, more) = (clicked, false),
                        }
                    }
                    Err(Error::Closed(why)) if self.state.link == Link::On && since.elapsed() > STABLE => {
                        log!("the connection to Discord ended: {why}");
                        // Discord was closed, or started again.
                        self.lost(Link::Off);
                        asks = false;
                    }
                    Err(Error::Stopped) => return,
                    Err(Error::NotRunning) => break self.lost(Link::Off),
                    // The user said no to that. What was allowed before still is.
                    Err(Error::Refused(..) | Error::TimedOut) if more => (asks, more) = (false, false),
                    Err(error) => {
                        log!("no connection to Discord: {error}");
                        break self.lost(Link::Failed(error.to_string()));
                    }
                    Ok(()) if std::mem::take(&mut self.ask_again) => (asks, more) = (true, true),
                    Ok(()) => break self.lost(Link::SignedOut),
                }
            }
        }
    }

    /// Does what needs no Discord until somebody wants a connection: `Some(true)` if it may ask the user. `None` when
    /// the time is up.
    fn pause(&mut self, until: Option<Instant>) -> Result<Option<bool>> {
        loop {
            if self.signals.stopped() {
                return Err(Error::Stopped);
            }
            while let Ok(wish) = self.inbox.try_recv() {
                match wish {
                    Wish::Connect => return Ok(Some(false)),
                    Wish::SignIn => return Ok(Some(true)),
                    // Left over from a connection that is gone.
                    other => self.aside(&other),
                }
            }
            if wait(&[self.signals.stop.handle(), self.signals.wake.handle()], until).is_none() {
                return Ok(None);
            }
        }
    }

    /// Waits before the next look for somebody who signed in: `Some(true)` if it may ask the user. `None` if it took
    /// too long.
    fn look_later(&mut self, until: Instant) -> Result<Option<bool>> {
        if Instant::now() >= until {
            self.lost(Link::Failed("Sign in to Discord, then try again".into()));
            return Ok(None);
        }
        Ok(Some(self.pause(Some(Instant::now() + LOOK))?.unwrap_or(false)))
    }

    /// From the first word to the last. `Ok` if the user has to sign in first.
    fn connection(&mut self, asks: bool) -> Result<()> {
        if self.state.link != Link::LoggedOut {
            self.link(Link::Connecting);
        }
        let mut discord = self.find()?;
        let Some(user) = discord.user() else { return Err(Error::Refused(LOGGED_OUT, "no account".into())) };
        self.belong_to(store::place(user));
        self.link(Link::Connecting);
        let Some(token) = self.enter(&mut discord, asks)? else { return Ok(()) };
        for event in ALWAYS {
            discord.subscribe(event, json!({}))?;
        }
        let settings = discord.call("GET_VOICE_SETTINGS", json!({}), SOON)?;
        self.state.settings(&settings);
        self.look_at_call(&mut discord)?;
        self.state.link = Link::On;
        self.befriend(&token);
        self.stay(&mut discord, token)
    }

    /// Another account has other friends and messages.
    fn belong_to(&mut self, place: String) {
        if place != self.place {
            self.social = Social::new(clock_of);
            self.state.notes.clear();
            self.place = place;
        }
    }

    fn find(&self) -> Result<Discord> {
        let mut tries = 0;
        loop {
            match Discord::connect_with(self.client_id, self.signals.clone()) {
                Err(Error::NotRunning | Error::Closed(_) | Error::TimedOut) if tries < TRIES => tries += 1,
                other => return other,
            }
            if wait(&[self.signals.stop.handle()], Some(Instant::now() + BETWEEN)).is_some() {
                return Err(Error::Stopped);
            }
        }
    }

    /// Signs in with what is kept, or by asking if `asks`.
    fn enter(&self, discord: &mut Discord, asks: bool) -> Result<Option<Token>> {
        let mut kept = store::read(&self.place);
        if let Some(old) = kept.take_if(|token| token.is_over())
            && asks
        {
            kept = self.renewed(&old)?;
        }
        // It works for the rest, so it stays until there is a better one.
        if asks {
            kept = kept.filter(|token| token.allows(SOCIAL));
        }
        if let Some(token) = kept {
            match authenticate(discord, &token) {
                Ok(()) => return Ok(Some(token)),
                Err(Error::Refused(INVALID_TOKEN, _)) => store::delete(&self.place),
                Err(error) => return Err(error),
            }
        }
        if !asks {
            return Ok(None);
        }
        self.tell(&State { link: Link::Asking, ..self.state.clone() });
        let proof = Proof::new()?;
        let question = json!({
            "client_id": self.client_id,
            "scopes": SCOPES,
            "code_challenge": proof.challenge()?,
            "code_challenge_method": "S256",
        });
        let answer = discord.call("AUTHORIZE", question, TO_ALLOW)?;
        let code = answer["code"].as_str().ok_or(Error::Garbled("no code"))?;
        let token = exchange(self.client_id, code, &proof)?;
        store::write(&self.place, &token);
        authenticate(discord, &token)?;
        Ok(Some(token))
    }

    /// `None` if Discord's server does not accept it any more.
    fn renewed(&self, old: &Token) -> Result<Option<Token>> {
        match old.renew(self.client_id) {
            Ok(token) => {
                store::write(&self.place, &token);
                Ok(Some(token))
            }
            Err(Error::Refused(400 | 401, _)) => {
                store::delete(&self.place);
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn stay(&mut self, discord: &mut Discord, mut token: Token) -> Result<()> {
        loop {
            while let Ok(wish) = self.inbox.try_recv() {
                let clicked = matches!(
                    wish,
                    Wish::Mute(_)
                        | Wish::Deaf(_)
                        | Wish::Leave
                        | Wish::Open(_)
                        | Wish::Chat(Some(_))
                        | Wish::Say { .. }
                );
                match wish {
                    Wish::SignIn if !token.allows(SOCIAL) => {
                        self.ask_again = true;
                        return Ok(());
                    }
                    Wish::SignIn => {
                        self.helper = None;
                        self.befriend(&token);
                    }
                    Wish::Friends(wanted) => {
                        self.wanted = wanted;
                        self.befriend(&token);
                    }
                    wish => self.grant(discord, wish)?,
                }
                // The program asks servers only after a click. Somebody who uses the widget never has to sign in again.
                if clicked && token.is_half_over() {
                    match self.renewed(&token) {
                        Ok(Some(new)) => {
                            token = new;
                            self.tell_helper(json!({ "token": token.secret() }));
                        }
                        Ok(None) => return Ok(()),
                        Err(error) => log!("the sign-in to Discord is not renewed: {error}"),
                    }
                }
            }
            let Some(event) = discord.wait(None)? else { continue };
            if event.name == "VOICE_CHANNEL_SELECT" {
                self.look_at_call(discord)?;
                self.tell(&self.state);
            } else if self.state.apply(&event, clock) {
                self.tell(&self.state);
            }
        }
    }

    fn grant(&mut self, discord: &mut Discord, wish: Wish) -> Result<()> {
        let answer = match &wish {
            Wish::Mute(on) => discord.call("SET_VOICE_SETTINGS", json!({ "mute": on }), SOON),
            Wish::Deaf(on) => discord.call("SET_VOICE_SETTINGS", json!({ "deaf": on }), SOON),
            Wish::Leave => discord.call("SELECT_VOICE_CHANNEL", json!({ "channel_id": null }), SOON),
            Wish::Open(channel) => discord.call("SELECT_TEXT_CHANNEL", json!({ "channel_id": channel }), SOON),
            other => {
                self.aside(other);
                return Ok(());
            }
        };
        let error = match answer {
            Ok(settings) => {
                if let Wish::Mute(_) | Wish::Deaf(_) = wish {
                    self.state.settings(&settings);
                }
                None
            }
            Err(error @ (Error::Refused(..) | Error::TimedOut)) => {
                log!("a click did nothing: {error}");
                Some(error.to_string())
            }
            Err(error) => return Err(error),
        };
        self.state.error = error;
        self.tell(&self.state);
        Ok(())
    }

    /// Finds out which call it is now, and listens to that one. Told twice does no harm: what came in between and is
    /// in the answer already changes nothing.
    fn look_at_call(&mut self, discord: &mut Discord) -> Result<()> {
        let call = Call::read(&discord.call("GET_SELECTED_VOICE_CHANNEL", json!({}), SOON)?);
        let channel = call.as_ref().map(|call| call.channel.clone());
        let before = self.state.call.as_ref().map(|call| call.channel.clone());
        if channel == before {
            return Ok(());
        }
        self.state.call = call;
        if let Some(before) = before {
            for event in IN_A_CALL {
                unless_gone(discord.unsubscribe(event, json!({ "channel_id": before })))?;
            }
        }
        if let Some(channel) = channel {
            for event in IN_A_CALL {
                unless_gone(discord.subscribe(event, json!({ "channel_id": channel })))?;
            }
            // Again, for who came before we listened.
            let call = Call::read(&discord.call("GET_SELECTED_VOICE_CHANNEL", json!({}), SOON)?);
            if call.as_ref().is_some_and(|call| call.channel == channel) {
                self.state.call = call;
            }
        }
        Ok(())
    }

    /// Starts the helper if somebody wants to see friends, and ends it if nobody does.
    fn befriend(&mut self, token: &Token) {
        if !self.wanted {
            self.helper = None;
            self.social.lost(Friends::Off);
        } else if !token.allows(SOCIAL) {
            self.social.lost(Friends::NotAllowed);
        } else if self.helper.is_none() {
            self.number = self.number.wrapping_add(1);
            let (number, wishes, wake) = (self.number, self.wishes.clone(), self.signals.wake.clone());
            let hear = move |news| {
                if wishes.send(Wish::Helper(number, news)).is_ok() {
                    wake.set();
                }
            };
            match Helper::start(&self.program, hear) {
                Ok(helper) => {
                    self.helper = Some(helper);
                    self.social.lost(Friends::Connecting);
                    self.tell_helper(json!({ "token": token.secret() }));
                }
                Err(error) => {
                    log!("no helper for the friends: {error}");
                    self.social.lost(Friends::Failed("The friends could not be loaded".into()));
                }
            }
        }
        self.tell(&self.state);
    }

    /// If it is gone, its end is news of its own.
    fn tell_helper(&mut self, order: Value) {
        if let Some(helper) = &mut self.helper {
            let _ = helper.tell(order);
        }
    }

    fn hear(&mut self, number: u32, news: &Option<Value>) -> bool {
        if number != self.number || self.helper.is_none() {
            return false;
        }
        let Some(news) = news else {
            self.helper = None;
            // It may have said why.
            if !matches!(self.social.link, Friends::Failed(_)) {
                self.social.lost(Friends::Failed("The connection for friends ended".into()));
            }
            log!("the helper for friends ended");
            return true;
        };
        let changed = self.social.apply(news);
        for order in std::mem::take(&mut self.social.orders) {
            self.tell_helper(order);
        }
        if let (true, Friends::Failed(why)) = (changed, &self.social.link) {
            log!("no friends: {why}");
        }
        changed
    }

    /// Everything that needs no answer from the Discord on this PC.
    fn aside(&mut self, wish: &Wish) {
        match wish {
            Wish::Friends(wanted) => {
                self.wanted = *wanted;
                return;
            }
            Wish::Helper(number, news) => {
                if !self.hear(*number, news) {
                    return;
                }
            }
            Wish::Chat(with) => {
                if self.social.open(with.clone())
                    && let Some(with) = with
                {
                    self.tell_helper(json!({ "read": with }));
                }
                self.tell_helper(json!({ "showing": with.is_some() }));
            }
            Wish::Say { to, text } => {
                if self.helper.is_some() && self.social.say(to, text) {
                    self.tell_helper(json!({ "send": to, "text": text }));
                }
            }
            Wish::Forget(note) => {
                if let Some(at) = self.state.notes.iter().position(|known| known == note) {
                    self.state.notes.remove(at);
                }
            }
            Wish::ForgetAll => self.state.notes.clear(),
            _ => return,
        }
        self.tell(&self.state);
    }

    /// The messages stay: they are still unread.
    fn lost(&mut self, link: Link) {
        self.helper = None;
        self.social.lost(Friends::Off);
        self.state = State { link, notes: std::mem::take(&mut self.state.notes), ..State::default() };
        self.tell(&self.state);
    }

    fn link(&mut self, link: Link) {
        self.state.link = link;
        self.tell(&self.state);
    }

    fn tell(&self, state: &State) {
        if !self.signals.stopped() {
            let (friends, chat) = (self.social.friends(), self.social.chat());
            (self.on_change)(State { friends, chat, ..state.clone() });
        }
    }
}

/// A channel can be deleted, or left again, while we ask about it. The next `VOICE_CHANNEL_SELECT` puts it right.
fn unless_gone(answer: Result<()>) -> Result<()> {
    match answer {
        Err(Error::Refused(..)) => Ok(()),
        other => other,
    }
}

fn authenticate(discord: &mut Discord, token: &Token) -> Result<()> {
    discord.call("AUTHENTICATE", json!({ "access_token": token.secret() }), SOON).map(|_: Value| ())
}

/// The time now, as the user wants times written.
fn clock() -> String {
    time_text(None)
}

/// The same for milliseconds since 1970, with the day in front if it is not today.
fn clock_of(at: u64) -> String {
    /// From 1601, where Windows starts, to 1970, in units of 100 ns.
    const TO_1970: u64 = 116_444_736_000_000_000;
    let ticks = at.saturating_mul(10_000).saturating_add(TO_1970);
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut world, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    let converted = unsafe {
        FileTimeToSystemTime(&file, &mut world).and_then(|()| SystemTimeToTzSpecificLocalTime(None, &world, &mut local))
    };
    if converted.is_err() {
        return String::new();
    }
    let today = unsafe { GetLocalTime() };
    let time = time_text(Some(&local));
    if (local.wYear, local.wMonth, local.wDay) == (today.wYear, today.wMonth, today.wDay) {
        return time;
    }
    let mut day = [0u16; 32];
    unsafe { GetDateFormatEx(PCWSTR::null(), Default::default(), Some(&local), w!("ddd"), Some(&mut day), None) };
    format!("{} {time}", cc_base::from_wide(&day))
}

fn time_text(time: Option<*const SYSTEMTIME>) -> String {
    let mut text = [0u16; 32];
    unsafe { GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, time, None, Some(&mut text)) };
    cc_base::from_wide(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_has_hours_and_minutes() {
        let text = clock();
        assert!(text.chars().filter(char::is_ascii_digit).count() >= 3, "{text}");
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as u64;
        assert!([text, clock()].contains(&clock_of(now)));
        assert!(clock_of(now - 40 * 3_600_000).chars().count() > clock_of(now).chars().count());
        assert_eq!(clock_of(u64::MAX), "");
    }
}
