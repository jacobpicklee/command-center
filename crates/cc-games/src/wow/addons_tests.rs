use super::*;
use Wow::{Forever, Retail};

fn checked(id: u32, state: State) -> Checked {
    Checked { id, name: format!("Addon {id}"), state, missing: Vec::new() }
}

fn new_one() -> State {
    State::Outdated("2.0".into())
}

fn no<T>() -> cc_play::Result<T> {
    Err(Error::Failed("only a test".into()))
}

/// Forever has two that are outdated, Retail one that is not.
fn known() -> Addons {
    let mut a = Addons::default();
    a.said(Said::HasKey(true));
    a.check(&Wow::ALL);
    assert!(a.take_jobs() == [Job::Check(Wow::ALL.to_vec())]);
    let forever = vec![checked(1, new_one()), checked(2, new_one()), checked(3, State::Current)];
    a.said(Said::Checked(vec![(Forever, Ok(forever)), (Retail, Ok(vec![checked(1, State::Current)]))]));
    a
}

fn all(a: &Addons, wow: Wow) -> Vec<(u32, Is)> {
    a.addons(wow).iter().map(|a| (a.id, a.is.clone())).collect()
}

#[test]
fn updating_all() {
    let mut a = known();
    assert_eq!((a.about(Forever), a.about(Retail)), ("2 addon updates".into(), String::new()));
    let two = vec![(Forever, 1), (Forever, 2)];
    a.update(two.clone());
    a.update(two.clone());
    a.check(&Wow::ALL);
    assert!(a.take_jobs() == [Job::Update(two)], "one thing at a time");
    a.said(Said::Now(1));
    assert_eq!(a.now(), Some(("Addon 2", 2, 2)));
    a.said(Said::Updated(vec![(Forever, 1, Ok(())), (Forever, 2, no())]));
    assert_eq!((a.busy(), a.trouble()), (None, Some("Addon 2: only a test")));
    assert_eq!(all(&a, Forever)[0], (2, Is::Failed("only a test".into())), "first, as it needs something");
    assert_eq!(a.outdated(Forever), [2], "can be tried again");
}

#[test]
fn stopping_leaves_the_rest_as_it_was() {
    let mut a = known();
    a.stop();
    a.update(vec![(Forever, 1), (Forever, 2)]);
    a.stop();
    assert!(a.take_jobs().last() == Some(&Job::Stop));
    a.said(Said::Updated(vec![(Forever, 1, Ok(())), (Forever, 2, Err(Error::Stopped))]));
    assert_eq!((a.outdated(Forever), a.trouble()), (vec![2], None));
}

#[test]
fn installing_asks_about_what_it_needs() {
    let mut a = known();
    a.search(Retail, "  ");
    a.search(Retail, " some ");
    assert!(a.take_jobs() == [Job::Search(Retail, "some".into())]);
    let hit = |id, name: &str| Hit { id, name: name.into(), about: String::new() };
    a.said(Said::Found(Retail, "some".into(), Ok(vec![hit(7, "Seven"), hit(8, "Eight")])));
    assert_eq!((a.found(Retail).unwrap().1.len(), a.found(Forever)), (2, None));

    a.install(Retail, 7);
    assert!(a.take_jobs() == [Job::Plan(Retail, 7, "Seven".into())]);
    a.said(Said::Planned(Retail, 7, "Seven".into(), Ok(Plan { ids: vec![7], needs: vec![] })));
    assert!(a.take_jobs() == [Job::Update(vec![(Retail, 7)])], "nothing to ask");
    assert_eq!(a.now(), Some(("Seven", 1, 1)));
    a.said(Said::Updated(vec![(Retail, 7, Ok(()))]));
    assert!(all(&a, Retail).contains(&(7, Is::Known(State::Current))));
    a.take_jobs();

    a.install(Retail, 8);
    a.take_jobs();
    a.said(Said::Planned(Retail, 8, "Eight".into(), Ok(Plan { ids: vec![9, 8], needs: vec!["Nine".into()] })));
    assert!(a.take_jobs().is_empty() && a.offer().is_some());
    a.accept();
    assert!(a.take_jobs() == [Job::Update(vec![(Retail, 9), (Retail, 8)])]);
    a.accept();
    assert!(a.take_jobs().is_empty());
}

#[test]
fn the_key() {
    let mut a = Addons::default();
    a.look(&[Retail]);
    assert!(a.take_jobs() == [Job::HasKey, Job::List(Retail)]);
    a.said(Said::HasKey(false));
    a.try_key(" ".into());
    assert!(a.take_jobs().is_empty());
    a.try_key("invented".into());
    a.said(Said::KeyTried(no()));
    assert_eq!((a.key(), a.key_error()), (Some(false), Some("only a test")));
    a.try_key("invented".into());
    a.said(Said::KeyTried(Ok(())));
    assert_eq!((a.key(), a.key_error()), (Some(true), None));

    a.check(&[Retail]);
    a.said(Said::Checked(vec![(Retail, Err(Error::SignedOut))]));
    assert_eq!((a.key(), a.trouble()), (Some(false), None));
    assert!(a.key_error().is_some());
}

#[test]
fn a_new_list_keeps_what_is_known() {
    let mut a = known();
    let installed = |id| Installed { id, name: format!("Addon {id}") };
    a.said(Said::Listed(Forever, Ok(vec![installed(2), installed(3), installed(4)])));
    let expected = [(2, Is::Known(new_one())), (3, Is::Known(State::Current)), (4, Is::Unknown)];
    assert_eq!(all(&a, Forever), expected);
    a.remove(Forever, 3);
    a.said(Said::Removed(Forever, 3, no()));
    assert!(a.trouble().is_some());
    a.remove(Forever, 3);
    a.said(Said::Removed(Forever, 3, Ok(())));
    assert_eq!((a.addons(Forever).len(), a.trouble()), (2, None));
}
