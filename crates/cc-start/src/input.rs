//! What the keys, clicks and wheel do to the panel. Changes the `View`; anything that reaches outside
//! it comes back as an [`Act`].

use crate::layout::ROW;
use crate::model::search;
use crate::nav::{Focus, Power, Step, step};
use crate::view::{View, button_id, focus_of};
use cc_core::{Button, Input};
use std::time::{Duration, Instant};

/// A second press sooner than this is a double click or a slip, not an answer to "Shut down?".
const THINK: Duration = Duration::from_millis(300);

const BACK: u16 = 0x08;
const TAB: u16 = 0x09;
const ENTER: u16 = 0x0D;
const ESC: u16 = 0x1B;
const PAGE_UP: u16 = 0x21;
const PAGE_DOWN: u16 = 0x22;
const END: u16 = 0x23;
const HOME: u16 = 0x24;
const LEFT: u16 = 0x25;
const UP: u16 = 0x26;
const RIGHT: u16 = 0x27;
const DOWN: u16 = 0x28;
const APPS: u16 = 0x5D;
const F4: u16 = 0x73;
const F10: u16 = 0x79;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Nothing,
    Redraw,
    Close,
    /// Start the app at this index.
    Launch {
        app: usize,
        admin: bool,
    },
    Power(Power),
    /// The context menu of an app, at a point, or under its row when it came from the keyboard.
    Menu {
        on: Focus,
        app: usize,
        at: Option<(f32, f32)>,
    },
}

/// Keyboard state that outlives one event.
#[derive(Default)]
pub struct Keys {
    /// The grid column the arrows came from.
    column: usize,
    /// When the power button started asking.
    armed: Option<Instant>,
    /// Enter is what armed it and is still down, so what follows is auto-repeat.
    pub enter_held: bool,
}

/// The click that dismisses the menu must not also open whatever is under it.
#[derive(Debug, Default, PartialEq)]
pub enum Dismiss {
    #[default]
    None,
    /// The menu closed because the panel was pressed; the press is still to come.
    Expected,
    /// It came; its release is still to come.
    Pressed,
}

impl Dismiss {
    /// Whether this input belongs to the dismissing click.
    pub fn eats(&mut self, input: &Input) -> bool {
        match (&*self, input) {
            (Dismiss::Expected, Input::Down { button: Button::Left, .. }) => *self = Dismiss::Pressed,
            (Dismiss::Pressed, Input::Click { button: Button::Left, .. }) => *self = Dismiss::None,
            // Another press: the dismissing one never became a click.
            (Dismiss::Expected | Dismiss::Pressed, Input::Down { .. }) => {
                *self = Dismiss::None;
                return false;
            }
            _ => return false,
        }
        true
    }
}

pub fn handle(v: &mut View, keys: &mut Keys, input: &Input, now: Instant, boost: &dyn Fn(&str) -> i32) -> Act {
    match *input {
        Input::Hover(_) => Act::Redraw,
        Input::Wheel { delta, .. } => {
            v.scroll_by(-delta * 3.0 * ROW);
            Act::Redraw
        }
        // Pressing anywhere else takes the question back.
        Input::Down { id, .. } if v.confirm.is_some_and(|p| id != Some(button_id(p))) => {
            v.confirm = None;
            Act::Redraw
        }
        Input::Click { id, button, x, y, .. } => match (focus_of(id), button) {
            (Some(Focus::Button(p)), Button::Left) => {
                v.focus = Some(Focus::Button(p));
                press(v, keys, p, now)
            }
            (Some(on), Button::Left | Button::Right) => match v.app_at(on) {
                Some(app) if button == Button::Left => Act::Launch { app, admin: false },
                Some(app) => {
                    v.focus = Some(on);
                    Act::Menu { on, app, at: Some((x, y)) }
                }
                None => Act::Nothing,
            },
            _ => Act::Nothing,
        },
        Input::Char(_) => edit(v, keys, input, boost),
        Input::Key { vk, ctrl, shift, alt } => key(v, keys, (vk, ctrl, shift, alt), input, now, boost),
        _ => Act::Nothing,
    }
}

fn key(
    v: &mut View,
    keys: &mut Keys,
    (vk, ctrl, shift, alt): (u16, bool, bool, bool),
    input: &Input,
    now: Instant,
    boost: &dyn Fn(&str) -> i32,
) -> Act {
    let in_list = matches!(v.focus, Some(Focus::Row(_)));
    let elsewhere = matches!(v.focus, Some(Focus::Pinned(_) | Focus::Button(_)));
    let typed = !v.query.is_empty();
    let towards = match vk {
        ESC => return escape(v),
        F4 if alt => return Act::Close,
        ENTER => return enter(v, keys, ctrl, now),
        APPS => return menu(v),
        F10 if shift => return menu(v),
        TAB if shift => Step::Previous,
        TAB => Step::Next,
        UP => Step::Up,
        DOWN => Step::Down,
        PAGE_UP => Step::PageUp,
        PAGE_DOWN => Step::PageDown,
        // With text in the field these belong to the caret, unless the grid or footer has the focus.
        LEFT if elsewhere || !typed => Step::Left,
        RIGHT if elsewhere || !typed => Step::Right,
        HOME if (in_list || elsewhere || !typed) && !ctrl && !shift => Step::Home,
        END if (in_list || elsewhere || !typed) && !ctrl && !shift => Step::End,
        LEFT | RIGHT | HOME | END | BACK => return edit(v, keys, input, boost),
        _ => return edit(v, keys, input, boost),
    };
    v.focus = step(v.focus, towards, v.shape(), &mut keys.column);
    if v.confirm.is_some_and(|p| v.focus != Some(Focus::Button(p))) {
        v.confirm = None;
    }
    v.reveal();
    Act::Redraw
}

/// Hands the key to the search field, and searches again if the text changed.
fn edit(v: &mut View, keys: &mut Keys, input: &Input, boost: &dyn Fn(&str) -> i32) -> Act {
    let before = v.query.text();
    if !v.query.input(input) {
        return Act::Nothing;
    }
    if v.query.text() != before {
        keys.column = 0;
        v.confirm = None;
        v.scroll = 0.0;
        search_again(v, boost);
    }
    Act::Redraw
}

/// The results for the text in the field, with the best one selected.
pub fn search_again(v: &mut View, boost: &dyn Fn(&str) -> i32) {
    v.found = search(&v.apps, &v.query.text(), boost);
    v.focus = (!v.found.is_empty()).then_some(Focus::Row(0));
}

fn escape(v: &mut View) -> Act {
    if v.confirm.take().is_some() {
    } else if !v.query.is_empty() {
        v.query.clear();
        v.found.clear();
        v.focus = None;
        v.scroll = 0.0;
    } else {
        return Act::Close;
    }
    Act::Redraw
}

fn enter(v: &mut View, keys: &mut Keys, admin: bool, now: Instant) -> Act {
    match v.focus {
        Some(Focus::Button(p)) => {
            if keys.enter_held && v.confirm == Some(p) {
                return Act::Nothing;
            }
            let act = press(v, keys, p, now);
            keys.enter_held = v.confirm == Some(p);
            act
        }
        Some(on) => v.app_at(on).map_or(Act::Nothing, |app| Act::Launch { app, admin }),
        None => Act::Nothing,
    }
}

fn menu(v: &View) -> Act {
    let on = v.focus.and_then(|on| v.app_at(on).map(|app| Act::Menu { on, app, at: None }));
    on.unwrap_or(Act::Nothing)
}

/// A power button was pressed. Restart and shut down ask first.
fn press(v: &mut View, keys: &mut Keys, p: Power, now: Instant) -> Act {
    if p.question().is_none() {
        v.confirm = None;
        return Act::Power(p);
    }
    if v.confirm == Some(p) {
        if keys.armed.is_some_and(|t| now.duration_since(t) >= THINK) {
            v.confirm = None;
            return Act::Power(p);
        }
        return Act::Nothing;
    }
    v.confirm = Some(p);
    keys.armed = Some(now);
    Act::Redraw
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{HEIGHT, WIDTH};
    use crate::model::{Entry, sort};
    use crate::view::{LISTED, PINNED};

    struct Panel {
        v: View,
        keys: Keys,
        now: Instant,
    }

    impl Panel {
        fn new() -> Panel {
            let names = ["Alpha", "Beta", "Gamma", "Calculator", "Calendar", "Paint", "Notepad"];
            let mut apps: Vec<Entry> = (0..40).map(|i| Entry::new(format!("z{i}"), format!("Zed {i:02}"))).collect();
            apps.extend(names.iter().map(|n| Entry::new(*n, *n)));
            sort(&mut apps);
            let pins = (0..8).collect();
            let v = View { width: WIDTH, height: HEIGHT, apps, pins, ..Default::default() };
            Panel { v, keys: Keys::default(), now: Instant::now() }
        }
        fn send(&mut self, input: Input) -> Act {
            handle(&mut self.v, &mut self.keys, &input, self.now, &|_| 0)
        }
        fn key(&mut self, vk: u16) -> Act {
            self.send(Input::Key { vk, ctrl: false, shift: false, alt: false })
        }
        fn typed(&mut self, text: &str) {
            text.chars().for_each(|c| assert_eq!(self.send(Input::Char(c)), Act::Redraw));
        }
        fn name(&self, act: Act) -> &str {
            match act {
                Act::Launch { app, .. } => &self.v.apps[app].name,
                _ => panic!("{act:?} is not a launch"),
            }
        }
        fn later(&mut self) {
            self.now += THINK;
        }
    }

    #[test]
    fn typing_filters_and_enter_opens_the_first() {
        let mut p = Panel::new();
        p.typed("cal");
        assert!(p.v.searching());
        assert_eq!(p.v.rows(), 2);
        let act = p.key(ENTER);
        assert_eq!(p.name(act), "Calendar");
        p.key(DOWN);
        let act = p.send(Input::Key { vk: ENTER, ctrl: true, shift: false, alt: false });
        assert!(matches!(act, Act::Launch { admin: true, .. }));
        assert_eq!(p.name(act), "Calculator");
        p.typed("zzz");
        assert_eq!((p.v.rows(), p.v.focus), (0, None));
        assert_eq!(p.key(ENTER), Act::Nothing);
    }

    #[test]
    fn escape_clears_then_closes() {
        let mut p = Panel::new();
        p.typed("a");
        assert_eq!(p.key(ESC), Act::Redraw);
        assert!(!p.v.searching() && p.v.focus.is_none() && p.v.query.is_empty());
        assert_eq!(p.key(ESC), Act::Close);
    }

    #[test]
    fn editing_keys_reach_the_field() {
        let mut p = Panel::new();
        p.typed("cax");
        assert_eq!(p.v.rows(), 0);
        p.key(BACK);
        assert_eq!((p.v.query.text().as_str(), p.v.rows()), ("ca", 2));
        // Left moves the caret while searching, and the selection stays.
        p.key(LEFT);
        assert_eq!(p.v.focus, Some(Focus::Row(0)));
        p.typed("l");
        assert_eq!(p.v.query.text(), "cla");
    }

    #[test]
    fn arrows_walk_the_panel_and_scroll_the_list() {
        let mut p = Panel::new();
        p.key(DOWN);
        assert_eq!(p.v.focus, Some(Focus::Pinned(0)));
        p.key(RIGHT);
        p.key(DOWN);
        p.key(DOWN);
        assert_eq!(p.v.focus, Some(Focus::Row(0)));
        p.key(END);
        assert_eq!(p.v.focus, Some(Focus::Row(46)));
        assert!(p.v.scroll > 0.0);
        p.key(HOME);
        assert_eq!((p.v.focus, p.v.scroll), (Some(Focus::Row(0)), 0.0));
        p.key(PAGE_DOWN);
        assert!(matches!(p.v.focus, Some(Focus::Row(i)) if i > 2));
        p.send(Input::Wheel { id: None, delta: -100.0 });
        assert!(p.v.scroll > 500.0);
        p.send(Input::Wheel { id: None, delta: 100.0 });
        assert_eq!(p.v.scroll, 0.0);
    }

    #[test]
    fn restart_and_shut_down_ask_first() {
        let mut p = Panel::new();
        let click = |p: &mut Panel, power| {
            let id = button_id(power);
            p.send(Input::Down { id: Some(id), button: Button::Left, x: 0.0, y: 0.0 });
            p.send(Input::Click { id, button: Button::Left, x: 0.0, y: 0.0, double: false })
        };
        assert_eq!(click(&mut p, Power::Lock), Act::Power(Power::Lock));
        assert_eq!(click(&mut p, Power::ShutDown), Act::Redraw);
        assert_eq!(click(&mut p, Power::ShutDown), Act::Nothing, "a double click is not an answer");
        p.later();
        assert_eq!(click(&mut p, Power::ShutDown), Act::Power(Power::ShutDown));

        // Anything else takes the question back.
        click(&mut p, Power::Restart);
        p.later();
        p.send(Input::Down { id: None, button: Button::Left, x: 0.0, y: 0.0 });
        assert_eq!(p.v.confirm, None);
        click(&mut p, Power::Restart);
        assert_eq!(p.key(ESC), Act::Redraw);
        assert_eq!(p.v.confirm, None);
        click(&mut p, Power::Restart);
        p.typed("a");
        assert_eq!(p.v.confirm, None);
        p.key(ESC);
        click(&mut p, Power::Restart);
        p.later();
        p.key(RIGHT);
        assert_eq!(p.v.confirm, None);
        assert_eq!(click(&mut p, Power::Restart), Act::Redraw, "asks again");
        click(&mut p, Power::ShutDown);
        assert_eq!(p.v.confirm, Some(Power::ShutDown), "only one question at a time");
    }

    #[test]
    fn a_held_enter_does_not_confirm() {
        let mut p = Panel::new();
        p.key(UP);
        p.key(RIGHT);
        p.key(RIGHT);
        assert_eq!(p.v.focus, Some(Focus::Button(Power::Restart)));
        assert_eq!(p.key(ENTER), Act::Redraw);
        for _ in 0..5 {
            p.later();
            assert_eq!(p.key(ENTER), Act::Nothing);
        }
        p.keys.enter_held = false;
        assert_eq!(p.key(ENTER), Act::Power(Power::Restart));
    }

    #[test]
    fn the_click_that_dismisses_the_menu_does_nothing_else() {
        let down = |button| Input::Down { id: Some(PINNED), button, x: 0.0, y: 0.0 };
        let click = Input::Click { id: PINNED, button: Button::Left, x: 0.0, y: 0.0, double: false };
        let mut d = Dismiss::Expected;
        assert!(d.eats(&down(Button::Left)));
        assert!(!d.eats(&Input::Hover(None)));
        assert!(d.eats(&click));
        assert!(!d.eats(&down(Button::Left)) && !d.eats(&click), "only the one");
        // Dragged off, so no click came: the next press is a fresh one.
        let mut d = Dismiss::Expected;
        d.eats(&down(Button::Left));
        assert!(!d.eats(&down(Button::Left)) && !d.eats(&click));
        // A right click on another app still opens its menu.
        let mut d = Dismiss::Expected;
        assert!(!d.eats(&down(Button::Right)));
        assert_eq!(d, Dismiss::None);
    }

    #[test]
    fn clicks_open_apps_and_menus() {
        let mut p = Panel::new();
        let at = |id, button| Input::Click { id, button, x: 3.0, y: 4.0, double: false };
        let act = p.send(at(PINNED + 1, Button::Left));
        assert_eq!(p.name(act), "Beta");
        let act = p.send(at(LISTED + 4, Button::Right));
        assert!(matches!(act, Act::Menu { on: Focus::Row(4), app: 4, at: Some((3.0, 4.0)) }), "{act:?}");
        assert_eq!(p.v.focus, Some(Focus::Row(4)));
        assert_eq!(p.send(at(LISTED + 999, Button::Left)), Act::Nothing);
        assert_eq!(p.send(at(PINNED, Button::Middle)), Act::Nothing);
        assert!(matches!(p.key(APPS), Act::Menu { at: None, .. }));
        p.key(ESC);
        p.typed("q");
        assert_eq!(p.key(APPS), Act::Nothing);
    }
}
