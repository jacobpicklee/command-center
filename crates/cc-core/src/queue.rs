//! Everything that can happen, waiting for the main loop to hand it to a module.

use std::any::Any;
use std::cell::RefCell;
use std::collections::VecDeque;

/// Names a clickable area. Each module picks its own numbers.
pub type Id = u32;
/// Unique for the life of the program.
pub type SurfaceId = u32;
/// One loaded module part. Never reused, so late messages for an unloaded module are dropped.
pub(crate) type Owner = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// Positions are logical pixels from the surface's top left.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    /// The area under the pointer changed. Redraw if hover looks different.
    Hover(Option<Id>),
    /// Button pressed. Most code wants `Click` instead.
    Down { id: Option<Id>, button: Button, x: f32, y: f32 },
    /// Pressed and released on the same area.
    Click { id: Id, button: Button, x: f32, y: f32, double: bool },
    /// Pointer moved with the left button held since `id` was pressed, even outside the surface.
    Drag { id: Id, x: f32, y: f32 },
    /// The left button was let go after `Drag`, wherever that was, or something else took the pointer away.
    Dropped { id: Id },
    /// Pointer moved, even outside the surface while a button is held. Only after `Surface::follow_pointer`.
    Move { x: f32, y: f32 },
    /// Button let go, wherever that was. Only after `Surface::follow_pointer`.
    Up { button: Button, x: f32, y: f32 },
    /// Wheel notches, positive is away from the user.
    Wheel { id: Option<Id>, delta: f32 },
    /// A key that is not text, as a virtual key code.
    Key { vk: u16, ctrl: bool, shift: bool, alt: bool },
    /// Text input, never a control character.
    Char(char),
    /// A panel lost the keyboard: the user clicked somewhere else.
    Blur,
    /// Something fullscreen covers this `Kind::Desktop` surface, or no longer does.
    Covered(bool),
}

pub(crate) enum Queued {
    Surface(Owner, SurfaceId, Input),
    Message(Owner, Box<dyn Any + Send>),
    Timer(usize),
    Hotkey(i32),
    DisplayChanged,
    WorkAreaChanged,
    ExplorerRestarted,
    Resumed,
    TimeChanged,
    Quit,
}

thread_local! {
    static QUEUE: RefCell<VecDeque<Queued>> = const { RefCell::new(VecDeque::new()) };
}

pub(crate) fn push(item: Queued) {
    QUEUE.with_borrow_mut(|q| {
        // Only the last of several pointer positions matters.
        if let (
            Some(Queued::Surface(_, s0, Input::Drag { x, y, .. } | Input::Move { x, y })),
            Queued::Surface(_, s1, Input::Drag { x: nx, y: ny, .. } | Input::Move { x: nx, y: ny }),
        ) = (q.back_mut(), &item)
            && s0 == s1
        {
            (*x, *y) = (*nx, *ny);
            return;
        }
        q.push_back(item);
    });
}

pub(crate) fn pop() -> Option<Queued> {
    QUEUE.with_borrow_mut(|q| q.pop_front())
}
