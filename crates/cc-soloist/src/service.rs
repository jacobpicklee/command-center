//! Puts it all together on one thread. It sleeps until a message comes or a deadline it has set itself.

use crate::cover::{self, Covers, Load};
use crate::queue_jump::{Progress, QueueJump};
use crate::session::{End, Report, Session};
use crate::socket::Writer;
use crate::{Command, Link, Playback, Settings, State, Status, log, now_ms, protocol, start};
use cc_base::{Callback, Image, no_panic};
use serde_json::Value;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

const LONGEST_RETRY: Duration = Duration::from_secs(60);
/// The volume changes many times while somebody drags it. The file only gets the result.
const SAVE_AFTER: Duration = Duration::from_secs(1);
/// Soloist answers our first questions at once. This is only for one that does not.
const FIRST_ANSWER: Duration = Duration::from_secs(1);
const RESUME_WITHIN: Duration = Duration::from_secs(15);

pub enum Message {
    Command(Command),
    OutputChanged,
    Retry,
    Session(u64, Report),
    Cover(Option<Image>),
    Stop,
}

pub type StartArguments = dyn Fn(&Settings, Option<u8>) -> Vec<OsString> + Send + Sync;

/// What the tests replace.
pub struct Parts {
    pub arguments: Arc<StartArguments>,
    pub cover: Arc<Load>,
    /// Before the first new attempt. It doubles while nothing works.
    pub retry: Duration,
}

impl Default for Parts {
    fn default() -> Parts {
        Parts { arguments: Arc::new(start::arguments), cover: Arc::new(cover::load), retry: Duration::from_secs(10) }
    }
}

pub fn run(settings: Settings, parts: Parts, on_change: Callback<State>, tx: Sender<Message>, rx: Receiver<Message>) {
    let mut service = Service::new(settings, parts, on_change, tx);
    service.publish();
    service.connect();
    loop {
        let first = match service.deadline() {
            Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())).ok(),
            None => match rx.recv() {
                Ok(message) => Some(message),
                Err(_) => break,
            },
        };
        // What has piled up meanwhile becomes one change.
        let mut waiting: VecDeque<Message> = first.into_iter().chain(rx.try_iter().take(63)).collect();
        if waiting.iter().any(|m| matches!(m, Message::Stop)) {
            break;
        }
        keep_newest_volume(&mut waiting);
        for message in waiting {
            service.take(message);
        }
        service.check_deadlines(Instant::now());
        service.publish();
    }
    service.save_volume();
}

/// While somebody drags the slider, only where it is now counts.
fn keep_newest_volume(waiting: &mut VecDeque<Message>) {
    let is_volume = |m: &Message| matches!(m, Message::Command(Command::Volume(_)));
    let mut older = waiting.iter().filter(|m| is_volume(m)).count().saturating_sub(1);
    waiting.retain(|m| {
        let drop = older > 0 && is_volume(m);
        older -= usize::from(drop);
        !drop
    });
}

struct Service {
    settings: Settings,
    parts: Parts,
    on_change: Callback<State>,
    tx: Sender<Message>,

    state: State,
    published: Option<State>,
    /// What this connection has said so far.
    playback: Playback,
    /// `playback` is worth showing. Right after connecting it only says who is signed in.
    complete: bool,
    covers: Covers,

    session: Option<Session>,
    /// Tells reports of this session from late ones of the last.
    number: u64,
    /// There while connected.
    writer: Option<Writer>,
    owned: bool,
    /// The output changed while Soloist was starting, so it may have opened the old one.
    start_again: bool,
    retry: Duration,

    /// `get_state` is on its way.
    asked: bool,
    /// `get_queue` is on its way.
    asked_queue: bool,
    /// A command is on its way, and Soloist has not answered yet.
    trying: bool,
    jump: Option<QueueJump>,
    resume: Option<Resume>,
    volume: Option<u8>,

    retry_at: Option<Instant>,
    complete_at: Option<Instant>,
    save_at: Option<Instant>,
}

impl Service {
    fn new(settings: Settings, parts: Parts, on_change: Callback<State>, tx: Sender<Message>) -> Service {
        let to_us = tx.clone();
        let done = Arc::new(move |image| drop(to_us.send(Message::Cover(image))));
        Service {
            covers: Covers::new(parts.cover.clone(), done),
            volume: load_volume(&settings),
            retry: parts.retry,
            settings,
            parts,
            on_change,
            tx,
            state: State::default(),
            published: None,
            playback: Playback::default(),
            complete: false,
            session: None,
            number: 0,
            writer: None,
            owned: false,
            start_again: false,
            asked: false,
            asked_queue: false,
            trying: false,
            jump: None,
            resume: None,
            retry_at: None,
            complete_at: None,
            save_at: None,
        }
    }

    /// Reports the state if it is another one.
    fn publish(&mut self) {
        if self.writer.is_some() {
            if !self.complete {
                return; // an empty player would only flash up
            }
            self.state.link = Link::On;
            if self.state.playback != self.playback {
                self.state.playback = self.playback.clone();
            }
        }
        if self.covers.want(self.state.playback.track.cover_url.as_deref()) {
            self.state.cover = None;
        }
        self.state.jumping = self.jump.is_some();
        if self.published.as_ref() != Some(&self.state) {
            self.published = Some(self.state.clone());
            no_panic((), || (self.on_change)(self.state.clone()));
        }
    }

    fn deadline(&self) -> Option<Instant> {
        let jump = self.jump.as_ref().map(|jump| jump.deadline);
        [self.retry_at, self.complete_at, self.save_at, jump].into_iter().flatten().min()
    }

    fn check_deadlines(&mut self, now: Instant) {
        let passed = |at: Option<Instant>| at.is_some_and(|at| at <= now);
        if passed(self.retry_at) {
            self.connect();
        }
        if passed(self.complete_at) {
            self.now_complete();
        }
        if passed(self.save_at) {
            self.save_volume();
        }
        if passed(self.jump.as_ref().map(|jump| jump.deadline)) {
            self.fail("Soloist did not confirm the skip. Queue selection stopped.".into());
        }
    }

    /// Ends the session there is, along with a Soloist we started, and begins another one.
    fn connect(&mut self) {
        self.disconnected();
        self.session = None; // before the new one, which would find the old Soloist otherwise
        self.owned = false;
        self.start_again = false;
        self.retry_at = None;
        self.number += 1;
        let (arguments, volume) = (self.parts.arguments.clone(), self.volume);
        let (tx, number) = (self.tx.clone(), self.number);
        let session = Session::start(
            self.settings.clone(),
            Box::new(move |settings| arguments(settings, volume)),
            self.parts.retry,
            move |report| drop(tx.send(Message::Session(number, report))),
        );
        match session {
            Ok(session) => self.session = Some(session),
            Err(e) => {
                log!("no thread for the connection: {e}");
                self.ended(End::Failed("Windows has nothing left for a connection to Soloist.".into()));
            }
        }
    }

    fn disconnected(&mut self) {
        self.writer = None;
        self.jump = None;
        self.asked = false;
        self.asked_queue = false;
        self.trying = false;
        self.complete = false;
        self.complete_at = None;
    }

    fn ended(&mut self, end: End) {
        self.disconnected();
        self.session = None;
        self.owned = false;
        match end {
            // Nothing looks again by itself: whoever does not use Spotify must not pay for it.
            End::Missing => self.state.link = Link::Missing,
            End::Failed(why) => {
                self.state.link = Link::Failed(why);
                self.retry_at = Some(Instant::now() + self.retry);
                self.retry = (self.retry * 2).min(LONGEST_RETRY);
            }
            End::Gone => self.connect(),
        }
    }

    fn take(&mut self, message: Message) {
        match message {
            Message::Command(command) => self.command(command),
            Message::OutputChanged => self.output_changed(),
            Message::Retry => match &self.session {
                Some(session) if self.writer.is_none() => session.try_now(),
                Some(_) => {}
                None => {
                    self.retry = self.parts.retry;
                    self.state.link = Link::Starting;
                    self.connect();
                }
            },
            Message::Session(number, report) if number == self.number => self.report(report),
            Message::Session(..) | Message::Stop => {}
            Message::Cover(image) => {
                if let Some(image) = self.covers.loaded(image) {
                    self.state.cover = Some(image);
                }
            }
        }
    }

    fn report(&mut self, report: Report) {
        match report {
            Report::Connected { writer, owned } => {
                self.disconnected();
                self.writer = Some(writer);
                self.owned = owned;
                self.playback = Playback::default();
                self.state.error = None;
                self.retry = self.parts.retry;
                self.complete_at = Some(Instant::now() + FIRST_ANSWER);
                if std::mem::take(&mut self.start_again) && owned {
                    self.connect();
                }
            }
            Report::Heard(event) => self.heard(&event),
            Report::Ping(payload) => {
                if self.writer.as_mut().is_some_and(|w| w.pong(&payload).is_err()) {
                    self.hang_up();
                }
            }
            Report::Dropped(why) => {
                self.disconnected();
                self.state.link = Link::Failed(why);
            }
            Report::Ended(end) => self.ended(end),
        }
    }

    fn heard(&mut self, event: &Value) {
        let kind = event["type"].as_str().unwrap_or_default();
        if kind == "error" {
            let unpaired = event["message"].as_str().unwrap_or_default().contains("authentication");
            self.fail(if unpaired {
                "Soloist needs to be paired with Spotify.".into()
            } else {
                "Soloist could not complete the command.".into()
            });
            self.now_complete();
            return;
        }
        let was_logged_in = self.playback.logged_in;
        let old_queue = (kind == "queue_changed" && !self.asked_queue).then(|| self.playback.queue.clone());
        let changed = protocol::apply(&mut self.playback, event);
        let logged_in = self.playback.logged_in;
        if kind != "auth_state" || !logged_in {
            self.now_complete();
        }
        if self.trying && (changed || kind == "command_result") {
            self.trying = false;
            self.state.error = None;
        }
        if kind == "playback_state" || !logged_in {
            self.asked = false;
        }
        if logged_in && !was_logged_in {
            self.ask_everything();
        } else if logged_in && !self.asked && (kind == "context_changed" || changed && changes_what_is_allowed(kind)) {
            // Single changes do not say what is allowed now.
            self.asked = true;
            self.send(&[protocol::get_state()]);
        }
        if kind == "queue_changed" {
            self.asked_queue = false;
        }
        if let Some(old) = old_queue
            && event["upcoming"].as_array().is_some_and(|all| all.len() == protocol::BEGINNING)
        {
            protocol::keep_rest(&mut self.playback.queue, old);
            // A jump waits for news of the queue, and asks at its end.
            if self.jump.is_none() {
                self.asked_queue = true;
                self.send(&[protocol::get_queue()]);
            }
        }
        if let Some(jump) = &mut self.jump {
            match jump.observe(event, &self.playback, Instant::now()) {
                Ok(Progress::Waiting) => {}
                Ok(Progress::Next) => self.send_command(&Command::Next),
                Ok(Progress::Done) => {
                    self.jump = None;
                    self.ask_everything();
                }
                Err(why) => self.fail(why),
            }
        }
        self.remember_volume();
        self.go_on();
    }

    fn now_complete(&mut self) {
        self.complete = true;
        self.complete_at = None;
    }

    fn ask_everything(&mut self) {
        self.asked = true;
        self.asked_queue = true;
        self.send(&[protocol::get_state(), protocol::get_queue()]);
    }

    fn command(&mut self, command: Command) {
        if self.writer.is_none() {
            return self.fail("Controls are unavailable while Soloist is disconnected.".into());
        }
        if !self.playback.logged_in {
            return self.fail("Pair Soloist with Spotify before using playback controls.".into());
        }
        if let Command::SkipTo { index, id } = &command {
            if self.jump.is_some() {
                return;
            }
            match QueueJump::new(&self.playback, *index, id, Instant::now()) {
                Ok(jump) => self.jump = Some(jump),
                Err(why) => return self.fail(why),
            }
        } else if !matches!(command, Command::Volume(_)) {
            self.jump = None;
        }
        self.send_command(&command);
    }

    fn send_command(&mut self, command: &Command) {
        match protocol::messages(command) {
            Ok(messages) => {
                self.trying = true;
                self.send(&messages);
            }
            Err(why) => self.state.error = Some(why),
        }
    }

    fn send(&mut self, messages: &[Value]) {
        let Some(writer) = &mut self.writer else { return };
        if messages.iter().any(|m| writer.text(&m.to_string()).is_err()) {
            self.fail("The Soloist connection closed. The command was not retried.".into());
            self.hang_up();
        }
    }

    /// The session notices and connects again.
    fn hang_up(&self) {
        if let Some(session) = &self.session {
            session.hang_up();
        }
    }

    fn fail(&mut self, why: String) {
        self.jump = None;
        self.trying = false;
        self.state.error = Some(why);
    }

    fn output_changed(&mut self) {
        if !self.owned {
            self.start_again = self.session.is_some() && self.writer.is_none();
            return;
        }
        // If it changes again before the music is back, the first place is the right one.
        self.resume = self.resume.take().or_else(|| Resume::from(&self.playback, now_ms(), Instant::now()));
        self.state.link = Link::Starting;
        self.connect();
    }

    /// Continues the music once the new Soloist knows its track.
    fn go_on(&mut self) {
        let playback = &self.playback;
        let now = Instant::now();
        if let Some(resume) = self.resume.take_if(|r| r.until <= now || r.ready(playback))
            && resume.until > now
        {
            resume.commands(playback).iter().for_each(|command| self.send_command(command));
        }
    }

    fn remember_volume(&mut self) {
        let playback = &self.playback;
        // Only with a track is it the real one.
        if playback.logged_in && !playback.track.uri.is_empty() && self.volume != Some(playback.volume) {
            self.volume = Some(playback.volume);
            self.save_at = Some(Instant::now() + SAVE_AFTER);
        }
    }

    fn save_volume(&mut self) {
        if self.save_at.take().is_some()
            && let Some(volume) = self.volume
            && let Err(e) = std::fs::write(&self.settings.volume_file, volume.to_string())
        {
            log!("cannot save the volume: {e}");
        }
    }
}

fn changes_what_is_allowed(kind: &str) -> bool {
    matches!(kind, "playback_changed" | "track_changed" | "device_changed" | "auth_state")
}

fn load_volume(settings: &Settings) -> Option<u8> {
    let text = std::fs::read_to_string(&settings.volume_file).ok()?;
    text.trim().parse().ok().filter(|volume| *volume <= 100)
}

/// What played before a restart.
#[derive(Debug)]
struct Resume {
    uri: String,
    position_ms: u64,
    until: Instant,
}

impl Resume {
    /// Only if it plays here, so a restart never takes the music away from another device.
    fn from(playback: &Playback, now_ms: u64, now: Instant) -> Option<Resume> {
        let playing = playback.logged_in && playback.is_active && playback.status == Status::Playing;
        playing.then(|| Resume {
            uri: playback.track.uri.clone(),
            position_ms: playback.position_at(now_ms),
            until: now + RESUME_WITHIN,
        })
    }

    fn ready(&self, playback: &Playback) -> bool {
        playback.logged_in && !playback.track.uri.is_empty()
    }

    /// The volume is not among them: the new Soloist was started with it.
    fn commands(&self, playback: &Playback) -> Vec<Command> {
        if playback.is_active {
            return Vec::new(); // somebody was faster
        }
        let seek = (playback.track.uri == self.uri).then_some(Command::Seek(self.position_ms));
        seek.into_iter().chain([Command::Play]).collect()
    }
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
