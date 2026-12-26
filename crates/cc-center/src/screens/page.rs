//! The Monitors page in the overlay: everything that can be set on each monitor.

use super::names;
use cc_core::theme::*;
use cc_core::{Canvas, Id, Look, Page, Rect, Style};
use cc_sys::monitors::vcp::{self, Code};
use cc_sys::monitors::{Answer, Level, Monitor};

pub const AGAIN: Id = 1;
pub const TURN_OFF: Id = 2;
pub const BRING_BACK: Id = 3;
pub const WINDOWS: Id = 4;
pub const NIGHT_LIGHT: Id = 5;
/// Plus the place of the [`Tab`].
pub const TAB: Id = 10;
/// Plus the place of the monitor in [`View::list`].
pub const MONITOR: Id = 20;
/// Plus 0 to 3 quarter turns.
pub const TURN: Id = 40;
/// Plus the code.
pub const RESET: Id = 0x100;
/// Plus the code.
pub const LEVEL: Id = 0x200;
/// Plus the place in `Modes::sizes`.
pub const SIZE: Id = 0x1000;
/// Plus the rate in Hz.
pub const RATE: Id = 0x2000;
/// Plus the code times 256, plus the value.
pub const CHOICE: Id = 0x1_0000;
const CHOICE_END: Id = 0x2_0000;

/// More monitors than this get no tab.
pub const MOST_MONITORS: usize = 8;
/// Resolutions that fit in the list.
pub const SIZES: usize = 12;

const LABEL: Style = Style::new(12.0, SUBTEXT0);
const ROW: f32 = 31.0;
const THIN_ROW: f32 = 27.0;
const PERCENT: f32 = 44.0;
const CHIP: f32 = 32.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Picture,
    Colours,
    Screen,
}

pub const TABS: [Tab; 3] = [Tab::Picture, Tab::Colours, Tab::Screen];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub list: Vec<Monitor>,
    /// `Monitor::id`. Without it, or if that is gone, the main monitor.
    pub chosen: Option<String>,
    pub tab: Tab,
    /// Resolutions above the first one shown.
    pub scroll: usize,
    /// The reset that was clicked once.
    pub armed: Option<Code>,
    /// Monitors that we turned off or switched to another device.
    pub away: Vec<String>,
    /// What went wrong last.
    pub note: Option<String>,
}

impl View {
    pub fn monitor(&self) -> Option<&Monitor> {
        self.list.get(self.place()?)
    }

    fn place(&self) -> Option<usize> {
        let chosen = self.list.iter().position(|m| Some(&m.id) == self.chosen.as_ref());
        chosen.or_else(|| self.list.iter().position(|m| m.primary)).or((!self.list.is_empty()).then_some(0))
    }

    pub fn most_scroll(&self) -> usize {
        let sizes = self.monitor().and_then(|m| m.modes.as_ref()).map_or(0, |m| m.sizes.len());
        sizes.saturating_sub(SIZES)
    }
}

/// The code and the value behind the id of a choice.
pub fn choice_of(id: Id) -> Option<(Code, u8)> {
    (CHOICE..CHOICE_END).contains(&id).then_some(((id >> 8) as u8, id as u8))
}

pub fn level_of(id: Id) -> Option<Code> {
    id.checked_sub(LEVEL).and_then(|code| Code::try_from(code).ok())
}

/// Where the slider for `code` is, for working out what a position on it means.
pub fn track(v: &View, code: Code) -> Option<Rect> {
    let id = LEVEL + Id::from(code);
    parts(v).into_iter().find_map(|p| match p.what {
        What::Slider { name, .. } if p.id == id => Some(slider(p.rect, name)),
        _ => None,
    })
}

fn slider(mut r: Rect, name: Option<(&str, f32)>) -> Rect {
    if let Some((_, w)) = name {
        r.take_left(w);
    }
    r.take_right(PERCENT);
    r
}

struct Part {
    id: Id,
    rect: Rect,
    what: What,
}

enum What {
    Label(&'static str),
    /// Wrapped lines.
    Words(String),
    /// The name, and how much room it gets.
    Slider {
        level: Level,
        name: Option<(&'static str, f32)>,
    },
    Chip {
        text: String,
        on: bool,
    },
    Row {
        text: String,
        on: bool,
    },
    Button {
        glyph: char,
        text: &'static str,
        look: Look,
    },
}

/// Fills a page from top to bottom.
struct Column {
    rest: Rect,
    parts: Vec<Part>,
}

impl Column {
    fn add(&mut self, id: Id, rect: Rect, what: What) {
        self.parts.push(Part { id, rect, what });
    }

    fn label(&mut self, text: &'static str) {
        let rect = self.rest.take_top(24.0);
        self.add(0, rect, What::Label(text));
    }

    fn words(&mut self, text: &str) {
        let rect = self.rest.take_top(44.0);
        self.add(0, rect, What::Words(text.into()));
    }

    fn slider(&mut self, m: &Monitor, code: Code, name: &'static str) {
        if let Some(&level) = m.level(code) {
            let rect = self.rest.take_top(ROW);
            self.add(LEVEL + Id::from(code), rect, What::Slider { level, name: Some((name, 112.0)) });
        }
    }

    fn choice(&mut self, m: &Monitor, code: Code, name: &'static str) {
        let Some(choice) = m.choice(code) else { return };
        self.label(name);
        let id = |value: u8| CHOICE + (Id::from(code) << 8) + Id::from(value);
        let chips =
            choice.values.iter().map(|&v| (id(v), names::value(code, v, &choice.values), choice.now == Some(v)));
        self.chips(chips.collect(), 5);
        self.rest.take_top(8.0);
    }

    fn chips(&mut self, chips: Vec<(Id, String, bool)>, across: usize) {
        const GAP: f32 = 8.0;
        let w = ((self.rest.w + GAP) / across as f32 - GAP).floor();
        let mut chips = chips.into_iter().peekable();
        while chips.peek().is_some() && self.rest.h >= CHIP {
            let mut line = self.rest.take_top(CHIP + 6.0);
            line.h = CHIP;
            for (id, text, on) in chips.by_ref().take(across) {
                let rect = line.take_left(w);
                line.take_left(GAP);
                self.add(id, rect, What::Chip { text, on });
            }
        }
    }

    fn buttons(&mut self, buttons: &[(Id, char, &'static str, Look, f32)]) {
        let mut line = self.rest.take_top(42.0);
        line.h = 36.0;
        for &(id, glyph, text, look, w) in buttons {
            let rect = line.take_left(w);
            line.take_left(8.0);
            self.add(id, rect, What::Button { glyph, text, look });
        }
    }
}

/// Below the title and the two rows of tabs.
fn body() -> Rect {
    let mut r = Page::AREA;
    r.take_top(TITLE + 2.0 * (TAB_ROW + 8.0) + 6.0);
    r
}

const TITLE: f32 = 40.0;
const TAB_ROW: f32 = 34.0;

fn parts(v: &View) -> Vec<Part> {
    let mut c = Column { rest: body(), parts: Vec::new() };
    let Some(m) = v.monitor() else {
        c.words("Looking for monitors…");
        return c.parts;
    };
    let away = v.away.contains(&m.id);
    if let Some(words) = v.note.as_deref().or(away.then_some("This monitor is off or shows another device.")) {
        c.words(words);
    }
    if away {
        c.buttons(&[(BRING_BACK, '\u{f021}', "Bring it back", Look::Primary, 160.0)]);
        c.rest.take_top(6.0);
    }
    match (v.tab, m.answer) {
        (Tab::Screen, _) => screen(v, m, &mut c),
        (_, Answer::Waiting) => c.words("Asking the monitor…"),
        (_, Answer::No) => {
            c.words("This monitor does not answer. If its own menu has a setting called DDC/CI, turn that on.");
            c.buttons(&[(AGAIN, '\u{f021}', "Try again", Look::Plain, 130.0)]);
        }
        (Tab::Picture, _) => picture(v, m, &mut c),
        (Tab::Colours, _) => colours(m, &mut c),
    }
    c.parts
}

fn picture(v: &View, m: &Monitor, c: &mut Column) {
    c.slider(m, vcp::BRIGHTNESS, "Brightness");
    c.slider(m, vcp::CONTRAST, "Contrast");
    c.slider(m, vcp::VOLUME, "Volume");
    c.rest.take_top(6.0);
    c.choice(m, vcp::PICTURE, "Picture mode");
    c.choice(m, vcp::INPUT, "Input");
    let mut buttons = Vec::new();
    if m.turns_off {
        buttons.push((TURN_OFF, '\u{f011}', "Turn off", Look::Plain, 116.0));
    }
    for (code, text) in [(vcp::RESET_COLORS, "Reset colors"), (vcp::RESET_ALL, "Reset everything")] {
        if m.resets.contains(&code) {
            let armed = v.armed == Some(code);
            let (text, look) = if armed { ("Click again to reset", Look::Primary) } else { (text, Look::Plain) };
            buttons.push((RESET + Id::from(code), '\u{f0e2}', text, look, 184.0));
        }
    }
    if !buttons.is_empty() {
        c.rest.take_top(6.0);
        c.buttons(&buttons);
    }
    if !m.complete {
        c.words(READING);
    }
}

const READING: &str = "Reading the rest. The first time takes a few seconds.";

fn colours(m: &Monitor, c: &mut Column) {
    c.choice(m, vcp::PRESET, "Color preset");
    c.slider(m, vcp::RED, "Red");
    c.slider(m, vcp::GREEN, "Green");
    c.slider(m, vcp::BLUE, "Blue");
    if vcp::SATURATION.iter().chain(&vcp::HUE).any(|&code| m.level(code).is_some()) {
        const NAME: f32 = 76.0;
        c.rest.take_top(6.0);
        let mut line = c.rest.take_top(22.0);
        line.take_left(NAME);
        const GAP: f32 = 16.0;
        let half = (line.w - GAP) / 2.0;
        c.add(0, line.take_left(half), What::Label("Saturation"));
        line.take_left(GAP);
        c.add(0, line, What::Label("Hue"));
        let colours = ["Red", "Yellow", "Green", "Cyan", "Blue", "Magenta"];
        for ((name, saturation), hue) in colours.into_iter().zip(vcp::SATURATION).zip(vcp::HUE) {
            let mut line = c.rest.take_top(THIN_ROW);
            c.add(0, line.take_left(NAME), What::Label(name));
            for code in [saturation, hue] {
                let rect = line.take_left(half);
                line.take_left(GAP);
                if let Some(&level) = m.level(code) {
                    c.add(LEVEL + Id::from(code), rect, What::Slider { level, name: None });
                }
            }
        }
    }
    if !m.complete {
        c.words(READING);
    }
}

fn screen(v: &View, m: &Monitor, c: &mut Column) {
    let Some(modes) = &m.modes else { return c.words("Asking Windows…") };
    let mut left = Column { rest: c.rest, parts: Vec::new() };
    left.rest.w = 236.0;
    left.label("Resolution");
    let scroll = v.scroll.min(v.most_scroll());
    for (i, size) in modes.sizes.iter().enumerate().skip(scroll).take(SIZES) {
        if left.rest.h < 28.0 {
            break;
        }
        let rect = left.rest.take_top(28.0);
        let on = (size.w, size.h) == (modes.now.w, modes.now.h);
        left.add(SIZE + i as Id, rect, What::Row { text: format!("{} x {}", size.w, size.h), on });
    }
    c.parts.append(&mut left.parts);

    c.rest.take_left(268.0);
    c.label("Refresh rate");
    let rate = |&hz: &u32| (RATE + hz.min(0xFFF), format!("{hz} Hz"), hz == modes.now.hz);
    c.chips(modes.rates().iter().map(rate).take(12).collect(), 4);
    c.rest.take_top(10.0);
    c.label("Rotation");
    let turn = |(i, name): (usize, &&str)| (TURN + i as Id, name.to_string(), i == modes.now.turn as usize);
    c.chips(names::TURNS.iter().enumerate().map(turn).collect(), 2);
    c.rest.take_top(10.0);
    c.label("In Windows' settings");
    c.buttons(&[
        (WINDOWS, '\u{f013}', "Display", Look::Plain, 120.0),
        (NIGHT_LIGHT, '\u{f186}', "Night light", Look::Plain, 140.0),
    ]);
}

/// In [`Page::AREA`].
pub fn paint(v: &View, c: &Canvas) {
    let mut r = Page::AREA;
    c.text("Monitors", r.take_top(TITLE), Style::new(19.0, TEXT).bold());
    if let Some(chosen) = v.place() {
        let names: Vec<&str> = v.list.iter().take(MOST_MONITORS).map(|m| m.name.as_str()).collect();
        c.tabs(MONITOR, r.take_top(TAB_ROW), &names, chosen);
        r.take_top(8.0);
        let tab = TABS.iter().position(|t| *t == v.tab).unwrap_or(0);
        c.tabs(TAB, r.take_top(TAB_ROW), &["Picture", "Colors", "Screen"], tab);
    }
    for part in parts(v) {
        draw(&part, c);
    }
}

fn draw(Part { id, rect, what }: &Part, c: &Canvas) {
    let (id, r) = (*id, *rect);
    match what {
        What::Label(text) => c.text(text, r, LABEL),
        What::Words(text) => drop(c.paragraph(text, r, Style::new(12.5, SUBTEXT1), 2)),
        What::Slider { level, name } => {
            if let Some((name, w)) = name {
                c.text(name, Rect { w: *w, ..r }, Style::new(13.0, TEXT));
            }
            c.slider(id, slider(r, *name), level.share());
            let percent = Rect { x: r.right() - PERCENT, w: PERCENT - 6.0, ..r };
            c.text(&format!("{:.0}%", level.share() * 100.0), percent, Style::new(12.0, SUBTEXT1).right());
        }
        What::Chip { text, on } => {
            c.hit(id, r);
            let hover = c.is_hover(id);
            let (back, front) = match (on, hover) {
                (true, true) => (ACCENT_HOVER, CRUST),
                (true, false) => (ACCENT, CRUST),
                (false, true) => (SURFACE1, TEXT),
                (false, false) => (SURFACE0, TEXT),
            };
            c.fill(r, RADIUS_SMALL, back);
            let style = Style::new(12.5, front).center();
            c.text(text, r.inset(6.0, 0.0), if *on { style.bold() } else { style });
        }
        What::Row { text, on } => {
            c.button(id, r);
            let mut inner = r.inset(10.0, 0.0);
            if *on {
                c.glyph('\u{f00c}', inner.take_right(16.0), 11.0, ACCENT);
            }
            let style = Style::new(12.5, if *on { TEXT } else { SUBTEXT1 });
            c.text(text, inner, if *on { style.bold() } else { style });
        }
        What::Button { glyph, text, look } => c.push(id, r, *glyph, text, *look),
    }
}

#[cfg(test)]
#[path = "page_tests.rs"]
mod tests;
