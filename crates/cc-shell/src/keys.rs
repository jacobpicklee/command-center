//! Takes the Win key, Win+A, Win+N, Win+V and the volume keys from Windows while a [`Claim`] exists.
//!
//! Windows keeps its own behaviour while an admin window is in front, because it hides those key
//! presses from us, and whenever our hook is gone.

mod hook;
mod machine;
mod send;

use cc_base::{Callback, log};
use hook::Hook;
use machine::Claimed;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use windows::Win32::Foundation::HWND;
use windows::core::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combo {
    /// Win pressed and released with nothing in between.
    WinTap,
    WinA,
    WinN,
    WinV,
    /// The volume keys on their own, whatever else is held. The two that change it repeat.
    Mute,
    VolumeDown,
    VolumeUp,
}

impl Combo {
    const ALL: [Combo; 7] =
        [Combo::WinTap, Combo::WinA, Combo::WinN, Combo::WinV, Combo::Mute, Combo::VolumeDown, Combo::VolumeUp];

    fn from_index(i: usize) -> Option<Combo> {
        Combo::ALL.get(i).copied()
    }
}

/// Dropping it gives the combos back to Windows.
pub struct Claim {
    id: u64,
}

struct Entry {
    id: u64,
    combos: Claimed,
    on: Callback<Combo>,
}

/// Held while the hook thread starts or stops. The hook thread itself never takes this one.
static HOOK: Mutex<Option<Hook>> = Mutex::new(None);
static CLAIMS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// Calls `on` for each of `combos`, from the hook thread. If two claims want the same combo, the newer
/// one gets it until it is dropped.
pub fn claim(combos: &[Combo], on: Callback<Combo>) -> Result<Claim> {
    let mut hook = lock(&HOOK);
    if !hook.as_ref().is_some_and(Hook::is_running) {
        *hook = None;
        *hook = Some(Hook::start(fire)?);
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    update(|claims| claims.push(Entry { id, combos: Claimed::of(combos), on }));
    Ok(Claim { id })
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut hook = lock(&HOOK);
        if update(|claims| claims.retain(|c| c.id != self.id)) == 0 {
            *hook = None;
        }
    }
}

/// Call after sleep: Windows may have dropped the hook without telling us.
pub fn renew() {
    if let Some(hook) = lock(&HOOK).as_ref() {
        hook.renew();
    }
}

/// While this window hangs, the combos go to Windows. `Guard::spawn` sets it.
pub(crate) fn set_ui(hwnd: HWND) {
    hook::set_ui(hwnd);
}

/// Does what Windows would do for this combo, whether or not it is claimed.
pub fn send_native(combo: Combo) {
    send::native(combo);
}

/// Presses Ctrl+V in whatever program has the keyboard. Make sure first that it is the right one.
pub fn paste() {
    send::paste();
}

/// Returns how many claims are left.
fn update(change: impl FnOnce(&mut Vec<Entry>)) -> usize {
    let mut claims = lock(&CLAIMS);
    change(&mut claims);
    hook::set_claimed(Claimed(claims.iter().fold(0, |bits, c| bits | c.combos.0)));
    claims.len()
}

fn fire(combo: Combo) {
    let on = lock(&CLAIMS).iter().rev().find(|c| c.combos.has(combo)).map(|c| c.on.clone());
    match on {
        Some(on) => on(combo),
        None => log!("{combo:?} arrived after its claim was dropped"),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combos_survive_the_trip_through_a_message() {
        for combo in Combo::ALL {
            assert_eq!(Combo::from_index(combo as usize), Some(combo));
            assert!(Claimed::of(&[combo]).has(combo));
        }
        assert_eq!(Combo::from_index(Combo::ALL.len()), None);
    }
}
