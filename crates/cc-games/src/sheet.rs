//! The pages behind the main one: the forms, and what "..." opens.

use crate::form::{Field, Form, Kind};
use crate::place::CORNERS;
use crate::text::Words;
use crate::view::{BACK, CHECK_ALL, FIELD, More, NAME, OPEN_FOLDER, PICK, REMOVE, SAVE, SLOT, SMALL, scrollbar};
use cc_core::theme::{ACCENT, CRUST, MANTLE, OVERLAY1, RADIUS_SMALL, RED, SUBTEXT0, SURFACE0, SURFACE1, TEXT};
use cc_core::{Canvas, Id, Look, Page, Rect, Style};

const LABEL: Style = Style::new(12.0, SUBTEXT0);
const ERROR: Style = Style::new(12.0, RED);
/// Fields are no wider, though the page is.
const COLUMN: f32 = 400.0;
const PICK_ROW: f32 = 38.0;

const PLACES: [&str; CORNERS] = ["top left", "top right", "bottom left", "bottom right"];

fn title(c: &Canvas, r: &mut Rect, title: &str, about: &str) {
    c.text(title, r.take_top(34.0), Style::new(19.0, TEXT).bold());
    c.text(about, r.take_top(22.0), Style::new(12.0, OVERLAY1));
    r.take_top(16.0);
}

/// `locked` means that the account is about to start, and must not change its name or go now.
pub fn paint_form(form: &Form, accounts: &[String], locked: bool, words: Words, c: &Canvas) {
    let mut r = Page::AREA;
    let (head, about) = match &form.kind {
        Kind::NewAccount => ("Add account", words.game),
        Kind::SignIn(name) => ("Sign in again", name.as_str()),
        Kind::Account(name) => ("Edit account", name.as_str()),
        Kind::NewGroup => ("New group", words.game),
        Kind::Group(name) => ("Edit group", name.as_str()),
    };
    title(c, &mut r, head, about);
    let foot = r.take_bottom(42.0);
    let signs_in = form.fields().contains(&Field::Password);
    if signs_in {
        let text = format!(
            "The password is sent to {} once and not kept. Windows Credential Manager keeps the key it answers with.",
            words.game
        );
        c.paragraph(&text, foot, SMALL, 2);
    }

    let mut column = Rect { w: COLUMN, ..r };
    for (i, &field) in form.fields().iter().enumerate() {
        let (label, hint) = match field {
            Field::User => ("Username", String::new()),
            Field::Password => ("Password", String::new()),
            Field::Name if form.is_group() => ("Name", String::new()),
            // What it will be if nothing is typed.
            Field::Name => ("Name to show here", form.user.text()),
        };
        c.text(label, column.take_top(24.0), LABEL);
        let focus = form.focus == field && form.busy.is_none();
        c.entry(FIELD + i as Id, column.take_top(40.0), form.field(field), &hint, focus);
        column.take_top(10.0);
    }
    if matches!(form.kind, Kind::NewAccount | Kind::Account(_)) && words.most > 0 {
        slots(form, words, &mut column, c);
    }
    if form.is_group() {
        let list = pick_list(form);
        c.text("Accounts, in the order they start", Rect { y: list.y - 24.0, h: 24.0, ..list }, LABEL);
        paint_picks(form, accounts, list, c);
        column = Rect { y: list.bottom(), h: r.bottom() - list.bottom(), ..column };
    }
    column.take_top(8.0);
    if !form.error.is_empty() {
        let height = c.paragraph(&form.error, Rect { w: r.w, ..column }, ERROR, 3);
        column.take_top(height);
    }
    column.take_top(10.0);
    buttons(form, locked, Rect { w: r.w, h: 36.0, ..column }, c);
}

fn slots(form: &Form, words: Words, column: &mut Rect, c: &Canvas) {
    let mut label = words.character.to_string();
    if let Some(first) = label.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    c.text(&label, column.take_top(24.0), LABEL);
    let mut names: Vec<String> = (1..=words.most).map(|n| n.to_string()).collect();
    names.push("ask".into());
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    c.tabs(SLOT, column.take_top(34.0), &names, form.slot);
}

fn buttons(form: &Form, locked: bool, mut r: Rect, c: &Canvas) {
    let (glyph, word) = match form.kind {
        Kind::NewAccount => ('\u{f067}', "Add"),
        Kind::SignIn(_) => ('\u{f090}', "Sign in"),
        _ => ('\u{f00c}', "Save"),
    };
    let busy = form.busy.is_some();
    let place = r.take_left(110.0);
    match () {
        _ if busy => c.push(SAVE, place, '\u{f017}', "One moment", Look::Off),
        _ if locked => c.push(SAVE, place, glyph, word, Look::Off),
        _ => c.push(SAVE, place, glyph, word, Look::Primary),
    }
    r.take_left(10.0);
    c.push(BACK, r.take_left(100.0), '\u{f053}', "Back", Look::Plain);
    if form.existing().is_none() {
        return;
    }
    let place = r.take_right(if form.sure { 190.0 } else { 110.0 });
    if form.sure && !locked && !busy {
        c.hit(REMOVE, place);
        c.fill(place, RADIUS_SMALL, if c.is_hover(REMOVE) { RED } else { RED.alpha(0.85) });
        c.text("Click again to remove", place, Style::new(13.0, CRUST).bold().center());
    } else {
        c.push(REMOVE, place, '\u{f014}', "Remove", if locked || busy { Look::Off } else { Look::Plain });
    }
}

/// Where the accounts of a group are picked. Its size does not depend on what is in it.
fn pick_list(form: &Form) -> Rect {
    let mut r = Page::AREA;
    r.take_top(72.0 + 74.0 + 24.0);
    r.take_bottom(if form.error.is_empty() { 62.0 } else { 80.0 });
    r
}

pub fn max_scroll(form: &Form, accounts: usize) -> f32 {
    if form.is_group() { (accounts as f32 * PICK_ROW - pick_list(form).h).max(0.0).ceil() } else { 0.0 }
}

fn paint_picks(form: &Form, accounts: &[String], list: Rect, c: &Canvas) {
    c.clipped(list, |c| {
        for (i, name) in accounts.iter().enumerate() {
            let full = Rect { y: list.y - form.scroll + i as f32 * PICK_ROW, h: PICK_ROW, ..list };
            c.button(PICK + i as Id, full);
            let mut row = full.inset(12.0, 0.0);
            let badge = row.take_left(20.0).center(20.0, 20.0);
            let at = form.picked.iter().position(|p| p == name);
            match at {
                Some(at) => {
                    c.fill(badge, 10.0, ACCENT);
                    c.text(&(at + 1).to_string(), badge, Style::new(11.5, CRUST).bold().center());
                }
                None => c.outline(badge, 10.0, SURFACE1),
            }
            row.take_left(12.0);
            let place = row.take_right(120.0);
            if let Some(at) = at {
                c.text(PLACES.get(at).copied().unwrap_or("in the middle"), place, SMALL.right());
            }
            c.text(name, row, NAME);
        }
    });
    scrollbar(c, list, accounts.len() as f32 * PICK_ROW, form.scroll);
}

pub fn paint_more(more: &More, words: Words, c: &Canvas) {
    let mut r = Page::AREA;
    title(c, &mut r, "Game files", words.game);
    let check = "Reads every file again instead of trusting what was found last time. Takes a few seconds.";
    let look = if more.can_check { Look::Plain } else { Look::Off };
    entry(c, &mut r, "Check all files", check, |c, r| c.push(CHECK_ALL, r, '\u{f021}', "Check", look));
    let folder = match more.folder.as_str() {
        "" => "Windows does not say where it belongs",
        folder => folder,
    };
    let look = if more.installed { Look::Plain } else { Look::Off };
    entry(c, &mut r, "Folder", folder, |c, r| c.push(OPEN_FOLDER, r, '\u{f07c}', "Open", look));
    r.take_top(8.0);
    c.push(BACK, r.take_top(36.0).take_left(100.0), '\u{f053}', "Back", Look::Plain);
}

fn entry(c: &Canvas, r: &mut Rect, name: &str, about: &str, button: impl FnOnce(&Canvas, Rect)) {
    let card = r.take_top(72.0);
    r.take_top(10.0);
    c.fill(card, 8.0, MANTLE);
    let mut inner = card.inset(16.0, 0.0);
    button(c, inner.take_right(100.0).center(100.0, 34.0));
    inner.take_right(16.0);
    let mut text = inner.inset(0.0, 10.0);
    c.text(name, text.take_top(20.0), Style::new(13.5, TEXT));
    c.paragraph(about, text, SMALL, 2);
    c.outline(card, 8.0, SURFACE0.alpha(0.5));
}
