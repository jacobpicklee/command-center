use super::*;

fn social() -> Social {
    let mut social = Social::new(|at| format!("at {at}"));
    assert!(social.apply(&json!({ "me": { "id": "1", "status": 0 }, "friends": [
        { "id": "2", "name": "berta", "status": 1 },
        { "id": "3", "name": "Carl", "status": 4 },
        { "id": "4", "name": "anton", "status": 0 },
    ]})));
    social
}

fn message(id: &str, author: &str, recipient: &str, text: &str) -> Value {
    json!({ "message": { "id": id, "author": author, "recipient": recipient, "text": text, "at": 5 } })
}

fn unread(social: &Social, who: &str) -> u32 {
    let Friends::On(friends) = social.friends() else { panic!("no friends") };
    friends.iter().find(|friend| friend.id == who).unwrap().unread
}

fn texts(social: &Social) -> Vec<String> {
    social.chat().unwrap().said.iter().map(|said| said.text.clone()).collect()
}

#[test]
fn who_is_there_comes_first() {
    let Friends::On(friends) = social().friends() else { panic!("no friends") };
    let seen: Vec<_> = friends.iter().map(|friend| (friend.name.as_str(), friend.status)).collect();
    assert_eq!(seen, [("anton", Status::Online), ("Carl", Status::Busy), ("berta", Status::Offline)]);
}

#[test]
fn messages_are_unread_until_the_conversation_is_open() {
    let mut social = social();
    assert!(social.apply(&message("10", "2", "1", "hi")));
    social.apply(&message("10", "2", "1", "hi, edited"));
    social.apply(&message("11", "2", "1", "there?"));
    assert_eq!((unread(&social, "2"), unread(&social, "3")), (2, 0));
    assert!(social.open(Some("2".into())), "ask for older ones");
    assert_eq!(unread(&social, "2"), 0);
    assert_eq!(texts(&social), ["hi, edited", "there?"]);
    social.apply(&message("12", "2", "1", "now"));
    assert_eq!(unread(&social, "2"), 0);
    // Written in Discord itself, to somebody else.
    social.apply(&message("13", "1", "3", "from me"));
    assert_eq!(unread(&social, "3"), 0);
    social.open(None);
    assert_eq!(social.chat(), None);
    assert!(!social.open(Some("2".into())), "asked already");
}

#[test]
fn history_goes_before_what_came_since() {
    let mut social = social();
    social.apply(&message("100", "2", "1", "new"));
    social.open(Some("2".into()));
    assert!(social.chat().unwrap().loading);
    let old = |id: &str, text: &str| message(id, "2", "1", text)["message"].clone();
    social.apply(&json!({ "with": "2", "messages": [old("100", "new"), old("99", "older"), old("9", "oldest")] }));
    assert_eq!(texts(&social), ["oldest", "older", "new"]);
    assert!(!social.chat().unwrap().loading);
    social.open(Some("3".into()));
    social.apply(&json!({ "with": "3", "unread": "Unknown Channel (10003)" }));
    let chat = social.chat().unwrap();
    assert!(!chat.loading && chat.said.is_empty() && chat.error.is_none());
}

#[test]
fn one_message_goes_out_at_a_time_and_shows_once() {
    let mut social = social();
    social.open(Some("2".into()));
    assert!(social.say("2", "hello"));
    assert!(!social.say("2", "again"));
    // Discord may tell us about our own message before it answers.
    social.apply(&message("20", "1", "2", "hello"));
    social.apply(&json!({ "sent": "2", "id": "20" }));
    assert_eq!(texts(&social), ["hello"]);
    assert!(!social.chat().unwrap().sending && social.chat().unwrap().said[0].mine);

    assert!(social.say("2", "again"));
    social.apply(&json!({ "sent": "2", "error": "no\nway (50007)" }));
    assert_eq!(social.chat().unwrap().error.as_deref(), Some("Not sent: no way (50007)"));
    assert_eq!(texts(&social), ["hello"]);
}

#[test]
fn a_lost_helper_leaves_nothing_waiting() {
    let mut social = social();
    social.open(Some("2".into()));
    social.say("2", "hello");
    social.lost(Friends::Off);
    let chat = social.chat().unwrap();
    assert!(!chat.loading && !chat.sending && chat.error.is_some());
    assert!(social.open(Some("2".into())), "ask again");
}

#[test]
fn only_a_real_end_is_a_failure() {
    let mut social = social();
    for status in [json!({ "status": 4, "error": 2 }), json!({ "status": 0, "error": 0 }), json!({}), Value::Null] {
        assert!(!social.apply(&status));
    }
    assert!(social.apply(&json!({ "status": 0, "error": 2, "detail": 4004 })));
    assert_eq!(social.friends(), Friends::Failed("Discord ended the connection (4004)".into()));
}

#[test]
fn nothing_grows_without_end() {
    let mut social = social();
    for n in 100..400 {
        social.apply(&message(&n.to_string(), "2", "1", "x"));
        social.apply(&message("7", &n.to_string(), "1", "x"));
    }
    assert!(social.talks.len() <= MOST_TALKS);
    assert!(social.talks.iter().all(|talk| talk.said.len() <= MOST_SAID));
    // A message in a lobby, and nonsense.
    assert!(!social.apply(&message("8", "2", "0", "x")));
    assert!(!social.apply(&message("8", "../2", "1", "x")));
}

/// The id of a message sent this many seconds from now.
fn id_in(seconds: i64) -> String {
    ((now().saturating_add_signed(seconds * 1000) - 1_420_070_400_000) << 22).to_string()
}

fn one(id: &str, author: &str, recipient: &str) -> Value {
    message(id, author, recipient, "x")["message"].clone()
}

fn connect(social: &mut Social) -> Vec<Value> {
    social.apply(&json!({ "status": 3, "error": 0 }));
    std::mem::take(&mut social.orders)
}

#[test]
fn what_came_without_a_connection_is_caught_up() {
    let mut social = Social::new(|at| format!("at {at}"));
    assert!(connect(&mut social).is_empty(), "nothing can be missing yet");
    let friends = json!({ "me": { "id": "1" }, "friends": [{ "id": "2", "name": "A" }, { "id": "3", "name": "B" }] });
    social.apply(&friends);
    social.lost(Friends::Off);

    assert_eq!(connect(&mut social), [json!({ "recent": true })]);
    social.apply(&friends);
    // It ends before the answers are here.
    social.apply(&json!({ "recent": [{ "with": "2", "last": id_in(9) }] }));
    social.lost(Friends::Off);
    assert_eq!(connect(&mut social), [json!({ "recent": true })]);
    social.apply(&json!({ "recent": [
        { "with": "2", "last": id_in(9) },
        { "with": "3", "last": id_in(-60) },
        { "with": "../4", "last": id_in(9) },
    ]}));
    assert_eq!(std::mem::take(&mut social.orders), [json!({ "read": "2" })]);

    // One of them may arrive as news first.
    social.apply(&json!({ "message": one(&id_in(9), "2", "1") }));
    let list = [one(&id_in(9), "2", "1"), one(&id_in(8), "2", "1"), one(&id_in(-60), "2", "1")];
    social.apply(&friends);
    social.apply(&json!({ "with": "2", "messages": list }));
    assert_eq!((unread(&social, "2"), unread(&social, "3")), (2, 0));
    // Told again it is not new.
    social.apply(&json!({ "with": "2", "messages": list }));
    assert_eq!(unread(&social, "2"), 2);
}

#[test]
fn what_was_answered_elsewhere_or_is_open_is_not_missed() {
    let missed = |open: bool| {
        let mut social = social();
        (social.heard, social.ready) = (Some(now()), true);
        connect(&mut social);
        if open {
            social.open(Some("2".into()));
        }
        social.apply(&json!({ "recent": [{ "with": "2", "last": id_in(9) }] }));
        let answer = if open { "3" } else { "2" };
        let list = [one(&id_in(7), "2", "1"), one(&id_in(8), "1", answer), one(&id_in(9), "2", "1")];
        social.apply(&json!({ "with": "2", "messages": list }));
        unread(&social, "2")
    };
    assert_eq!((missed(false), missed(true)), (1, 0));
}
