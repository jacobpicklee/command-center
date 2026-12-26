//! The widget without anything behind it: no worker runs, and the tests give the answers.

use super::*;
use cc_core::App;
use std::path::PathBuf;

struct Bench {
    panel: Panel,
    path: PathBuf,
    app: App,
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Bench {
    fn new(test: &str) -> Bench {
        let path = std::env::temp_dir().join(format!("cc-games-wow-{test}-{}.toml", std::process::id()));
        let app = App::with_config(&[], |_| {}, path.clone()).unwrap();
        let panel = Panel::new(&app.ctx(), 1);
        Bench { panel, path, app }
    }
    fn found(test: &str) -> Bench {
        let mut b = Bench::new(test);
        b.panel.news(News::Found(Install::default(), Wow::ALL.to_vec(), None));
        b.panel.input(WidgetInput::Shown { scale: 1.0 });
        b
    }
    fn click(&mut self, id: Id) {
        let click = Input::Click { id, button: Button::Left, x: 0.0, y: 0.0, double: false };
        self.panel.input(WidgetInput::Input(click));
    }
    /// The look that goes on finds nothing.
    fn looked(&mut self, wants: Wants) {
        assert!(self.panel.looking);
        self.panel.news(News::Looked(wants, Some(Seen::default()), None));
    }
    fn rows(&self) -> Vec<Row> {
        self.panel.shown.as_ref().unwrap().rows.iter().map(|(_, row)| *row).collect()
    }
}

#[test]
fn without_the_game_there_is_no_widget() {
    let mut b = Bench::new("none");
    b.panel.news(News::Nothing);
    b.panel.look();
    assert!(b.app.ctx().widgets().is_empty() && !b.panel.looking);
}

#[test]
fn an_older_look_does_not_answer_a_click() {
    let mut b = Bench::found("older");
    assert_eq!(b.app.ctx().widgets().len(), 1);
    let nothing = (false, None);
    b.click(view::PLAY);
    assert_eq!(b.rows(), [Row::Busy(flow::Step::Looking), Row::Blocked("")]);
    b.panel.news(News::Newest(Wow::Forever, None));
    b.looked(nothing);
    assert!(b.panel.looking, "looks again, now at Battle.net too");
    assert_eq!(b.rows()[0], Row::Busy(flow::Step::Looking));
    b.looked((true, Some(Wow::Forever)));
    assert_eq!(b.rows()[0], Row::Busy(flow::Step::SigningIn));
    assert!(!b.panel.looking, "the timer goes on");
    b.click(view::PLAY);
    assert_eq!(b.rows(), [Row::Play; 2], "cancelled");
}

#[test]
fn trouble_shows_until_it_is_dismissed() {
    let mut b = Bench::found("trouble");
    b.click(view::PLAY + 1);
    b.panel.news(News::Failed("Cannot start Battle.net".into()));
    let shown = |b: &Bench| b.panel.shown.as_ref().unwrap().card.is_some();
    assert!(shown(&b));
    b.panel.input(WidgetInput::Hidden);
    b.click(CARD);
    assert!(shown(&b), "covered, so it is not drawn");
    b.panel.input(WidgetInput::Shown { scale: 1.0 });
    assert!(!shown(&b));
    b.click(view::PLAY + 9);
    assert_eq!(b.rows(), [Row::Play; 2]);
}

mod addons {
    use super::*;
    use crate::wow::addons::{Busy, Said};
    use cc_core::Page;
    use cc_play::addons::{Checked, State};

    fn page_input(b: &mut Bench, input: Input) {
        b.panel.page(PageInput::Input(input));
    }
    fn page_click(b: &mut Bench, id: Id) {
        page_input(b, Input::Click { id, button: Button::Left, x: 0.0, y: 0.0, double: false });
    }
    fn write(b: &mut Bench, text: &str) {
        text.chars().for_each(|c| page_input(b, Input::Char(c)));
    }
    fn enter(b: &mut Bench) {
        page_input(b, Input::Key { vk: 0x0D, ctrl: false, shift: false, alt: false });
    }
    fn page(b: &Bench) -> Page {
        b.app.ctx().pages().pop().unwrap()
    }
    fn line(b: &Bench) -> line::Line {
        b.panel.shown.as_ref().unwrap().line.clone().unwrap()
    }
    fn say(b: &mut Bench, said: Said) {
        b.panel.news(News::Addons(said));
    }
    fn busy(b: &Bench) -> Option<Busy> {
        b.panel.shop.as_ref().unwrap().addons.busy().cloned()
    }

    #[test]
    fn from_the_key_to_updates() {
        let mut b = Bench::found("addons");
        say(&mut b, Said::HasKey(false));
        assert_eq!(line(&b).end, Some((line::Press::Page, "Set up")));
        b.panel.page(PageInput::Opened);
        write(&mut b, "invented");
        enter(&mut b);
        assert_eq!(busy(&b), Some(Busy::TryingKey));
        say(&mut b, Said::KeyTried(Ok(())));
        assert_eq!(line(&b).end, Some((line::Press::Check, "Check for updates")));

        b.click(view::ADDONS);
        assert_eq!((busy(&b), line(&b).end), (Some(Busy::Checking), None));
        let new = |id| Checked { id, name: "A".into(), state: State::Outdated("2".into()), missing: Vec::new() };
        say(&mut b, Said::Checked(vec![(Wow::Forever, Ok(vec![new(1), new(2)])), (Wow::Retail, Ok(vec![new(1)]))]));
        assert_eq!(b.panel.shown.as_ref().unwrap().about, ["2 addon updates", "1 addon update"]);
        b.click(view::ADDONS);
        let all = vec![(Wow::Forever, 1), (Wow::Forever, 2), (Wow::Retail, 1)];
        assert_eq!(busy(&b), Some(Busy::Updating { all, now: 0, stopping: false }));
        assert!(page(&b).mark.is_some());
        b.click(view::ADDONS);
        assert_eq!(line(&b).end, None, "stopping");
    }

    #[test]
    fn a_game_that_runs_keeps_its_addons() {
        let mut b = Bench::found("addons-running");
        say(&mut b, Said::HasKey(true));
        let new = Checked { id: 1, name: "A".into(), state: State::Outdated("2".into()), missing: Vec::new() };
        say(&mut b, Said::Checked(vec![(Wow::Forever, Ok(vec![new])), (Wow::Retail, Ok(vec![]))]));
        let kind = cc_play::wow::Kind::Game(Some(Wow::Forever));
        let game = Process { id: wow::Id::default(), kind, window: Some(1), hung: false };
        b.panel.news(News::Looked((false, None), Some(Seen { games: vec![game], ..Seen::default() }), None));
        assert_eq!(line(&b).end, None);
        b.panel.page(PageInput::Opened);
        page_click(&mut b, shop_view::UPDATE_ALL);
        page_click(&mut b, shop_view::DO);
        page_click(&mut b, shop_view::REMOVE);
        page_click(&mut b, shop_view::REMOVE);
        assert_eq!(busy(&b), None);
        b.looked((false, None));
    }

    #[test]
    fn removing_takes_two_clicks() {
        let mut b = Bench::found("addons-remove");
        say(&mut b, Said::HasKey(true));
        let one = |id| Checked { id, name: format!("A{id}"), state: State::Current, missing: Vec::new() };
        say(&mut b, Said::Checked(vec![(Wow::Forever, Ok(vec![one(1), one(2)]))]));
        b.panel.page(PageInput::Opened);
        page_click(&mut b, shop_view::REMOVE);
        page_click(&mut b, shop_view::REMOVE + 1);
        page_click(&mut b, shop_view::REMOVE);
        assert_eq!(busy(&b), None, "that were two different ones");
        write(&mut b, "a2");
        page_click(&mut b, shop_view::REMOVE);
        page_click(&mut b, shop_view::REMOVE);
        assert_eq!(busy(&b), Some(Busy::Removing(2)), "the one that shows");
        page_click(&mut b, shop_view::REMOVE + 9);
        assert!(page(&b).keeps_esc);
        b.panel.page(PageInput::Closed);
        assert!(!page(&b).keeps_esc);
    }
}
