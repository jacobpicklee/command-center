//! The panel with a conversation, and the keys in it.

use crate::talk::{self, View};
use cc_core::{Ctx, Input, Kind, PxRect, Result, Surface, SurfaceId, TextField, at_cursor, popup_rect};
use cc_discord::{Chat, Friend, Friends, State};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

const ESCAPE: u16 = 0x1B;
const ENTER: u16 = 0x0D;

pub struct Panel {
    surface: Surface,
    friend: Friend,
    chat: Chat,
    field: TextField,
    scroll: f32,
    /// What was sent last, to put it back if it did not arrive.
    sent: String,
}

pub enum After {
    Nothing,
    Send(String, String),
    Close,
}

impl Panel {
    /// Next to the pointer, which is on the friend.
    pub fn open(ctx: &Ctx, friend: Friend) -> Result<Option<Panel>> {
        let Some(monitor) = at_cursor() else { return Ok(None) };
        let mut at = POINT::default();
        unsafe { GetCursorPos(&mut at) }?;
        let rect = popup_rect(&monitor, PxRect::new(at.x, at.y, 1, 1), talk::SIZE.0, talk::SIZE.1);
        let surface = ctx.surface(Kind::Panel, rect, &monitor)?;
        let chat = Chat { with: friend.id.clone(), said: Vec::new(), loading: true, sending: false, error: None };
        let (field, sent) = (TextField::default(), String::new());
        let mut panel = Panel { surface, friend, chat, field, scroll: 0.0, sent };
        panel.draw();
        Ok(Some(panel))
    }

    pub fn id(&self) -> SurfaceId {
        self.surface.id()
    }

    /// `false` if there is nobody to write to any more.
    pub fn update(&mut self, state: &State) -> bool {
        let Friends::On(friends) = &state.friends else { return false };
        let Some(friend) = friends.iter().find(|friend| friend.id == self.friend.id) else { return false };
        // Until the session has heard that it is open, it tells nothing or of another one.
        let chat = state.chat.as_ref().filter(|chat| chat.with == self.friend.id).unwrap_or(&self.chat);
        if (friend, chat) == (&self.friend, &self.chat) {
            return true;
        }
        if chat.error.is_some() && self.chat.error.is_none() && self.field.is_empty() {
            self.field.set(&self.sent);
        }
        // Who reads something older stays there.
        if self.scroll > 0.0 {
            self.scroll += talk::max_scroll(chat) - talk::max_scroll(&self.chat);
        }
        (self.friend, self.chat) = (friend.clone(), chat.clone());
        self.scroll_by(0.0);
        self.draw();
        true
    }

    pub fn input(&mut self, input: Input) -> After {
        match input {
            Input::Blur | Input::Key { vk: ESCAPE, .. } | Input::Click { id: talk::CLOSE, .. } => return After::Close,
            Input::Key { vk: ENTER, .. } => {
                let text = self.field.text().trim().to_owned();
                if text.is_empty() || self.chat.sending {
                    return After::Nothing;
                }
                self.field.clear();
                self.scroll = 0.0;
                self.sent = text.clone();
                // At once, so that a second Enter cannot send twice.
                (self.chat.sending, self.chat.error) = (true, None);
                self.draw();
                return After::Send(self.friend.id.clone(), text);
            }
            Input::Wheel { delta, .. } => self.scroll_by(delta * 60.0),
            Input::Hover(_) => {}
            ref other => {
                if !self.field.input(other) {
                    return After::Nothing;
                }
            }
        }
        self.draw();
        After::Nothing
    }

    fn scroll_by(&mut self, more: f32) {
        self.scroll = (self.scroll + more).clamp(0.0, talk::max_scroll(&self.chat));
    }

    fn draw(&mut self) {
        let view = View { friend: &self.friend, chat: &self.chat, field: &self.field, scroll: self.scroll };
        self.surface.draw(|c| talk::paint(&view, c));
    }
}
