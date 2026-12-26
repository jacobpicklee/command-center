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
