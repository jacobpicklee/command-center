use crate::theme::{self, Color};
use crate::{Canvas, Input, Rect, Style};
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;

const LONGEST: usize = 512;
const LONGEST_SECRET: usize = 2048;

/// One line of editable text: typing, selection, word jumps, clipboard.
#[derive(Clone, Default)]
pub struct TextField {
    text: Vec<char>,
    caret: usize,
    anchor: usize,
    secret: bool,
}

impl std::fmt::Debug for TextField {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "TextField({:?})", self.shown())
    }
}

impl TextField {
    /// For passwords and keys: shows dots and copies nothing.
    pub fn secret() -> TextField {
        TextField { secret: true, ..Default::default() }
    }

    pub fn text(&self) -> String {
        self.text.iter().collect()
    }
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
    pub fn set(&mut self, text: &str) {
        self.text = text.chars().filter(|c| !c.is_control()).take(self.longest()).collect();
        self.caret = self.text.len();
        self.anchor = self.caret;
    }
    pub fn clear(&mut self) {
        self.set("");
    }
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    /// Returns true if it used the key. Compare `text()` to see whether the text changed.
    pub fn input(&mut self, input: &Input) -> bool {
        match *input {
            Input::Char(c) => self.insert(&[c]),
            Input::Key { vk, ctrl, shift, alt: false } => match (vk, ctrl) {
                (0x25, _) if !shift && self.caret != self.anchor => self.go(self.range().0, false), // Left
                (0x27, _) if !shift && self.caret != self.anchor => self.go(self.range().1, false), // Right
                (0x25, false) => self.go(self.caret.saturating_sub(1), shift),
                (0x27, false) => self.go(self.caret + 1, shift),
                (0x25, true) => self.go(self.word_left(), shift),
                (0x27, true) => self.go(self.word_right(), shift),
                (0x24, _) => self.go(0, shift),               // Home
                (0x23, _) => self.go(self.text.len(), shift), // End
                (0x08, _) => {
                    // Backspace
                    if self.caret == self.anchor {
                        self.anchor = if ctrl { self.word_left() } else { self.caret.saturating_sub(1) };
                    }
                    self.insert(&[]);
                }
                (0x2E, _) => {
                    // Delete
                    if self.caret == self.anchor {
                        self.anchor = if ctrl { self.word_right() } else { (self.caret + 1).min(self.text.len()) };
                    }
                    self.insert(&[]);
                }
                (0x41, true) => self.select_all(), // A
                (0x43, true) => self.copy(),       // C
                (0x58, true) if self.secret => {}
                (0x58, true) => {
                    // X
                    self.copy();
                    if self.caret != self.anchor {
                        self.insert(&[]);
                    }
                }
                (0x56, true) => {
                    // V
                    if let Some(text) = paste() {
                        let chars: Vec<char> = text.lines().next().unwrap_or("").chars().collect();
                        self.insert(&chars);
                    }
                }
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    fn longest(&self) -> usize {
        if self.secret { LONGEST_SECRET } else { LONGEST }
    }

    fn shown(&self) -> String {
        if self.secret { "•".repeat(self.text.len()) } else { self.text() }
    }

    fn range(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    fn insert(&mut self, chars: &[char]) {
        let (from, to) = self.range();
        let room = self.longest() - (self.text.len() - (to - from));
        let chars = chars.iter().copied().filter(|c| !c.is_control()).take(room);
        let count = self.text.len();
        self.text.splice(from..to, chars);
        self.caret = from + (self.text.len() + (to - from) - count);
        self.anchor = self.caret;
    }

    fn go(&mut self, to: usize, select: bool) {
        self.caret = to.min(self.text.len());
        if !select {
            self.anchor = self.caret;
        }
    }

    fn word_left(&self) -> usize {
        // Where the words of a secret are is part of it.
        if self.secret {
            return 0;
        }
        let before = &self.text[..self.caret];
        let end = before.iter().rposition(|c| !c.is_whitespace()).map_or(0, |i| i + 1);
        before[..end].iter().rposition(|c| c.is_whitespace()).map_or(0, |i| i + 1)
    }

    fn word_right(&self) -> usize {
        if self.secret {
            return self.text.len();
        }
        let rest = &self.text[self.caret..];
        let word = rest.iter().position(|c| c.is_whitespace()).unwrap_or(rest.len());
        let space = rest[word..].iter().position(|c| !c.is_whitespace()).unwrap_or(rest.len() - word);
        self.caret + word + space
    }

    fn copy(&self) {
        let (from, to) = self.range();
        if from < to && !self.secret {
            copy_text(&self.text[from..to].iter().collect::<String>());
        }
    }

    /// Text with caret, or `hint` while empty. The caret does not blink. Without `focus` there is no caret.
    pub fn draw(&self, c: &Canvas, r: Rect, size: f32, hint: &str, focus: bool) {
        let style = Style::new(size, theme::TEXT);
        let shown = self.shown();
        if !focus {
            let (text, style) = if shown.is_empty() { (hint, style.color(theme::OVERLAY0)) } else { (&*shown, style) };
            return c.text(text, r, style);
        }
        let width = |n: usize| c.measure(&shown.chars().take(n).collect::<String>(), &style);
        let caret = width(self.caret);
        // Keep the caret in view when the text is wider than the field.
        let shift = (caret - r.w + 2.0).max(0.0);
        c.clipped(r, |c| {
            let x = r.x - shift;
            let line = r.center(r.w, size * 1.5);
            if self.text.is_empty() {
                c.text(hint, r, style.color(theme::OVERLAY0));
            }
            let (from, to) = self.range();
            if from < to {
                let (a, b) = (width(from), width(to));
                c.fill(Rect::new(x + a, line.y, b - a, line.h), 3.0, theme::SURFACE2);
            }
            c.text(&shown, Rect::new(x, r.y, r.w + shift + size, r.h), style);
            c.fill(Rect::new((x + caret).round(), line.y, 1.5, line.h), 0.0, Color { ..theme::ACCENT });
        });
    }
}

struct Clipboard;
impl Clipboard {
    fn open() -> Option<Clipboard> {
        // Another program may hold it for a moment.
        (0..5).find_map(|i| {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            unsafe { OpenClipboard(None) }.ok().map(|_| Clipboard)
        })
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn paste() -> Option<String> {
    let _open = Clipboard::open()?;
    unsafe {
        let memory = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?.0);
        let start = GlobalLock(memory) as *const u16;
        if start.is_null() {
            return None;
        }
        let text = cc_base::from_wide(std::slice::from_raw_parts(start, GlobalSize(memory) / 2));
        let _ = GlobalUnlock(memory);
        Some(text)
    }
}

/// Puts `text` on the clipboard.
pub fn copy_text(text: &str) {
    let wide = cc_base::wide(text);
    let Some(_open) = Clipboard::open() else { return };
    unsafe {
        let _ = EmptyClipboard();
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) else { return };
        let start = GlobalLock(memory) as *mut u16;
        if !start.is_null() {
            start.copy_from_nonoverlapping(wide.as_ptr(), wide.len());
            let _ = GlobalUnlock(memory);
            // The clipboard owns the memory from here on.
            let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(windows::Win32::Foundation::HANDLE(memory.0)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(vk: u16, ctrl: bool, shift: bool) -> Input {
        Input::Key { vk, ctrl, shift, alt: false }
    }
    fn typed(s: &str) -> TextField {
        let mut f = TextField::default();
        s.chars().for_each(|c| assert!(f.input(&Input::Char(c))));
        f
    }

    #[test]
    fn typing_and_deleting() {
        let mut f = typed("héllo wörld");
        f.input(&key(0x08, false, false));
        assert_eq!(f.text(), "héllo wörl");
        f.input(&key(0x08, true, false));
        assert_eq!(f.text(), "héllo ");
        f.input(&key(0x24, false, false));
        f.input(&key(0x2E, true, false));
        assert_eq!(f.text(), "");
        f.input(&key(0x08, false, false));
        f.input(&key(0x2E, false, false));
        assert_eq!(f.text(), "");
    }

    #[test]
    fn selection_is_replaced() {
        let mut f = typed("one two");
        f.input(&key(0x25, true, true));
        f.input(&Input::Char('X'));
        assert_eq!(f.text(), "one X");
        f.select_all();
        f.input(&Input::Char('y'));
        assert_eq!(f.text(), "y");
    }

    #[test]
    fn moving_over_the_ends_is_safe() {
        let mut f = typed("ab");
        for vk in [0x27, 0x27, 0x25, 0x25, 0x25, 0x25] {
            f.input(&key(vk, false, false));
            f.input(&key(vk, true, false));
        }
        f.input(&Input::Char('>'));
        assert_eq!(f.text(), ">ab");
    }

    #[test]
    fn secrets_stay_secret() {
        let mut f = TextField::secret();
        "two words".chars().for_each(|c| assert!(f.input(&Input::Char(c))));
        assert!(!format!("{f:?}").contains("two"));
        f.input(&key(0x25, true, false));
        assert_eq!(f.caret, 0, "a word jump does not tell where a word starts");
        f.select_all();
        assert!(f.input(&key(0x58, true, false)));
        assert_eq!(f.text(), "two words", "cutting would lose it, as nothing is copied");
    }

    #[test]
    fn length_is_bounded() {
        let mut f = typed(&"x".repeat(600));
        assert_eq!(f.text().len(), LONGEST);
        f.set(&"y".repeat(600));
        assert_eq!(f.text().len(), LONGEST);
        assert!(!f.input(&key(0x0D, false, false)), "Enter is left to the module");
    }
}
