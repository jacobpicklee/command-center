//! How the widget looks: the picture of the game, and below it who is playing and what is going on.

use cc_core::theme::*;
use cc_core::{Bitmap, Canvas, Id, Image, Rect, Style};
use cc_emerald::{Doing, HEIGHT, Status, WIDTH};

/// Pauses, and goes on.
pub const SWITCH: Id = 1;

const PAD: f32 = 12.0;
const GAP: f32 = 10.0;
const NAME: f32 = 24.0;
const BARS: f32 = 18.0;
const SMALL: Style = Style::new(12.0, SUBTEXT0);
/// Below this part of its HP a Pokemon is in danger, as the game shows it too.
const LOW: f32 = 0.2;
const HALF: f32 = 0.5;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Playing,
    Paused,
    /// And why.
    Stopped(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub state: State,
    pub scale: f32,
    pub status: Option<Status>,
}

impl View {
    pub fn new(scale: f32) -> View {
        View { state: State::Playing, scale, status: None }
    }

    /// Where the picture is.
    pub const AT: (f32, f32) = (PAD, PAD);

    /// Whole pixels for every pixel of the game, or it would be blurred. About twice the size.
    pub fn times(&self) -> u32 {
        ((2.0 * self.scale) as u32).max(1)
    }

    fn screen(&self) -> (f32, f32) {
        let side = |n: u32| (n * self.times()) as f32 / self.scale;
        (side(WIDTH), side(HEIGHT))
    }

    pub fn size(&self) -> (f32, f32) {
        let (w, h) = self.screen();
        ((w + 2.0 * PAD).ceil(), (PAD + h + GAP + NAME + 4.0 + BARS + PAD).ceil())
    }
}

/// `picture` is the newest of the game.
pub fn paint(view: &View, picture: Option<&Image>, c: &Canvas) {
    let (w, h) = view.screen();
    let screen = Rect::new(View::AT.0, View::AT.1, w, h);
    match picture.and_then(|picture| Bitmap::new(picture).ok()) {
        Some(picture) => c.pixels(&picture, screen, view.times()),
        None => c.fill(screen, 0.0, MANTLE),
    }
    let over = match &view.state {
        State::Playing if picture.is_none() => Some(("Starting…", "")),
        State::Playing => None,
        State::Paused => Some(("Paused", "")),
        State::Stopped(why) => Some(("The game has stopped", why.as_str())),
    };
    if let Some((title, detail)) = over {
        c.fill(screen, 0.0, MANTLE.alpha(0.75));
        let mut r = screen.inset(24.0, 0.0).center(w - 48.0, if detail.is_empty() { 24.0 } else { 80.0 });
        c.text(title, r.take_top(24.0), Style::new(16.0, TEXT).bold().center());
        r.take_top(6.0);
        c.paragraph(detail, r, Style::new(13.0, SUBTEXT0).center(), 3);
    }

    let mut r = Rect::new(PAD, PAD + h + GAP, w, NAME + 4.0 + BARS).inset(4.0, 0.0);
    let button = r.take_right(32.0).center(32.0, 32.0);
    c.button(SWITCH, button);
    let glyph = if view.state == State::Playing { '\u{f04c}' } else { '\u{f04b}' };
    c.glyph(glyph, button, 15.0, if c.is_hover(SWITCH) { TEXT } else { SUBTEXT0 });
    r.take_right(12.0);
    let Some(status) = &view.status else {
        return c.text("Pokémon Emerald", r.take_top(NAME), Style::new(14.0, TEXT).bold());
    };
    who(status, r.take_top(NAME), c);
    r.take_top(4.0);
    bars(status, r, c);
}

fn who(status: &Status, mut r: Rect, c: &Canvas) {
    if status.level > 0 {
        let bold = Style::new(14.0, TEXT).bold();
        c.text(&status.name, r.take_left(c.measure(&status.name, &bold) + 1.0), bold);
        r.take_left(8.0);
        let level = format!("Lv. {}", status.level);
        c.text(&level, r.take_left(c.measure(&level, &SMALL) + 1.0), SMALL);
        r.take_left(12.0);
        count('\u{f091}', ACCENT, status.badges, &mut r, c);
        count('\u{f005}', ACCENT, status.caught, &mut r, c);
        count('\u{f192}', ACCENT, status.balls, &mut r, c);
        if status.ultra_balls > 0 {
            count('\u{f192}', YELLOW, status.ultra_balls, &mut r, c);
        }
        r.take_left(2.0);
    }
    c.text(&doing(status), r, SMALL.right());
}

/// The cup is for badges, the star for those it has caught, the last one for Poké Balls, yellow for Ultra
/// Balls.
fn count(glyph: char, color: Color, number: u8, r: &mut Rect, c: &Canvas) {
    c.glyph(glyph, r.take_left(13.0), 11.0, color);
    r.take_left(4.0);
    let number = number.to_string();
    c.text(&number, r.take_left(c.measure(&number, &SMALL) + 1.0), SMALL);
    r.take_left(9.0);
}

fn bars(status: &Status, mut r: Rect, c: &Canvas) {
    if status.max_hp == 0 {
        return;
    }
    let left = f32::from(status.hp) / f32::from(status.max_hp);
    let color = if left <= LOW {
        RED
    } else if left <= HALF {
        YELLOW
    } else {
        GREEN
    };
    let half = (r.w - 20.0) / 2.0;
    bar("HP", left, color, &format!("{}/{}", status.hp, status.max_hp), r.take_left(half), c);
    r.take_left(20.0);
    let progress = f32::from(status.progress) / 100.0;
    bar("Next level", progress, ACCENT, &format!("{}%", status.progress), r, c);
}

fn bar(name: &str, part: f32, color: Color, number: &str, mut r: Rect, c: &Canvas) {
    c.text(name, r.take_left(c.measure(name, &SMALL) + 1.0), SMALL);
    // As wide as the widest, so that the bar keeps its length.
    c.text(number, r.take_right(54.0), SMALL.right());
    r.take_left(8.0);
    let track = r.center(r.w, 6.0);
    c.fill(track, 3.0, SURFACE1);
    if part > 0.0 {
        c.fill(Rect { w: (track.w * part.min(1.0)).clamp(6.0, track.w), ..track }, 3.0, color);
    }
}

fn doing(status: &Status) -> String {
    let place = status.place.as_str();
    let there = match place {
        "" => String::new(),
        _ if place.starts_with("Route") => format!(" on {place}"),
        _ => format!(" in {place}"),
    };
    match status.doing {
        Doing::Waiting => format!("Looking around{there}"),
        Doing::Player => format!("Waiting for you{there}"),
        Doing::Training => format!("Training{there}"),
        Doing::Healing => "Going to rest".into(),
        Doing::Story if status.aim.is_empty() => format!("On the way{there}"),
        Doing::Story => status.aim.clone(),
        Doing::Shopping => "Getting Poké Balls".into(),
        Doing::Catching => format!("Catching {}, level {}", status.foe, status.foe_level),
        Doing::Battle if status.foe.is_empty() => format!("Fighting{there}"),
        Doing::Battle => format!("Fighting {}, level {}", status.foe, status.foe_level),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(doing: Doing, place: &str, foe: &str) -> Status {
        Status::new(doing, "Mudkip", 10, (20, 31), 49, place, (foe, 2))
    }

    #[test]
    fn says_what_it_does() {
        let says = |d, place, foe| doing(&status(d, place, foe));
        assert_eq!(says(Doing::Training, "Route 101", ""), "Training on Route 101");
        assert_eq!(says(Doing::Waiting, "Littleroot Town", ""), "Looking around in Littleroot Town");
        assert_eq!(says(Doing::Waiting, "", ""), "Looking around");
        assert_eq!(says(Doing::Battle, "Route 101", "Wurmple"), "Fighting Wurmple, level 2");
        assert_eq!(says(Doing::Battle, "Route 101", ""), "Fighting on Route 101");
        assert_eq!(says(Doing::Story, "Route 102", ""), "Off to Brawly, badge 2");
        assert_eq!(says(Doing::Catching, "Route 102", "Ralts"), "Catching Ralts, level 2");
    }

    #[test]
    fn whole_pixels_on_every_scale() {
        for (scale, times) in [(1.0, 2), (1.25, 2), (1.5, 3), (2.0, 4), (0.1, 1)] {
            let view = View::new(scale);
            assert_eq!(view.times(), times);
            assert!((view.screen().0 * scale - (WIDTH * times) as f32).abs() < 0.01);
        }
        assert_eq!(View::new(1.0).size(), (504.0, 400.0));
    }
}
