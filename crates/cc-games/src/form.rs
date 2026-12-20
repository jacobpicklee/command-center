//! Adding and editing accounts and groups: what was typed, and what is wrong with it.

use crate::flow::Serial;
use crate::text::Words;
use crate::view::{BACK, FIELD, PICK, REMOVE, SAVE, SLOT};
use cc_core::{Button, Id, Input, TextField};

const TAB: u16 = 0x09;
const ENTER: u16 = 0x0D;
const ESC: u16 = 0x1B;

const LONGEST_NAME: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    NewAccount,
    /// The token of this account is no longer valid.
    SignIn(String),
    Account(String),
    NewGroup,
    Group(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    User,
    Password,
    Name,
}

#[derive(Clone, Debug)]
pub struct Form {
    pub kind: Kind,
    pub user: TextField,
    pub password: TextField,
    pub name: TextField,
    pub focus: Field,
    /// Which character, counted from 0. The one after the last means to ask in the game.
    pub slot: usize,
    /// The accounts of a group, in the order they start.
    pub picked: Vec<String>,
    pub scroll: f32,
    pub error: String,
    /// The work that has to end before anything else happens.
    pub busy: Option<Serial>,
    /// "Remove" was pressed once.
    pub sure: bool,
}

/// What the user wants from a form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Back,
    Submit,
    Remove,
}

/// A form that was filled in without mistakes. Not `Debug`: it holds a password.
#[derive(PartialEq, Eq)]
pub enum Order {
    SignIn { name: String, user: String, password: String, slot: Option<u8>, new: bool },
    Account { from: String, to: String, slot: Option<u8> },
    Group { from: Option<String>, name: String, accounts: Vec<String> },
}

impl Form {
    fn new(kind: Kind) -> Form {
        let mut form = Form {
            kind,
            user: TextField::default(),
            password: TextField::secret(),
            name: TextField::default(),
            focus: Field::Name,
            slot: 0,
            picked: Vec::new(),
            scroll: 0.0,
            error: String::new(),
            busy: None,
            sure: false,
        };
        form.focus = form.fields()[0];
        form
    }

    pub fn new_account() -> Form {
        Form::new(Kind::NewAccount)
    }

    pub fn sign_in(name: &str) -> Form {
        Form::new(Kind::SignIn(name.into()))
    }

    pub fn account(name: &str, slot: Option<u8>, words: Words) -> Form {
        let mut form = Form::new(Kind::Account(name.into()));
        form.name.set(name);
        form.slot = slot.unwrap_or(words.most).min(words.most).into();
        form
    }

    pub fn new_group() -> Form {
        Form::new(Kind::NewGroup)
    }

    pub fn group(name: &str, accounts: &[String]) -> Form {
        let mut form = Form::new(Kind::Group(name.into()));
        form.name.set(name);
        form.picked = accounts.to_vec();
        form
    }

    /// Never empty.
    pub fn fields(&self) -> &'static [Field] {
        match self.kind {
            Kind::NewAccount => &[Field::User, Field::Password, Field::Name],
            Kind::SignIn(_) => &[Field::User, Field::Password],
            _ => &[Field::Name],
        }
    }

    pub fn field(&self, field: Field) -> &TextField {
        match field {
            Field::User => &self.user,
            Field::Password => &self.password,
            Field::Name => &self.name,
        }
    }

    pub fn is_group(&self) -> bool {
        matches!(self.kind, Kind::NewGroup | Kind::Group(_))
    }

    /// What is being edited, if it exists already.
    pub fn existing(&self) -> Option<&str> {
        match &self.kind {
            Kind::SignIn(name) | Kind::Account(name) | Kind::Group(name) => Some(name),
            Kind::NewAccount | Kind::NewGroup => None,
        }
    }

    /// `accounts` are those a group can pick from, in the order they are shown.
    pub fn input(&mut self, input: &Input, accounts: &[String]) -> Option<Want> {
        match *input {
            Input::Key { vk: ESC, .. } | Input::Click { id: BACK, button: Button::Left, .. } => {
                return Some(Want::Back);
            }
            _ if self.busy.is_some() => {}
            Input::Click { id, button: Button::Left, .. } => return self.click(id, accounts),
            Input::Key { vk: TAB, shift, .. } => self.next(shift),
            Input::Key { vk: ENTER, .. } => return Some(Want::Submit),
            Input::Key { .. } | Input::Char(_) => {
                self.sure = false;
                let field = match self.focus {
                    Field::User => &mut self.user,
                    Field::Password => &mut self.password,
                    Field::Name => &mut self.name,
                };
                if field.input(input) {
                    self.error.clear();
                }
            }
            _ => {}
        }
        None
    }

    fn click(&mut self, id: Id, accounts: &[String]) -> Option<Want> {
        let sure = std::mem::take(&mut self.sure);
        match id {
            SAVE => return Some(Want::Submit),
            REMOVE if sure => return Some(Want::Remove),
            REMOVE => self.sure = true,
            FIELD..SLOT => {
                if let Some(&field) = self.fields().get((id - FIELD) as usize) {
                    self.focus = field;
                }
            }
            SLOT..PICK => self.slot = (id - SLOT) as usize,
            PICK.. => {
                let name = accounts.get((id - PICK) as usize)?;
                match self.picked.iter().position(|p| p == name) {
                    Some(i) => drop(self.picked.remove(i)),
                    None => self.picked.push(name.clone()),
                }
                self.error.clear();
            }
            _ => {}
        }
        None
    }

    fn next(&mut self, back: bool) {
        let fields = self.fields();
        let at = fields.iter().position(|f| *f == self.focus).unwrap_or(0);
        let step = if back { fields.len() - 1 } else { 1 };
        self.focus = fields[(at + step) % fields.len()];
    }

    /// What to do now, or `None` after pointing at what is missing or wrong. `taken` are the names of every account,
    /// or of every group. The password is gone from the form afterwards.
    pub fn submit(&mut self, taken: &[String], words: Words) -> Option<Order> {
        let empty = |f: &Field| self.field(*f).text().trim().is_empty();
        if let Some(&field) = self.fields().iter().find(|f| **f != Field::Name && empty(f)) {
            self.focus = field;
            return None;
        }
        // Nothing typed: the user name will do.
        let typed = if self.name.is_empty() { self.user.text() } else { self.name.text() };
        let name = typed.trim().to_string();
        if !matches!(self.kind, Kind::SignIn(_))
            && let Some(why) = self.wrong(&name, taken)
        {
            (self.focus, self.error) = (Field::Name, why);
            return None;
        }
        let slot = u8::try_from(self.slot).ok().filter(|s| *s < words.most);
        match self.kind.clone() {
            Kind::NewAccount => Some(self.login(name, slot, true)),
            Kind::SignIn(name) => Some(self.login(name, slot, false)),
            Kind::Account(from) => Some(Order::Account { from, to: name, slot }),
            Kind::NewGroup | Kind::Group(_) if self.picked.is_empty() => {
                self.error = "Pick at least one account".into();
                None
            }
            Kind::NewGroup => Some(Order::Group { from: None, name, accounts: self.picked.clone() }),
            Kind::Group(from) => Some(Order::Group { from: Some(from), name, accounts: self.picked.clone() }),
        }
    }

    fn login(&mut self, name: String, slot: Option<u8>, new: bool) -> Order {
        let (user, password) = (self.user.text().trim().to_string(), self.password.text());
        self.password = TextField::secret();
        Order::SignIn { name, user, password, slot, new }
    }

    fn wrong(&self, name: &str, taken: &[String]) -> Option<String> {
        let mut others = taken.iter().filter(|t| self.existing() != Some(t.as_str()));
        if name.is_empty() {
            Some("It needs a name".into())
        } else if name.chars().count() > LONGEST_NAME {
            Some(format!("A name has at most {LONGEST_NAME} letters"))
        } else if name.contains(':') && !self.is_group() {
            // Credential Manager gets it as part of `command-center:<game>:<name>`.
            Some("A name cannot contain a colon".into())
        } else if others.any(|t| same(t, name)) {
            Some(format!("There is already one called {name}"))
        } else {
            None
        }
    }

    /// The work ended with this error.
    pub fn failed(&mut self, why: String) {
        self.busy = None;
        self.error = why;
        if self.fields().contains(&Field::Password) {
            self.focus = Field::Password;
        }
    }

    /// The page is no longer on screen. What was typed stays for the next time, except for the password.
    pub fn hidden(&mut self) {
        self.password = TextField::secret();
        self.sure = false;
    }
}

/// Credential Manager does not tell names apart that differ only in case.
pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

#[cfg(test)]
#[path = "form_tests.rs"]
mod tests;
