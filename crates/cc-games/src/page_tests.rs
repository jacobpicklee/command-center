//! A whole page without anything behind it: no worker runs, and the tests give the answers.

use super::*;
use crate::form::Kind;
use cc_core::App;
use cc_play::{GAMES, GameFile};
use std::path::PathBuf;

fn no<T>() -> cc_play::Result<T> {
    Err(Error::Failed("only a test".into()))
}

fn game() -> String {
    GAMES[0].id().into()
}

/// With a config of its own.
struct Bench {
    page: GamePage,
    path: PathBuf,
    _app: App,
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Bench {
    fn new(test: &str, accounts: &[&str]) -> Bench {
        let path = std::env::temp_dir().join(format!("cc-games-{test}-{}.toml", std::process::id()));
        let app = App::with_config(&[], |_| {}, path.clone()).unwrap();
        let mut page = GamePage::new(&app.ctx(), 0, GAMES[0]);
        page.change(|games| {
            for name in accounts {
                lists::add_account(games, GameAccount { game: game(), name: name.to_string(), slot: None });
            }
        });
        page.show();
        Bench { page, path, _app: app }
    }
    fn click(&mut self, id: Id) {
        let click = Input::Click { id, button: Button::Left, x: 0.0, y: 0.0, double: false };
        self.page.input(PageInput::Input(click));
    }
    fn key(&mut self, vk: u16) {
        self.page.input(PageInput::Input(Input::Key { vk, ctrl: false, shift: false, alt: false }));
    }
    fn write(&mut self, text: &str) {
        text.chars().for_each(|c| self.page.input(PageInput::Input(Input::Char(c))));
    }
    fn form(&self) -> Option<&Form> {
        match &self.page.sheet {
            Sheet::Form(form) => Some(form),
            _ => None,
        }
    }
    /// What the overlay got last.
    fn listed(&self) -> Page {
        self.page.ctx.pages().pop().expect("a page")
    }
    /// The check that goes on finds so many files to update.
    fn checked(&mut self, outdated: usize) {
        let Work::Checking { serial, .. } = *self.page.flow.work() else { panic!("no check") };
        let file = GameFile { path: "a".into(), sha1: [0; 20], url: String::new() };
        let check = Check { files: 9, outdated: vec![file; outdated], bytes: 1 };
        self.page.news(News::Checked(serial, Look { installed: true, running: false, result: Ok(check) }));
    }
}

/// The widget as `cc-widgets` would get it.
impl Bench {
    fn widget(&self) -> widget::View {
        assert_eq!(self.page.ctx.widgets().len(), 1);
        (*self.page.widget.as_ref().expect("a widget").0).clone()
    }
    fn on_widget(&mut self, id: Id) {
        let click = Input::Click { id, button: Button::Left, x: 0.0, y: 0.0, double: false };
        self.page.widget_input(WidgetInput::Input(click));
    }
}

#[test]
fn the_widget_asks_nobody_until_it_is_clicked() {
    let mut b = Bench::new("widget-quiet", &["A", "B"]);
    b.page.widget_input(WidgetInput::Shown { scale: 1.0 });
    assert_eq!(b.widget().accounts.len(), 2);
    assert!(matches!(b.page.flow.work(), Work::Nothing) && b.page.flow.status().is_none());
    b.on_widget(view::CHECK_AGAIN);
    assert_eq!(b.widget().status, "Checking files");
    b.page.input(PageInput::Opened);
    b.page.input(PageInput::Closed);
    assert!(!b.page.stop.load(Relaxed), "the widget still shows this check");
    b.checked(0);
    assert_eq!(b.widget().status, "Up to date");
}

#[test]
fn playing_and_updating_on_the_widget() {
    let mut b = Bench::new("widget-play", &["A", "B"]);
    b.page.change(|games| {
        lists::save_group(
            games,
            None,
            GameGroup { game: game(), name: "Both".into(), accounts: vec!["A".into(), "B".into()] },
        )
    });
    b.page.widget_input(WidgetInput::Shown { scale: 1.0 });
    b.on_widget(view::GROUP_PLAY);
    b.checked(2);
    let Work::Updating { serial, .. } = *b.page.flow.work() else { panic!("playing updates first") };
    let step = Progress::Downloading { done: 0, of: 2, bytes: 1, of_bytes: 2 };
    b.page.news(News::Progress(serial, step));
    assert_eq!(b.widget().card.unwrap().bar, Some(0.5), "also while the page is closed");
    b.on_widget(view::ACCOUNT_PLAY + 1);
    assert_eq!(b.page.flow.doing("B"), Doing::Nothing, "taken back");

    b.page.widget_input(WidgetInput::Hidden);
    let before = b.widget();
    b.page.news(News::Updated(serial, Updated::Done));
    assert_eq!(b.widget(), before, "covered, so it is not drawn");
    b.page.widget_input(WidgetInput::Shown { scale: 1.0 });
    assert_eq!((b.widget().accounts[0].doing, b.widget().card), (Doing::Starting, None));
    b.on_widget(view::ACCOUNT_PLAY + 9);
    b.on_widget(view::GROUP_PLAY + 9);
}

#[test]
fn the_widget_leads_to_the_forms() {
    let mut b = Bench::new("widget-forms", &["A"]);
    b.page.widget_input(WidgetInput::Shown { scale: 1.0 });
    b.on_widget(view::CHECK_AGAIN);
    let Work::Checking { serial, .. } = *b.page.flow.work() else { panic!() };
    let look = Look { installed: true, running: false, result: Err(Error::SignedOut) };
    b.page.news(News::Checked(serial, look));
    assert_eq!(b.widget().accounts[0].doing, Doing::SignedOut);
    b.on_widget(view::ACCOUNT_PLAY);
    assert_eq!(b.form().unwrap().kind, Kind::SignIn("A".into()));
    b.key(ESC);
    b.on_widget(view::ADD_ACCOUNT);
    assert_eq!(b.form().unwrap().kind, Kind::NewAccount);
}

const TAB: u16 = 0x09;
const ENTER: u16 = 0x0D;

#[test]
fn adding_an_account() {
    let mut b = Bench::new("add", &[]);
    b.page.input(PageInput::Opened);
    assert!(!b.listed().keeps_esc);
    b.click(view::ADD_ACCOUNT);
    assert!(b.listed().keeps_esc);
    b.write("someone");
    b.key(TAB);
    b.write("secret");
    b.key(ENTER);
    let form = b.form().unwrap();
    assert!(form.busy.is_some() && form.password.is_empty());
    let account = GameAccount { game: game(), name: "someone".into(), slot: Some(0) };
    let answer = |form, result| News::SignedIn { form, account: account.clone(), new: true, result };
    b.page.news(answer(99, no()));
    assert!(b.form().unwrap().busy.is_some(), "an answer to something else");
    b.page.news(answer(1, no()));
    assert_eq!(b.form().unwrap().error, "only a test");
    assert!(b.page.accounts().is_empty());

    // The user leaves before the second answer, and begins another one.
    b.write("secret");
    b.key(ENTER);
    b.key(ESC);
    assert!(b.form().is_none());
    b.click(view::ADD_ACCOUNT);
    b.page.news(answer(2, Ok(())));
    assert_eq!(b.page.accounts(), [account], "it is signed in, so it belongs in the list");
    assert!(b.form().is_some());
    assert!(matches!(b.page.flow.work(), Work::Checking { .. }), "now there is somebody to check for");
}

#[test]
fn closing_the_page_drops_the_password_and_the_icon() {
    let mut b = Bench::new("close", &["A"]);
    b.page.news(News::Icon(Some(Image { w: 64, h: 64, bgra: vec![255; 64 * 64 * 4] })));
    assert!(matches!(b.listed().icon, PageIcon::Picture(_)));
    b.page.input(PageInput::Opened);
    assert!(b.page.main().unwrap().icon.is_some());
    b.click(view::ADD_ACCOUNT);
    b.write("someone");
    b.key(TAB);
    b.write("secret");
    b.page.input(PageInput::Closed);
    let Body::Form { form, .. } = &b.page.shown.as_ref().unwrap().body else { panic!() };
    assert_eq!((form.user.text().as_str(), form.password.is_empty()), ("someone", true));
    b.page.input(PageInput::Opened);
    b.key(ESC);
    b.page.input(PageInput::Closed);
    assert!(b.page.main().unwrap().icon.is_none() && b.page.icon.is_none());
}

#[test]
fn names_and_groups() {
    let mut b = Bench::new("names", &["A", "B", "C"]);
    b.click(view::NEW_GROUP);
    b.write("Both");
    b.click(view::PICK + 2);
    b.click(view::PICK);
    b.key(ENTER);
    assert!(b.form().is_none());
    assert_eq!(b.page.groups()[0].accounts, ["C", "A"]);

    b.click(view::ACCOUNT);
    assert_eq!(b.form().unwrap().kind, Kind::Account("A".into()));
    b.write("x");
    b.click(view::SLOT + 1);
    b.key(ENTER);
    let to = GameAccount { game: game(), name: "Ax".into(), slot: Some(1) };
    b.page.news(News::Renamed { form: 1, from: "A".into(), to: to.clone(), result: Ok(()) });
    assert!(b.form().is_none());
    assert_eq!((&b.page.accounts()[0], &b.page.groups()[0].accounts[1]), (&to, &"Ax".to_string()));

    // Only the case: nothing to wait for.
    b.click(view::ACCOUNT + 1);
    b.key(0x08);
    b.write("b");
    b.key(ENTER);
    assert!(b.form().is_none());
    assert_eq!(b.page.account_names(), ["Ax", "b", "C"]);

    b.click(view::ACCOUNT + 2);
    b.click(view::REMOVE);
    b.click(view::REMOVE);
    b.page.news(News::Removed { form: 2, name: "C".into(), result: Ok(()) });
    assert_eq!(b.page.account_names(), ["Ax", "b"]);
    assert_eq!(b.page.groups()[0].accounts, ["Ax"]);
    b.click(view::GROUP);
    b.click(view::REMOVE);
    b.click(view::REMOVE);
    assert!(b.page.groups().is_empty());
}

#[test]
fn marks_stopping_and_dropping() {
    let mut b = Bench::new("marks", &["A", "B"]);
    b.page.input(PageInput::Opened);
    let first = b.page.stop.clone();
    b.page.input(PageInput::Closed);
    assert!(first.load(Relaxed), "nobody waits for this check");
    b.page.input(PageInput::Opened);
    b.checked(3);
    b.click(view::CARD);
    b.page.input(PageInput::Closed);
    assert_eq!(b.listed().mark, Some(ACCENT));
    let update = b.page.stop.clone();
    assert!(!update.load(Relaxed), "an update goes on");
    let Work::Updating { serial, .. } = *b.page.flow.work() else { panic!() };
    b.page.news(News::Updated(serial, Updated::Done));
    assert_eq!(b.listed().mark, None);

    b.page.input(PageInput::Opened);
    b.checked(0);
    b.click(view::ACCOUNT_PLAY);
    assert_eq!(b.page.flow.doing("A"), Doing::Starting);
    // After the update came one check, and then this start.
    let serial = serial + 2;
    // This process has no window, so nothing is placed.
    b.page.flow.started(serial, Ok(std::process::id()));
    b.page.carry_out();
    assert_eq!((b.listed().mark, b.page.placing.len()), (Some(GREEN), 1));
    b.page.news(News::Window(serial, Moved { hwnd: 0, by_user: true }));
    assert!(b.page.placing.is_empty(), "the user has it now");
    b.page.news(News::Ended(serial));
    assert_eq!(b.listed().mark, None);

    let last = b.page.stop.clone();
    drop(b);
    assert!(last.load(Relaxed));
}
