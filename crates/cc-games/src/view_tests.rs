use super::*;
use crate::flow::{Effect, Look as Checked};
use crate::form::Kind;
use cc_core::shot;
use cc_play::{Check, Error, GameFile, Status};

const WORDS: Words = Words { game: "Corporate Clash", character: "toon", most: 6 };

fn names(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("Account {i}")).collect()
}

fn accounts(n: usize) -> Vec<GameAccount> {
    names(n).into_iter().map(|name| GameAccount { game: "x".into(), name, slot: Some(0) }).collect()
}

fn groups(sizes: &[usize]) -> Vec<GameGroup> {
    let group = |&n: &usize| GameGroup { game: "x".into(), name: format!("G{n}"), accounts: names(n) };
    sizes.iter().map(group).collect()
}

/// Checked, with so many files to update.
fn flow(n: usize, outdated: usize, status: Status) -> Flow {
    let mut flow = Flow::new(names(n));
    flow.opened();
    for effect in flow.take_effects() {
        match effect {
            Effect::Status(serial) => flow.got_status(serial, Ok(status.clone())),
            Effect::Check { serial, .. } => {
                let file = GameFile { path: "a".into(), sha1: [0; 20], url: String::new() };
                let check = Check { files: 67, outdated: vec![file; outdated], bytes: 1 << 28 };
                flow.checked(serial, Checked { installed: true, running: false, result: Ok(check) }, Instant::now());
            }
            _ => {}
        }
    }
    flow
}

fn main_view(flow: &Flow, n: usize, sizes: &[usize], scroll: f32) -> View {
    let mut main = Main::new(flow, &accounts(n), &groups(sizes), WORDS, Instant::now());
    main.scroll = scroll;
    View { words: WORDS, body: Body::Main(Box::new(main)) }
}

fn form_view(form: Form, n: usize) -> View {
    View { words: WORDS, body: Body::Form { form: Box::new(form), accounts: names(n), locked: false } }
}

/// Draws it and checks that everything clickable is inside the page.
fn hits(view: &View) -> Vec<(Id, Rect)> {
    cc_base::keep_mta();
    let (w, h) = Page::OVERLAY;
    let (_, hits) = shot::render(w, h, 1.0, None, |c| paint(view, c)).unwrap();
    let area = Page::AREA;
    for (id, r) in &hits {
        assert!(*id < Page::OVERLAY_IDS);
        assert!(r.x >= area.x && r.right() <= area.right(), "{id}: {r:?}");
        assert!(r.y >= area.y && r.bottom() <= area.bottom(), "{id}: {r:?}");
    }
    hits
}

fn has(hits: &[(Id, Rect)], id: Id) -> bool {
    hits.iter().any(|(i, _)| *i == id)
}

#[test]
fn every_row_can_be_reached_by_scrolling() {
    let f = flow(30, 0, Status::default());
    let view = main_view(&f, 30, &[4, 2, 6], 0.0);
    let top = hits(&view);
    assert!(has(&top, GROUP_PLAY) && !has(&top, ACCOUNT_PLAY + 29));
    let most = max_scroll(&view);
    assert!(most > 0.0);
    let bottom = hits(&main_view(&f, 30, &[4, 2, 6], most));
    let last = bottom.iter().find(|(id, _)| *id == ACCOUNT_PLAY + 29).expect("the last row").1;
    assert!(last.h >= ROW - 1.0, "whole: {last:?}");
    assert!(has(&bottom, CHECK_AGAIN) && has(&bottom, MORE), "these stay");
    assert_eq!(max_scroll(&main_view(&f, 2, &[], 0.0)), 0.0);
}

#[test]
fn the_pictured_page_fits_without_scrolling() {
    // Four accounts, a group and a card.
    let f = flow(4, 5, Status::default());
    let view = main_view(&f, 4, &[4], 0.0);
    assert_eq!(max_scroll(&view), 0.0);
    let hits = hits(&view);
    assert!(has(&hits, CARD) && (0..4).all(|i| has(&hits, ACCOUNT_PLAY + i)));
}

#[test]
fn long_words_stay_inside() {
    let long = "A very long sentence that the server sends and that nobody has thought about. ".repeat(8);
    let status =
        Status { version: long.clone(), closed: Some(long.clone()), notice: Some(long.clone()), players: None };
    let mut f = flow(4, 5, status);
    f.update();
    let Some(Effect::Update { serial, .. }) = f.take_effects().pop() else { panic!() };
    f.updated(serial, crate::flow::Updated::Failed(Error::Failed(long.clone())), Instant::now());
    let view = main_view(&f, 4, &[4], 0.0);
    let Body::Main(main) = &view.body else { panic!() };
    assert!(Room::of(main).list.h > ROW * 3.0, "still room for the lists");
    hits(&view);
    for mut form in [Form::new_account(), Form::sign_in(&long), Form::group(&long, &names(3))] {
        form.error = long.clone();
        let view = form_view(form, 40);
        let hits = hits(&view);
        let back = hits.iter().find(|(id, _)| *id == BACK).expect("a way out").1;
        assert!(back.h >= 36.0, "whole: {back:?}");
        assert!(hits.iter().all(|(id, r)| !(PICK..ACCOUNT).contains(id) || r.bottom() <= back.y));
    }
}

#[test]
fn what_can_be_pressed() {
    let now = Instant::now();
    let mut f = flow(3, 0, Status::default());
    let pressable = |f: &Flow| {
        let hits = hits(&main_view(f, 3, &[2], 0.0));
        [GROUP_PLAY, ACCOUNT_PLAY, ACCOUNT_PLAY + 1].map(|id| has(&hits, id))
    };
    assert_eq!(pressable(&f), [true; 3]);
    f.play(["Account 0"], now);
    assert_eq!(pressable(&f), [false, false, true], "starting");
    f.play(["Account 1"], now);
    assert_eq!(pressable(&f), [true, false, true], "waiting can be taken back");

    let mut f = Flow::new(names(3));
    f.check(false);
    let Some(Effect::Check { serial, .. }) = f.take_effects().pop() else { panic!() };
    f.checked(serial, Checked { installed: false, running: false, result: Ok(Check::default()) }, now);
    assert_eq!(pressable(&f), [false; 3], "not installed");
}

#[test]
fn buttons_of_a_group() {
    use Doing::*;
    for (all, play) in [
        (&[Nothing, Nothing][..], GroupPlay::Play),
        (&[Playing, Nothing], GroupPlay::Play),
        (&[SignedOut, Nothing], GroupPlay::Play),
        (&[Playing, Waiting, Starting], GroupPlay::Waiting),
        (&[Playing, Starting], GroupPlay::Starting),
        (&[Playing, SignedOut], GroupPlay::Playing),
        (&[SignedOut], GroupPlay::Nobody),
        (&[], GroupPlay::Nobody),
    ] {
        assert_eq!(group_play(all), play, "{all:?}");
    }
}

#[test]
fn forms_show_what_belongs_to_them() {
    let shows = |form: Form| {
        let hits = hits(&form_view(form, 3));
        [FIELD, FIELD + 2, SLOT + 6, PICK + 2, REMOVE, SAVE].map(|id| has(&hits, id))
    };
    assert_eq!(shows(Form::new_account()), [true, true, true, false, false, true]);
    assert_eq!(shows(Form::sign_in("a")), [true, false, false, false, true, true]);
    assert_eq!(shows(Form::account("a", None, WORDS)), [true, false, true, false, true, true]);
    assert_eq!(shows(Form::new_group()), [true, false, false, true, false, true]);
    let busy = Form { busy: Some(1), ..Form::group("g", &[]) };
    assert_eq!(busy.kind, Kind::Group("g".into()));
    assert_eq!(shows(busy), [true, false, false, true, false, false]);
}

#[test]
fn the_small_page() {
    let more =
        |on| View { words: WORDS, body: Body::More(More { folder: "C:\\x".into(), installed: on, can_check: on }) };
    let on = hits(&more(true));
    assert!(has(&on, CHECK_ALL) && has(&on, OPEN_FOLDER) && has(&on, BACK));
    let off = hits(&more(false));
    assert!(!has(&off, CHECK_ALL) && !has(&off, OPEN_FOLDER) && has(&off, BACK));
}
