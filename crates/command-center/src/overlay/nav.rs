//! Which page is open, and what modules have been told about it.
//!
//! A module hears `Opened` when its page comes on screen and `Closed` when it leaves, always in pairs. Every
//! change goes through [`Nav`], which answers with what has to be said.

use cc_core::{Id, Input, Page, PageInput, Section};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Modules,
    Settings,
    /// A module's page.
    Page(&'static str),
}

/// The modules' pages that exist right now.
pub type Pages = [(&'static str, Section)];

/// What to tell which page, in this order.
pub type Told = Vec<(&'static str, PageInput)>;

#[derive(Default)]
pub struct Nav {
    open: bool,
    /// The tab chosen last, also while closed.
    tab: Option<Tab>,
    /// The page that heard `Opened` and not yet `Closed`.
    shown: Option<&'static str>,
}

impl Nav {
    pub fn tab(&self) -> Tab {
        self.tab.unwrap_or(Tab::Modules)
    }

    /// The module page that is on screen.
    pub fn shown(&self) -> Option<&'static str> {
        self.shown
    }

    /// Opens at `wanted`. Without one, where it was last; the first time at the first game.
    pub fn open(&mut self, wanted: Option<Tab>, pages: &Pages) -> Told {
        let last = self.tab.filter(|&tab| exists(tab, pages));
        let game = || pages.iter().find(|(_, section)| *section == Section::Games).map(|&(id, _)| Tab::Page(id));
        let tab = wanted.or(last).or_else(game).unwrap_or(Tab::Modules);
        self.open = true;
        self.go(tab, pages)
    }

    pub fn go(&mut self, tab: Tab, pages: &Pages) -> Told {
        self.tab = Some(if exists(tab, pages) { tab } else { Tab::Modules });
        self.tell()
    }

    pub fn close(&mut self) -> Told {
        self.open = false;
        self.tell()
    }

    /// Pages came or went. While closed the choice stays, as its page may be back before the next opening.
    pub fn pages_changed(&mut self, pages: &Pages) -> Told {
        if self.open { self.go(self.tab(), pages) } else { Vec::new() }
    }

    fn tell(&mut self) -> Told {
        let now = match self.tab {
            Some(Tab::Page(id)) if self.open => Some(id),
            _ => None,
        };
        if now == self.shown {
            return Vec::new();
        }
        let before = std::mem::replace(&mut self.shown, now);
        let closed = before.map(|id| (id, PageInput::Closed));
        closed.into_iter().chain(now.map(|id| (id, PageInput::Opened))).collect()
    }
}

fn exists(tab: Tab, pages: &Pages) -> bool {
    match tab {
        Tab::Page(wanted) => pages.iter().any(|&(id, _)| id == wanted),
        Tab::Modules | Tab::Settings => true,
    }
}

/// Whether the open page hears about an input: everything but hovering and what happens on the overlay's own
/// parts.
pub fn for_page(input: &Input) -> bool {
    let ours = |id: Id| id >= Page::OVERLAY_IDS;
    match *input {
        // The overlay does not follow the pointer.
        Input::Hover(_) | Input::Move { .. } | Input::Up { .. } | Input::Covered(_) => false,
        Input::Down { id, .. } | Input::Wheel { id, .. } => !id.is_some_and(ours),
        Input::Click { id, .. } | Input::Drag { id, .. } | Input::Dropped { id } => !ours(id),
        Input::Key { .. } | Input::Char(_) | Input::Blur => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PageInput::{Closed, Opened};
    use cc_core::Button;

    const GAME: (&str, Section) = ("game", Section::Games);
    const MUSIC: (&str, Section) = ("music", Section::Program);
    const ALL: &Pages = &[MUSIC, GAME];

    #[test]
    fn opens_on_the_first_game_or_on_modules() {
        let mut nav = Nav::default();
        assert_eq!(nav.open(None, ALL), [("game", Opened)]);
        assert_eq!(nav.tab(), Tab::Page("game"));

        let mut nav = Nav::default();
        assert_eq!(nav.open(None, &[MUSIC]), []);
        assert_eq!(nav.tab(), Tab::Modules);
    }

    #[test]
    fn switching_and_closing_pair_up() {
        let mut nav = Nav::default();
        nav.open(None, ALL);
        assert_eq!(nav.go(Tab::Page("music"), ALL), [("game", Closed), ("music", Opened)]);
        assert_eq!(nav.go(Tab::Page("music"), ALL), [], "already there");
        assert_eq!(nav.go(Tab::Settings, ALL), [("music", Closed)]);
        assert_eq!(nav.go(Tab::Page("game"), ALL), [("game", Opened)]);
        assert_eq!(nav.close(), [("game", Closed)]);
        assert_eq!(nav.close(), [], "closing twice says it once");
        assert_eq!(nav.shown(), None);
    }

    #[test]
    fn opens_where_it_was_last() {
        let mut nav = Nav::default();
        nav.open(None, ALL);
        nav.go(Tab::Settings, ALL);
        nav.close();
        assert_eq!(nav.open(None, ALL), []);
        assert_eq!(nav.tab(), Tab::Settings);

        nav.go(Tab::Page("music"), ALL);
        nav.close();
        assert_eq!(nav.pages_changed(&[GAME]), [], "nothing is on screen");
        assert_eq!(nav.open(None, ALL), [("music", Opened)], "it was back in time");
        nav.close();
        assert_eq!(nav.open(None, &[GAME]), [("game", Opened)], "gone, so the first game");
    }

    #[test]
    fn asked_for_a_page() {
        let mut nav = Nav::default();
        assert_eq!(nav.open(Some(Tab::Page("music")), ALL), [("music", Opened)]);
        nav.close();
        assert_eq!(nav.open(Some(Tab::Page("nobody's")), ALL), []);
        assert_eq!(nav.tab(), Tab::Modules);
    }

    #[test]
    fn a_page_that_vanishes_gives_way_to_modules() {
        let mut nav = Nav::default();
        nav.open(None, ALL);
        assert_eq!(nav.pages_changed(ALL), []);
        assert_eq!(nav.pages_changed(&[MUSIC]), [("game", Closed)]);
        assert_eq!(nav.tab(), Tab::Modules);
        assert_eq!(nav.pages_changed(ALL), [], "it stays there when the page returns");
        assert_eq!(nav.close(), []);
    }

    /// Any sequence of everything that can happen keeps `Opened` and `Closed` in pairs.
    #[test]
    fn always_in_pairs() {
        const SETS: [&Pages; 3] = [ALL, &[GAME], &[]];
        const TABS: [Tab; 4] = [Tab::Modules, Tab::Settings, Tab::Page("game"), Tab::Page("music")];
        let mut nav = Nav::default();
        let mut on_screen: Option<&str> = None;
        let mut seed = 1u32;
        let mut pages = ALL;
        for _ in 0..5000 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let pick = (seed >> 16) as usize;
            let told = match pick % 5 {
                0 => nav.open(None, pages),
                1 => nav.open(Some(TABS[pick / 5 % 4]), pages),
                2 if nav.open => nav.go(TABS[pick / 5 % 4], pages),
                3 => nav.close(),
                _ => {
                    pages = SETS[pick / 5 % 3];
                    nav.pages_changed(pages)
                }
            };
            for (id, input) in told {
                match input {
                    Opened => assert_eq!(on_screen.replace(id), None, "two pages at once"),
                    Closed => assert_eq!(on_screen.take(), Some(id), "closed without being open"),
                    PageInput::Input(_) => panic!("not Nav's to send"),
                }
            }
            assert_eq!(on_screen, nav.shown());
            if let Some(id) = on_screen {
                assert!(nav.open && exists(Tab::Page(id), pages));
            }
        }
    }

    #[test]
    fn pages_hear_all_but_hover_and_our_own() {
        let ours = Page::OVERLAY_IDS + 1;
        let (button, x, y) = (Button::Left, 0.0, 0.0);
        let down = |id| Input::Down { id, button, x, y };
        let click = |id| Input::Click { id, button, x, y, double: false };
        for input in [down(None), down(Some(1)), click(1), Input::Drag { id: 1, x, y }] {
            assert!(for_page(&input), "{input:?}");
        }
        for input in [Input::Wheel { id: None, delta: 1.0 }, Input::Char('a'), Input::Blur] {
            assert!(for_page(&input), "{input:?}");
        }
        assert!(for_page(&Input::Dropped { id: 1 }));
        for input in [down(Some(ours)), click(ours), Input::Drag { id: ours, x, y }, Input::Dropped { id: ours }] {
            assert!(!for_page(&input), "{input:?}");
        }
        assert!(!for_page(&Input::Wheel { id: Some(ours), delta: 1.0 }));
        assert!(!for_page(&Input::Hover(Some(1))));
    }
}
