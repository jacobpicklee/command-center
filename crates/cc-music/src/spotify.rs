//! What Soloist reports, together with what the user just did. A slider shows the new value at once; what Soloist
//! still reports meanwhile is older than that and waits.

use crate::choice::Activity;
use cc_soloist::{Can, Command, Link, Repeat, State, Status};

#[derive(Default)]
pub struct Spotify {
    state: State,
    /// As the user just set it.
    volume: Option<u8>,
    /// What to go back to after muting.
    loud: Option<u8>,
    seek: Option<Seek>,
    target: Option<Target>,
}

/// The user is moving the seek bar, or just did.
struct Seek {
    /// The track it belongs to.
    uri: String,
    ms: u64,
    /// Unix time in milliseconds, once Soloist was told.
    sent: Option<u64>,
}

/// The entry of the queue the user clicked.
struct Target {
    id: String,
    /// Soloist has said that it is on its way.
    under_way: bool,
}

impl Spotify {
    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn report(&mut self, state: State) {
        if let Some(target) = &mut self.target {
            target.under_way |= state.jumping;
            let refused = state.error.is_some() && state.error != self.state.error;
            let there = state.playback.queue.iter().any(|t| t.queue_id == target.id);
            let waiting = !target.under_way && !refused && there;
            if state.link != Link::On || !(state.jumping || waiting) {
                self.target = None;
            }
        }
        if state.link != Link::On || self.seek.as_ref().is_some_and(|s| s.uri != state.playback.track.uri) {
            self.seek = None;
        }
        if state.link != Link::On {
            self.volume = None;
        } else if state.playback.volume > 0 {
            self.loud = Some(state.playback.volume);
        }
        self.state = state;
    }

    fn live(&self) -> bool {
        self.state.link == Link::On && self.state.playback.logged_in
    }

    /// For choosing what to show. A short break in the connection counts as a pause.
    pub fn activity(&self) -> Activity {
        let playback = &self.state.playback;
        let known = matches!(self.state.link, Link::On | Link::Starting) && playback.logged_in;
        match () {
            _ if !known || playback.track.title.trim().is_empty() => Activity::Nothing,
            _ if self.plays_here() => Activity::Playing,
            _ => Activity::Paused,
        }
    }

    pub fn plays_here(&self) -> bool {
        let playback = &self.state.playback;
        self.live() && playback.is_active && matches!(playback.status, Status::Playing | Status::Buffering)
    }

    pub fn can(&self, what: Can) -> bool {
        self.state.link == Link::On && self.state.playback.can(what)
    }

    pub fn can_toggle(&self) -> bool {
        match self.plays_here() {
            true => self.can(Can::Pause),
            // Spotify lists nothing as possible while another device has the session.
            false => self.can(Can::Play) || self.live() && !self.state.playback.is_active,
        }
    }

    /// Pauses, or goes on playing. Here, even if the music was on another device.
    pub fn toggle(&self) -> Vec<Command> {
        match () {
            _ if !self.can_toggle() => vec![],
            _ if self.plays_here() => vec![Command::Pause],
            _ if self.state.playback.is_active => vec![Command::Play],
            _ => vec![Command::Activate, Command::Play],
        }
    }

    pub fn shuffle(&self) -> Option<Command> {
        self.can(Can::Shuffle).then_some(Command::Shuffle(!self.state.playback.shuffle))
    }

    pub fn repeat(&self) -> Option<Command> {
        let next = match self.state.playback.repeat {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::Track,
            Repeat::Track => Repeat::Off,
        };
        self.can(Can::Repeat).then_some(Command::Repeat(next))
    }

    /// 0 to 100.
    pub fn volume(&self) -> u8 {
        self.volume.unwrap_or(self.state.playback.volume)
    }

    /// `None` if that is what it already is.
    pub fn set_volume(&mut self, volume: u8) -> Option<Command> {
        let volume = volume.min(100);
        if !self.live() {
            return None;
        }
        if volume > 0 {
            self.loud = Some(volume);
        }
        let news = self.volume() != volume;
        self.volume = Some(volume);
        news.then_some(Command::Volume(volume))
    }

    /// Spotify has no mute, so this goes to 0 and back.
    pub fn mute(&mut self) -> Option<Command> {
        let wanted = if self.volume() > 0 { 0 } else { self.loud.unwrap_or(50) };
        self.set_volume(wanted)
    }

    /// The volume has been still for a moment: what Soloist reports is right again.
    pub fn settle_volume(&mut self) {
        self.volume = None;
    }

    /// In milliseconds, at Unix time `now`.
    pub fn position(&self, now: u64) -> u64 {
        let playback = &self.state.playback;
        let Some(seek) = &self.seek else { return playback.position_at(now) };
        let moving = playback.status == Status::Playing;
        let since = seek.sent.filter(|_| moving).map_or(0, |sent| now.saturating_sub(sent));
        (seek.ms + since).min(playback.track.duration_ms)
    }

    /// Shows the new place, 0 to 1. `send_seek` tells Soloist.
    pub fn seek(&mut self, to: f32) -> bool {
        let track = &self.state.playback.track;
        if !self.can(Can::Seek) || track.duration_ms == 0 {
            return false;
        }
        let ms = (f64::from(to.clamp(0.0, 1.0)) * track.duration_ms as f64) as u64;
        self.seek = Some(Seek { uri: track.uri.clone(), ms, sent: None });
        true
    }

    pub fn send_seek(&mut self, now: u64) -> Option<Command> {
        let seek = self.seek.as_mut().filter(|s| s.sent.is_none())?;
        seek.sent = Some(now);
        Some(Command::Seek(seek.ms))
    }

    pub fn settle_seek(&mut self) {
        self.seek.take_if(|s| s.sent.is_some());
    }

    pub fn can_jump(&self) -> bool {
        self.can(Can::Next) && !self.state.jumping && self.target.is_none()
    }

    /// The `queue_id` of the entry it is going to.
    pub fn target(&self) -> Option<&str> {
        self.target.as_ref().map(|t| t.id.as_str())
    }

    pub fn jump(&mut self, index: usize) -> Option<Command> {
        let id = self.state.playback.queue.get(index).filter(|_| self.can_jump())?.queue_id.clone();
        self.target = Some(Target { id: id.clone(), under_way: false });
        Some(Command::SkipTo { index, id })
    }

    /// Soloist has not said anything about the jump for a while.
    pub fn give_up_jump(&mut self) {
        self.target.take_if(|t| !t.under_way);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_soloist::{Playback, Position, Track};

    fn track(id: &str) -> Track {
        let (uri, queue_id) = (format!("spotify:track:{id}"), format!("q-{id}"));
        Track { uri, queue_id, title: id.into(), duration_ms: 200_000, ..Default::default() }
    }

    fn playing() -> State {
        let actions = ["play", "pause", "skip_next", "skip_prev", "seek", "shuffle", "set_repeat"];
        let playback = Playback {
            logged_in: true,
            is_active: true,
            status: Status::Playing,
            track: track("a"),
            queue: ["b", "c", "d"].map(track).into(),
            position: Position { position_ms: 10_000, timestamp_ms: 1_000, speed: 1.0 },
            volume: 60,
            available_actions: actions.map(String::from).into(),
            ..Default::default()
        };
        State { link: Link::On, playback, ..Default::default() }
    }

    fn with(change: impl FnOnce(&mut State)) -> Spotify {
        let mut state = playing();
        change(&mut state);
        let mut spotify = Spotify::default();
        spotify.report(state);
        spotify
    }

    #[test]
    fn what_counts_as_playing() {
        let activity = |change: fn(&mut State)| with(change).activity();
        assert_eq!(Spotify::default().activity(), Activity::Nothing);
        assert_eq!(activity(|_| {}), Activity::Playing);
        assert_eq!(activity(|s| s.playback.status = Status::Buffering), Activity::Playing);
        assert_eq!(activity(|s| s.playback.status = Status::Paused), Activity::Paused);
        assert_eq!(activity(|s| s.playback.is_active = false), Activity::Paused, "on another device");
        assert_eq!(activity(|s| s.link = Link::Starting), Activity::Paused, "back in a moment");
        assert_eq!(activity(|s| s.link = Link::Missing), Activity::Nothing);
        assert_eq!(activity(|s| s.playback.logged_in = false), Activity::Nothing);
        assert_eq!(activity(|s| s.playback.track = Track::default()), Activity::Nothing);
    }

    #[test]
    fn play_and_pause() {
        let toggle = |change: fn(&mut State)| with(change).toggle();
        assert_eq!(toggle(|_| {}), [Command::Pause]);
        assert_eq!(toggle(|s| s.playback.status = Status::Paused), [Command::Play]);
        let elsewhere = |s: &mut State| {
            s.playback.is_active = false;
            s.playback.available_actions.clear();
        };
        assert_eq!(toggle(elsewhere), [Command::Activate, Command::Play]);
        assert_eq!(toggle(|s| s.playback.available_actions.clear()), [], "not allowed");
        assert_eq!(toggle(|s| s.link = Link::Starting), []);
    }

    #[test]
    fn repeat_goes_round() {
        let repeat = |now: Repeat| with(|s| s.playback.repeat = now).repeat();
        assert_eq!(repeat(Repeat::Off), Some(Command::Repeat(Repeat::All)));
        assert_eq!(repeat(Repeat::All), Some(Command::Repeat(Repeat::Track)));
        assert_eq!(repeat(Repeat::Track), Some(Command::Repeat(Repeat::Off)));
        assert_eq!(with(|s| s.playback.available_actions.clear()).repeat(), None);
    }

    #[test]
    fn the_volume_stays_where_the_user_put_it() {
        let mut spotify = with(|_| {});
        assert_eq!(spotify.set_volume(70), Some(Command::Volume(70)));
        assert_eq!(spotify.set_volume(70), None, "the pointer moved, the value did not");
        spotify.set_volume(90);
        let mut late = playing();
        late.playback.volume = 70;
        spotify.report(late);
        assert_eq!(spotify.volume(), 90, "older than the last change");
        let mut last = playing();
        last.playback.volume = 90;
        spotify.report(last);
        spotify.settle_volume();
        assert_eq!(spotify.volume(), 90);
        assert_eq!(with(|s| s.link = Link::Starting).set_volume(1), None);
    }

    #[test]
    fn mute_comes_back_to_the_same_volume() {
        let mut spotify = with(|_| {});
        assert_eq!(spotify.mute(), Some(Command::Volume(0)));
        let mut muted = playing();
        muted.playback.volume = 0;
        spotify.report(muted);
        spotify.settle_volume();
        assert_eq!(spotify.mute(), Some(Command::Volume(60)));
        assert_eq!(with(|s| s.playback.volume = 0).mute(), Some(Command::Volume(50)), "never heard it louder");
    }

    #[test]
    fn the_seek_bar_does_not_jump_back() {
        let mut spotify = with(|_| {});
        assert_eq!(spotify.position(6_000), 15_000);
        assert!(spotify.seek(0.5));
        assert_eq!(spotify.position(9_000), 100_000, "stands still while it is held");
        spotify.settle_seek();
        assert_eq!(spotify.position(9_000), 100_000, "not sent yet");
        assert_eq!(spotify.send_seek(10_000), Some(Command::Seek(100_000)));
        assert_eq!(spotify.send_seek(10_000), None);
        spotify.report(playing());
        assert_eq!(spotify.position(11_000), 101_000, "goes on from there");
        let mut arrived = playing();
        arrived.playback.position = Position { position_ms: 100_200, timestamp_ms: 10_200, speed: 1.0 };
        spotify.report(arrived);
        spotify.settle_seek();
        assert_eq!(spotify.position(11_000), 101_000);
    }

    #[test]
    fn seeking_ends_with_the_track() {
        let mut spotify = with(|_| {});
        spotify.seek(0.5);
        let mut next = playing();
        next.playback.track = track("b");
        spotify.report(next);
        assert_eq!(spotify.send_seek(0), None, "it was meant for the other track");
        assert!(!with(|s| s.playback.available_actions.clear()).seek(0.5));
        assert!(!with(|s| s.playback.track.duration_ms = 0).seek(0.5));
    }

    #[test]
    fn jumping_through_the_queue() {
        let mut spotify = with(|_| {});
        assert_eq!(spotify.jump(9), None);
        assert_eq!(spotify.jump(1), Some(Command::SkipTo { index: 1, id: "q-c".into() }));
        assert_eq!(spotify.jump(2), None, "one at a time");
        spotify.report(playing());
        assert_eq!(spotify.target(), Some("q-c"), "not heard yet");
        let mut under_way = playing();
        under_way.jumping = true;
        under_way.playback.queue.remove(0);
        spotify.report(under_way);
        spotify.give_up_jump();
        assert_eq!((spotify.target(), spotify.can_jump()), (Some("q-c"), false));
        let mut there = playing();
        there.playback.queue.drain(..2);
        spotify.report(there);
        assert_eq!((spotify.target(), spotify.can_jump()), (None, true));
    }

    #[test]
    fn a_jump_that_fails_ends() {
        let mut spotify = with(|_| {});
        spotify.jump(0);
        let refused = State { error: Some("The queue has changed".into()), ..playing() };
        spotify.report(refused);
        assert_eq!(spotify.target(), None);
        spotify.jump(0);
        spotify.give_up_jump();
        assert_eq!(spotify.target(), None, "no answer");
        assert!(!with(|s| s.playback.available_actions.clear()).can_jump());
    }
}
