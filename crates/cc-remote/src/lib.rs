//! A page for the owner's phone: what runs on this PC, and buttons to close it, for the sound and for going to sleep.
//!
//! It only listens on this PC. Tailscale brings the phone's requests here and says whose they are.

mod access;
mod apps;
#[doc(hidden)]
pub mod http;
#[doc(hidden)]
pub mod page;
mod pc;
#[doc(hidden)]
pub mod server;

use cc_base::log;
use cc_core::{Action, Ctx, Event, Module, Result, System};
use cc_sys::audio::{self, Audio};
use cc_sys::session;
use pc::{Pc, Song};
use server::Server;
use std::sync::Arc;
use std::time::Duration;

/// What `tailscale serve` is pointed at.
const PORT: u16 = 47810;

enum Msg {
    /// From the audio service. The others are what somebody has tapped.
    Audio(audio::State),
    Mute(bool),
    /// 0 to 1.
    Volume(f32),
    PlayPause,
    NextTrack,
    Goodnight,
    Sleep,
}

/// Timer: the screens go off. Locking turns them on, so not right away.
const SCREENS_OFF: u32 = 1;
/// Timer: the PC goes to sleep. The phone gets its answer first.
const SLEEP: u32 = 2;

struct Remote {
    ctx: Ctx,
    pc: Arc<Pc>,
    /// `None` if Windows has no audio service.
    audio: Option<Audio>,
    /// Nobody asks any more once this is gone.
    _server: Server,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let pc = Arc::new(Pc::new(ctx.poster()));
    let answers = pc.clone();
    let server = Server::start(PORT, Arc::new(move |request| answers.answer(request)))?;
    let audio = Audio::start(ctx.poster().callback(Msg::Audio)).inspect_err(|e| log!("no volume: {e}")).ok();
    Ok(Box::new(Remote { ctx: ctx.clone(), pc, audio, _server: server }))
}

impl Module for Remote {
    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) => {
                if let Ok(m) = m.downcast::<Msg>() {
                    self.message(*m);
                }
            }
            Event::System(System::Playing(playing)) => {
                let song = playing.map(|p| Song { title: p.title, artist: p.artist, playing: p.playing });
                self.pc.set_song(song);
            }
            Event::Timer(SCREENS_OFF) => done("screens off", session::screens_off()),
            Event::Timer(SLEEP) => done("sleep", session::sleep()),
            _ => {}
        }
    }
}

impl Remote {
    fn message(&mut self, message: Msg) {
        match message {
            Msg::Audio(state) => self.pc.set_sound(state),
            Msg::Mute(on) => self.audio.iter().for_each(|a| a.set_muted(on)),
            Msg::Volume(to) => self.audio.iter().for_each(|a| a.set_volume(to)),
            Msg::PlayPause => self.ctx.act(Action::PlayPause),
            Msg::NextTrack => self.ctx.act(Action::NextTrack),
            Msg::Goodnight => {
                // The same action would start music that is paused.
                if self.pc.is_playing() {
                    self.ctx.act(Action::PlayPause);
                }
                self.ctx.once(SCREENS_OFF, Duration::from_secs(2));
            }
            Msg::Sleep => self.ctx.once(SLEEP, Duration::from_millis(700)),
        }
    }
}

fn done(what: &str, result: Result<()>) {
    if let Err(e) = result {
        log!("{what}: {e}");
    }
}
