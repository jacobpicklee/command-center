//! Playing on this PC earns Ultra Balls for the Pokemon game: one for every ten minutes that a game was in front.

use cc_core::{Ctx, log};
use cc_play::playing::{self, Played, awake};
use cc_wins::Tracker;
use std::path::PathBuf;
use std::time::Duration;

const EACH: Duration = Duration::from_secs(600);
/// So long something has to be in front before anybody looks whether it is a game.
const PATIENCE: Duration = Duration::from_secs(30);
/// The timer.
pub const TIMER: u32 = 1;

pub enum News {
    /// Something happened to the windows.
    Windows,
    Game(PathBuf),
}

pub struct Reward {
    ctx: Ctx,
    file: PathBuf,
    played: Played,
    tracker: Option<Tracker>,
}

impl Reward {
    /// `news` makes a message of it for the module.
    pub fn new<M: Send + 'static>(ctx: &Ctx, file: PathBuf, news: fn(News) -> M) -> Reward {
        let tracker = Tracker::start(ctx.poster().callback(move |()| news(News::Windows)))
            .inspect_err(|e| log!("no Ultra Balls, as nobody can tell what is played: {e}"))
            .ok();
        let mut reward = Reward { ctx: ctx.clone(), played: Played::new(playing::read(&file)), file, tracker };
        // Something is in front already.
        reward.news(News::Windows);
        reward
    }

    /// How many it is by now.
    pub fn balls(&mut self) -> u16 {
        balls(self.played.count(awake()))
    }

    /// The game was given this many already, so there must have been as many.
    pub fn given(&mut self, balls: u16) {
        if balls > self.balls() {
            self.played.at_least(EACH * balls.into());
            self.keep();
            self.wait();
        }
    }

    pub fn news(&mut self, news: News) {
        match news {
            News::Windows => {
                let Some(tracker) = &self.tracker else { return };
                let front = tracker.active();
                let exe = tracker.windows().into_iter().find(|w| Some(w.hwnd) == front).map(|w| w.exe);
                let exe = exe.filter(|exe| !exe.as_os_str().is_empty());
                let was_playing = self.played.is_playing();
                if self.played.front(exe.as_deref(), awake()) {
                    if was_playing {
                        self.keep();
                    }
                    self.wait();
                }
            }
            News::Game(exe) => {
                if self.played.is_game(&exe) {
                    self.wait();
                }
            }
        }
    }

    /// Another ball is earned, or it is time to look what is in front.
    pub fn timer<M: Send + 'static>(&mut self, news: fn(News) -> M, nothing: fn() -> M) {
        if let Some(exe) = self.played.stranger().map(PathBuf::from) {
            self.ctx.worker(move || if playing::is_game(&exe) { news(News::Game(exe)) } else { nothing() });
        } else if self.played.is_playing() {
            self.keep();
            self.wait();
        }
    }

    fn wait(&mut self) {
        if self.played.is_playing() {
            self.ctx.once(TIMER, next(self.played.count(awake())));
        } else if self.played.stranger().is_some() {
            self.ctx.once(TIMER, PATIENCE);
        } else {
            self.ctx.cancel(TIMER);
        }
    }

    fn keep(&mut self) {
        let (file, played) = (self.file.clone(), self.played.count(awake()));
        self.ctx.worker(move || playing::write(&file, played));
    }
}

impl Drop for Reward {
    fn drop(&mut self) {
        playing::write(&self.file, self.played.count(awake()));
    }
}

fn balls(played: Duration) -> u16 {
    u16::try_from(played.as_secs() / EACH.as_secs()).unwrap_or(u16::MAX)
}

/// How long until the next one. A little more, as timers are not exact.
fn next(played: Duration) -> Duration {
    EACH - Duration::from_secs(played.as_secs() % EACH.as_secs()) + Duration::from_secs(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_every_ten_minutes() {
        let s = Duration::from_secs;
        assert_eq!((balls(s(599)), balls(s(600)), balls(s(6_000))), (0, 1, 10));
        assert_eq!(balls(s(u64::from(u32::MAX))), u16::MAX);
        assert_eq!((next(s(0)), next(s(599)), next(s(600))), (s(601), s(2), s(601)));
    }
}
