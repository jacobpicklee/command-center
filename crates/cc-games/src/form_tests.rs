use super::*;

const WORDS: Words = Words { game: "Game", character: "toon", most: 6 };

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn key(form: &mut Form, vk: u16, shift: bool) -> Option<Want> {
    form.input(&Input::Key { vk, ctrl: false, shift, alt: false }, &[])
}

fn write(form: &mut Form, text: &str) {
    for c in text.chars() {
        assert_eq!(form.input(&Input::Char(c), &[]), None);
    }
}

fn click(form: &mut Form, id: Id, accounts: &[String]) -> Option<Want> {
    form.input(&Input::Click { id, button: Button::Left, x: 0.0, y: 0.0, double: false }, accounts)
}

#[test]
fn typing_an_account_with_the_keyboard_only() {
    let mut f = Form::new_account();
    write(&mut f, " ash ");
    assert_eq!(key(&mut f, TAB, false), None);
    write(&mut f, " secret ");
    key(&mut f, TAB, false);
    write(&mut f, "Ash");
    key(&mut f, TAB, false);
    assert_eq!(f.focus, Field::User, "around");
    key(&mut f, TAB, true);
    assert_eq!(f.focus, Field::Name);
    assert_eq!(key(&mut f, ENTER, false), Some(Want::Submit));
    let order = f.submit(&names(&["Birch"]), WORDS);
    let (name, user, password) = ("Ash".into(), "ash".into(), " secret ".into());
    assert!(order == Some(Order::SignIn { name, user, password, slot: Some(0), new: true }));
    assert!(f.password.is_empty(), "gone at once");
    assert_eq!(f.user.text(), " ash ", "the rest stays, in case it fails");
}

#[test]
fn enter_goes_to_what_is_missing() {
    let mut f = Form::new_account();
    write(&mut f, "ash");
    assert!(f.submit(&[], WORDS).is_none());
    assert_eq!((f.focus, f.error.as_str()), (Field::Password, ""));
    write(&mut f, "x");
    assert!(matches!(f.submit(&[], WORDS), Some(Order::SignIn { name, .. }) if name == "ash"), "the user name");
}

#[test]
fn names_that_do_not_work() {
    let taken = names(&["Hazel", "Basil"]);
    let long = "x".repeat(41);
    for (name, says) in [("hazel", "already"), ("a:b", "colon"), ("  ", "needs a name"), (&long, "at most 40")] {
        let mut f = Form::new_account();
        f.user.set("ash");
        f.password.set("x");
        f.name.set(name);
        assert!(f.submit(&taken, WORDS).is_none());
        assert!(f.error.contains(says), "{name}: {}", f.error);
        assert_eq!((f.focus, f.password.is_empty()), (Field::Name, false), "nothing was sent");
        write(&mut f, "y");
        assert_eq!(f.error, "");
    }
}

#[test]
fn editing_an_account() {
    let taken = names(&["Hazel", "Basil"]);
    let mut f = Form::account("Hazel", None, WORDS);
    assert_eq!(f.slot, 6, "ask");
    click(&mut f, SLOT + 2, &[]);
    f.name.set("HAZEL");
    let wanted = Order::Account { from: "Hazel".into(), to: "HAZEL".into(), slot: Some(2) };
    assert!(f.submit(&taken, WORDS) == Some(wanted), "its own name is free");
    f.name.set("basil");
    assert!(f.submit(&taken, WORDS).is_none());
    assert_eq!(Form::account("Hazel", Some(200), WORDS).slot, 6, "a slot the game does not have");
}

#[test]
fn removing_needs_two_clicks_in_a_row() {
    let mut f = Form::account("Hazel", None, WORDS);
    assert_eq!(click(&mut f, REMOVE, &[]), None);
    assert!(f.sure);
    f.input(&Input::Down { id: Some(REMOVE), button: Button::Left, x: 0.0, y: 0.0 }, &[]);
    assert_eq!(click(&mut f, REMOVE, &[]), Some(Want::Remove));
    click(&mut f, REMOVE, &[]);
    write(&mut f, "x");
    assert_eq!(click(&mut f, REMOVE, &[]), None, "something else came in between");
    click(&mut f, FIELD, &[]);
    assert_eq!(click(&mut f, REMOVE, &[]), None);
}

#[test]
fn picking_accounts_keeps_the_order_of_the_clicks() {
    let all = names(&["a", "b", "c", "d"]);
    let mut f = Form::new_group();
    write(&mut f, "x:y");
    assert!(f.submit(&[], WORDS).is_none());
    assert!(f.error.contains("at least one"));
    for i in [2, 0, 3, 0, 99] {
        click(&mut f, PICK + i, &all);
    }
    assert_eq!(f.picked, ["c", "d"]);
    let wanted = Order::Group { from: None, name: "x:y".into(), accounts: names(&["c", "d"]) };
    assert!(f.submit(&[], WORDS) == Some(wanted));
}

#[test]
fn signing_in_again_keeps_the_name() {
    let mut f = Form::sign_in("Hazel");
    assert_eq!(f.fields(), [Field::User, Field::Password]);
    f.user.set("someone");
    f.password.set("x");
    let order = f.submit(&names(&["Hazel"]), WORDS);
    assert!(matches!(order, Some(Order::SignIn { name, new: false, .. }) if name == "Hazel"));
}

#[test]
fn while_it_works_only_back_does_something() {
    let mut f = Form::new_account();
    f.busy = Some(1);
    write(&mut f, "x");
    assert!(f.user.is_empty());
    assert_eq!((key(&mut f, ENTER, false), key(&mut f, ESC, false)), (None, Some(Want::Back)));
    f.failed("Wrong password".into());
    assert_eq!((f.busy, f.focus), (None, Field::Password));
    f.password.set("x");
    f.hidden();
    assert!(f.password.is_empty());
}
