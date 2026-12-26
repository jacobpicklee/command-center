//! Borderless, see-through windows. A surface keeps its picture only while it is visible.

use crate::canvas::{Canvas, Dib, Gfx};
use crate::monitor::Monitor;
use crate::queue::{self, Button, Id, Input, Owner, Queued, SurfaceId};
use crate::{PxRect, Rect, desktop, fullscreen};
use cc_base::{log, no_panic};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Once, OnceLock};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, ABN_POSCHANGED, APPBARDATA, SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

const WM_APPBAR: u32 = WM_APP + 1;
const WM_RESERVE_AGAIN: u32 = WM_APP + 2;
const RESERVE_TIMER: usize = 1;
const LOOK_TIMER: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Never takes the keyboard from the active program.
    Bar,
    /// Takes the keyboard when shown, and reports `Input::Blur` when it loses it.
    Panel,
    /// Lies on the desktop, behind every other window, and never takes the keyboard. Reports `Input::Covered`.
    Desktop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
}

impl Edge {
    /// The part of `rc` along this edge.
    fn strip(self, rc: RECT, height: i32) -> RECT {
        match self {
            Edge::Top => RECT { bottom: rc.top + height, ..rc },
            Edge::Bottom => RECT { top: rc.bottom - height, ..rc },
        }
    }

    /// How far `inner` stays away from this edge of `outer`.
    fn gap(self, outer: RECT, inner: RECT) -> i32 {
        match self {
            Edge::Top => inner.top - outer.top,
            Edge::Bottom => outer.bottom - inner.bottom,
        }
    }
}

/// What to reserve next to a gap, so that both together keep `height` free. Explorer frees the gap as well if
/// we reserve nothing.
fn missing(height: i32, gap: i32) -> i32 {
    (height - gap).max(1)
}

/// Dropping it closes the window and gives reserved screen space back.
pub struct Surface {
    hwnd: HWND,
    kind: Kind,
    rect: PxRect,
    dib: Option<Dib>,
    shown: bool,
    state: Rc<Shared>,
}

/// What the window procedure may touch. Only cells, because Windows can call it at any moment.
struct Shared {
    owner: Owner,
    id: SurfaceId,
    kind: Kind,
    scale: Cell<f32>,
    hits: RefCell<Vec<(Id, Rect)>>,
    hover: Cell<Option<Id>>,
    pressed: Cell<Option<(Id, Button, bool)>>,
    /// `Input::Drag` was sent for what is pressed.
    dragged: Cell<bool>,
    tracking: Cell<bool>,
    /// Last pointer position, while it is over us.
    pointer: Cell<Option<(f32, f32)>>,
    /// Where the mouse was when it was last left alone, see `await_pointer`. On the desktop.
    resting: Cell<Option<(i32, i32)>>,
    /// The edge we keep free, how much of it, and where Explorer put us.
    reserved: Cell<Option<(Edge, i32)>>,
    moved_to: Cell<Option<i32>>,
    /// How far Explorer pushes us away from the edge although nothing is there.
    ignored: Cell<i32>,
    /// A fullscreen program covers our monitor.
    covered: Cell<bool>,
    /// See `Surface::follow_pointer`.
    follows: Cell<bool>,
}

impl Surface {
    /// Creates a hidden window. It appears at the first `draw`.
    pub(crate) fn new(owner: Owner, id: SurfaceId, kind: Kind, rect: PxRect, scale: f32) -> Result<Surface> {
        register_class();
        let state = Rc::new(Shared {
            owner,
            id,
            kind,
            scale: Cell::new(scale),
            hits: RefCell::default(),
            hover: Cell::new(None),
            pressed: Cell::new(None),
            dragged: Cell::new(false),
            tracking: Cell::new(false),
            pointer: Cell::new(None),
            resting: Cell::new(None),
            reserved: Cell::new(None),
            moved_to: Cell::new(None),
            ignored: Cell::new(0),
            covered: Cell::new(false),
            follows: Cell::new(false),
        });
        let style = WS_EX_LAYERED
            | WS_EX_TOOLWINDOW
            | match kind {
                Kind::Bar => WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                Kind::Panel => WS_EX_TOPMOST,
                Kind::Desktop => WS_EX_NOACTIVATE,
            };
        let hwnd = unsafe {
            let module = GetModuleHandleW(None)?;
            let title = w!("command-center");
            let (x, y, w, h) = (rect.x, rect.y, rect.w, rect.h);
            CreateWindowExW(style, CLASS, title, WS_POPUP, x, y, w, h, None, None, Some(module.into()), None)?
        };
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(state.clone()) as isize) };
        if kind == Kind::Desktop && !unsafe { RegisterShellHookWindow(hwnd) }.as_bool() {
            log!("this window may stay behind the desktop: {}", windows::core::Error::from_thread());
        }
        Ok(Surface { hwnd, kind, rect, dib: None, shown: false, state })
    }

    pub fn id(&self) -> SurfaceId {
        self.state.id
    }
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }
    pub fn rect(&self) -> PxRect {
        self.rect
    }
    pub fn scale(&self) -> f32 {
        self.state.scale.get()
    }
    pub fn visible(&self) -> bool {
        self.shown
    }
    /// Size in logical pixels.
    pub fn size(&self) -> (f32, f32) {
        (self.rect.w as f32 / self.scale(), self.rect.h as f32 / self.scale())
    }

    /// Where the clickable area `id` was last drawn.
    pub fn area(&self, id: Id) -> Option<Rect> {
        self.state.hits.borrow().iter().rev().find(|(i, _)| *i == id).map(|(_, r)| *r)
    }

    /// From logical pixels inside the surface to the desktop, for placing popups.
    pub fn to_screen(&self, r: Rect) -> PxRect {
        let s = self.scale();
        let at = |v: f32| (v * s).round() as i32;
        PxRect::new(self.rect.x + at(r.x), self.rect.y + at(r.y), at(r.w), at(r.h))
    }

    /// Moves or resizes. Call `draw` afterwards if the size changed.
    pub fn set_rect(&mut self, rect: PxRect) {
        if rect != self.rect {
            self.rect = rect;
            let flags = SWP_NOACTIVATE | SWP_NOZORDER;
            let _ = unsafe { SetWindowPos(self.hwnd, None, rect.x, rect.y, rect.w, rect.h, flags) };
        }
    }

    /// Call when a surface moves to another monitor, before drawing.
    pub fn set_monitor(&mut self, monitor: &Monitor) {
        self.state.scale.set(monitor.scale);
    }

    /// Paints everything again and shows the window if it was hidden.
    pub fn draw(&mut self, paint: impl FnOnce(&Canvas)) {
        if let Err(e) = self.try_draw(paint) {
            log!("draw failed: {e}");
        }
    }

    fn try_draw(&mut self, paint: impl FnOnce(&Canvas)) -> Result<()> {
        self.fit_dib()?;
        let Some(dib) = &self.dib else { return Ok(()) };
        let pressed = self.state.pressed.get().map(|p| p.0);
        let hits = Gfx::get()?.paint(dib, self.scale(), self.state.hover.get(), pressed, paint)?;
        *self.state.hits.borrow_mut() = hits;
        if let Some((x, y)) = self.state.pointer.get() {
            // What is under the pointer may have moved, as in a scrolled list.
            self.state.set_hover(self.state.area_at(x, y));
        }
        self.present(None)
    }

    /// For pictures of a whole screen: `paint` changes the pixels itself, and only those inside `changed`, which is
    /// in physical pixels from the top left. They are BGRA with premultiplied alpha, row by row from the top.
    pub fn draw_pixels(&mut self, changed: PxRect, paint: impl FnOnce(&mut [u8])) {
        let done = self.fit_dib().and_then(|()| {
            if let Some(dib) = &mut self.dib {
                paint(dib.bytes_mut());
            }
            self.present(Some(changed))
        });
        if let Err(e) = done {
            log!("draw failed: {e}");
        }
    }

    /// The picture has the size of the window from here on.
    fn fit_dib(&mut self) -> Result<()> {
        if let Some(y) = self.state.moved_to.take() {
            self.rect.y = y;
        }
        if self.dib.as_ref().is_none_or(|d| d.w != self.rect.w || d.h != self.rect.h) {
            self.dib = None;
            self.dib = Some(Dib::new(self.rect.w, self.rect.h)?);
        }
        Ok(())
    }

    /// Puts the picture on the screen, or only the part that changed.
    fn present(&mut self, changed: Option<PxRect>) -> Result<()> {
        let Some(dib) = &self.dib else { return Ok(()) };
        let changed = changed.map(RECT::from);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        let at = POINT { x: self.rect.x, y: self.rect.y };
        let size = SIZE { cx: self.rect.w, cy: self.rect.h };
        let from = POINT::default();
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            pptDst: &at,
            psize: &size,
            hdcSrc: dib.dc,
            pptSrc: &from,
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: changed.as_ref().map_or(std::ptr::null(), |r| r),
            ..Default::default()
        };
        unsafe { UpdateLayeredWindowIndirect(self.hwnd, &info) }.ok()?;
        if !self.shown {
            self.shown = true;
            if self.kind == Kind::Desktop {
                desktop::settle(self.hwnd, CLASS_NAME, true);
                // Something may be fullscreen already.
                self.state.look_soon(self.hwnd);
                return Ok(());
            }
            let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
            if self.kind == Kind::Panel {
                self.focus();
            }
        }
        Ok(())
    }

    /// Hides the window and frees its picture.
    pub fn hide(&mut self) {
        self.shown = false;
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        self.dib = None;
        self.state.hits.borrow_mut().clear();
        self.state.hover.set(None);
        self.state.pointer.set(None);
        self.state.pressed.set(None);
    }

    /// Reports every move of the pointer and every release, from the whole surface, and shows a cross as pointer.
    /// Such a surface gets no `Hover`, `Click` or `Drag`.
    pub fn follow_pointer(&mut self) {
        self.state.follows.set(true);
    }

    /// Nothing is under the pointer until it really moves. For a surface that opens or changes below a mouse nobody
    /// is using.
    pub fn await_pointer(&self) {
        self.state.resting.set(cursor());
        self.state.pointer.set(None);
        self.state.hover.set(None);
    }

    /// Takes the keyboard.
    pub fn focus(&self) {
        crate::grab::keyboard(self.hwnd);
    }

    /// Keeps other windows out of the space this bar covers, and moves behind fullscreen programs.
    pub fn reserve(&mut self, edge: Edge) {
        if self.state.reserved.replace(Some((edge, self.rect.h))).is_none()
            && !unsafe { RegisterShellHookWindow(self.hwnd) }.as_bool()
        {
            log!("this bar stays in front of fullscreen programs: {}", windows::core::Error::from_thread());
        }
        self.state.reserve(self.hwnd, true);
        if let Some(y) = self.state.moved_to.take() {
            self.rect.y = y;
        }
        // Something may be fullscreen already.
        self.state.step_aside(self.hwnd);
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if self.state.reserved.take().is_some() {
                SHAppBarMessage(ABM_REMOVE, &mut appbar(self.hwnd));
                let _ = DeregisterShellHookWindow(self.hwnd);
            } else if self.kind == Kind::Desktop {
                let _ = DeregisterShellHookWindow(self.hwnd);
            }
            let raw = SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0) as *const Shared;
            let _ = DestroyWindow(self.hwnd);
            if !raw.is_null() {
                drop(Rc::from_raw(raw));
            }
        }
    }
}

fn cursor() -> Option<(i32, i32)> {
    let mut at = POINT::default();
    unsafe { GetCursorPos(&mut at) }.ok()?;
    Some((at.x, at.y))
}

fn appbar(hwnd: HWND) -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: hwnd, uCallbackMessage: WM_APPBAR, ..Default::default() }
}

impl Shared {
    fn push(&self, input: Input) {
        queue::push(Queued::Surface(self.owner, self.id, input));
    }

    fn at(&self, lp: LPARAM) -> (f32, f32) {
        let s = self.scale.get();
        ((lp.0 & 0xffff) as i16 as f32 / s, ((lp.0 >> 16) & 0xffff) as i16 as f32 / s)
    }

    fn area_at(&self, x: f32, y: f32) -> Option<Id> {
        let hits = self.hits.try_borrow().ok()?;
        hits.iter().rev().find(|(_, r)| r.contains(x, y)).map(|(id, _)| *id)
    }

    fn set_hover(&self, id: Option<Id>) {
        if self.hover.replace(id) != id {
            self.push(Input::Hover(id));
        }
    }

    /// Registers with Explorer (again) and asks for the space. Explorer may move us if another bar
    /// is already on that edge.
    fn reserve(&self, hwnd: HWND, register: bool) {
        let Some((edge, height)) = self.reserved.get() else { return };
        unsafe {
            let mut data = appbar(hwnd);
            if register {
                SHAppBarMessage(ABM_REMOVE, &mut data);
            }
            // Right after the removal, this has only what others take.
            let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut monitor);
            if register {
                SHAppBarMessage(ABM_NEW, &mut data);
            }
            data.uEdge = if edge == Edge::Top { ABE_TOP } else { ABE_BOTTOM };
            let at_edge = edge.strip(monitor.rcMonitor, height);
            data.rc = at_edge;
            SHAppBarMessage(ABM_QUERYPOS, &mut data);
            let pushed = edge.gap(monitor.rcMonitor, data.rc);
            if register {
                // Explorer can go on pushing bars away from where a taskbar was, long after giving that space back.
                let nobody = edge.gap(monitor.rcMonitor, monitor.rcWork) == 0;
                self.ignored.set(if nobody { pushed } else { 0 });
                if nobody && pushed != 0 {
                    log!("Explorer keeps a bar {pushed} px away from an empty edge, going there anyway");
                }
            }
            let ignore = pushed != 0 && pushed == self.ignored.get();
            // It refuses a place at the edge, so then we reserve only what is missing next to its gap.
            data.rc = edge.strip(data.rc, if ignore { missing(height, pushed) } else { height });
            SHAppBarMessage(ABM_SETPOS, &mut data);
            let top = if ignore { at_edge.top } else { data.rc.top };
            let mut now = RECT::default();
            if GetWindowRect(hwnd, &mut now).is_ok() && now.top != top {
                self.moved_to.set(Some(top));
                let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE;
                let _ = SetWindowPos(hwnd, None, now.left, top, 0, 0, flags);
            }
        }
    }

    /// Looks at the windows once their order is final, which is a moment after Windows says that something changed.
    fn look_soon(&self, hwnd: HWND) {
        unsafe { SetTimer(Some(hwnd), LOOK_TIMER, 50, None) };
    }

    /// Back in front of the desktop, wherever that is now. Then tells whether something covers us.
    fn stay_on_desktop(&self, hwnd: HWND) {
        // Before the first `draw` there is nothing to see.
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return;
        }
        desktop::settle(hwnd, CLASS_NAME, false);
        let covered = fullscreen::covers_monitor_of(hwnd);
        if self.covered.replace(covered) != covered {
            self.push(Input::Covered(covered));
        }
    }

    /// Goes behind everything while a fullscreen program covers our monitor, and back to the front after that.
    fn step_aside(&self, hwnd: HWND) {
        let covered = fullscreen::covers_monitor_of(hwnd);
        if self.covered.replace(covered) != covered {
            let place = if covered { HWND_BOTTOM } else { HWND_TOPMOST };
            let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
            let _ = unsafe { SetWindowPos(hwnd, Some(place), 0, 0, 0, 0, flags) };
        }
    }

    fn message(&self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if self.follows.get() && self.follow(hwnd, msg, lp) {
            return Some(LRESULT(0));
        }
        match msg {
            WM_MOUSEMOVE => {
                if !self.tracking.replace(true) {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = unsafe { TrackMouseEvent(&mut track) };
                }
                // Windows also sends this when only the window below the pointer changed.
                if self.resting.get().is_some() && self.resting.get() == cursor() {
                    return Some(LRESULT(0));
                }
                self.resting.set(None);
                let (x, y) = self.at(lp);
                self.pointer.set(Some((x, y)));
                self.set_hover(self.area_at(x, y));
                if let Some((id, Button::Left, _)) = self.pressed.get() {
                    self.dragged.set(true);
                    self.push(Input::Drag { id, x, y });
                }
            }
            WM_MOUSELEAVE => {
                self.tracking.set(false);
                self.pointer.set(None);
                self.set_hover(None);
            }
            WM_LBUTTONDOWN => self.down(hwnd, Button::Left, lp, false),
            WM_LBUTTONDBLCLK => self.down(hwnd, Button::Left, lp, true),
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => self.down(hwnd, Button::Right, lp, false),
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => self.down(hwnd, Button::Middle, lp, false),
            WM_LBUTTONUP => self.up(Button::Left, lp),
            WM_RBUTTONUP => self.up(Button::Right, lp),
            WM_MBUTTONUP => self.up(Button::Middle, lp),
            WM_CAPTURECHANGED => {
                let pressed = self.pressed.take();
                self.end_drag(pressed);
            }
            WM_MOUSEWHEEL => {
                let delta = (wp.0 >> 16) as u16 as i16 as f32 / WHEEL_DELTA as f32;
                self.push(Input::Wheel { id: self.hover.get(), delta });
            }
            WM_MOUSEACTIVATE if self.kind != Kind::Panel => return Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_ACTIVATE if self.kind == Kind::Panel && wp.0 & 0xffff == 0 => {
                if !crate::grab::is_passing(HWND(lp.0 as *mut _)) {
                    self.push(Input::Blur);
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let held = |k: u16| unsafe { GetKeyState(k as i32) } < 0;
                self.push(Input::Key {
                    vk: wp.0 as u16,
                    ctrl: held(VK_CONTROL.0),
                    shift: held(VK_SHIFT.0),
                    alt: held(VK_MENU.0),
                });
            }
            WM_CHAR => self.char(wp.0 as u16),
            // Alt on its own would open a window menu we do not have.
            WM_SYSCOMMAND if wp.0 & 0xfff0 == SC_KEYMENU as usize => {}
            WM_SYSCHAR => {}
            WM_APPBAR => {
                if wp.0 as u32 == ABN_POSCHANGED {
                    // Comes in bursts, and answering at once can start a loop with another bar.
                    unsafe { SetTimer(Some(hwnd), RESERVE_TIMER, 200, None) };
                }
            }
            WM_TIMER if wp.0 == RESERVE_TIMER => {
                let _ = unsafe { KillTimer(Some(hwnd), RESERVE_TIMER) };
                self.reserve(hwnd, false);
            }
            WM_TIMER if wp.0 == LOOK_TIMER => {
                let _ = unsafe { KillTimer(Some(hwnd), LOOK_TIMER) };
                match self.kind {
                    Kind::Desktop => self.stay_on_desktop(hwnd),
                    _ => self.step_aside(hwnd),
                }
            }
            WM_RESERVE_AGAIN => self.reserve(hwnd, true),
            _ if msg == crate::app::taskbar_created() => {
                if self.reserved.get().is_some() {
                    let _ = unsafe { PostMessageW(Some(hwnd), WM_RESERVE_AGAIN, WPARAM(0), LPARAM(0)) };
                }
                if self.kind == Kind::Desktop {
                    self.look_soon(hwnd);
                }
            }
            // Windows came, went or changed places. Besides the documented codes, 53 and 54 come when any window
            // starts and stops covering its monitor. A new title (6) is the one that comes often.
            _ if msg == shell_hook() => {
                if wp.0 as u32 & 0x7fff != HSHELL_REDRAW {
                    self.look_soon(hwnd);
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    /// The pointer on a surface that follows it. True if that was all.
    fn follow(&self, hwnd: HWND, msg: u32, lp: LPARAM) -> bool {
        let (x, y) = self.at(lp);
        let button = match msg {
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP => Button::Left,
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_RBUTTONUP => Button::Right,
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK | WM_MBUTTONUP => Button::Middle,
            WM_MOUSEMOVE => {
                self.push(Input::Move { x, y });
                return true;
            }
            WM_SETCURSOR => {
                unsafe { SetCursor(LoadCursorW(None, IDC_CROSS).ok()) };
                return true;
            }
            _ => return false,
        };
        if matches!(msg, WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP) {
            let _ = unsafe { ReleaseCapture() };
            self.push(Input::Up { button, x, y });
        } else {
            unsafe { SetCapture(hwnd) };
            self.push(Input::Down { id: None, button, x, y });
        }
        true
    }

    fn down(&self, hwnd: HWND, button: Button, lp: LPARAM, double: bool) {
        let (x, y) = self.at(lp);
        let id = self.area_at(x, y);
        self.set_hover(id);
        if let Some(id) = id {
            unsafe { SetCapture(hwnd) };
            self.pressed.set(Some((id, button, double)));
            self.dragged.set(false);
        }
        self.push(Input::Down { id, button, x, y });
    }

    fn up(&self, button: Button, lp: LPARAM) {
        let (x, y) = self.at(lp);
        let pressed = self.pressed.take();
        self.end_drag(pressed);
        let _ = unsafe { ReleaseCapture() };
        if let Some((id, b, double)) = pressed
            && b == button
            && self.area_at(x, y) == Some(id)
        {
            self.push(Input::Click { id, button, x, y, double });
        }
    }

    fn end_drag(&self, pressed: Option<(Id, Button, bool)>) {
        if self.dragged.take()
            && let Some((id, ..)) = pressed
        {
            self.push(Input::Dropped { id });
        }
    }

    fn char(&self, unit: u16) {
        thread_local!(static HIGH: Cell<u16> = const { Cell::new(0) });
        let high = HIGH.replace(0);
        let c = match unit {
            0xD800..0xDC00 => {
                HIGH.set(unit);
                return;
            }
            0xDC00..0xE000 => char::decode_utf16([high, unit]).next().and_then(|c| c.ok()),
            _ => char::from_u32(unit as u32),
        };
        if let Some(c) = c.filter(|c| !c.is_control()) {
            self.push(Input::Char(c));
        }
    }
}

/// What a window gets after `RegisterShellHookWindow`.
fn shell_hook() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) })
}

const CLASS: windows::core::PCWSTR = w!("CommandCenterSurface");
const CLASS_NAME: &str = "CommandCenterSurface";

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(procedure),
            hInstance: GetModuleHandleW(None).map(Into::into).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
    });
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Shared;
    if !raw.is_null() {
        // Hold a reference, so dropping the surface from inside a message cannot free it under us.
        let state = unsafe {
            Rc::increment_strong_count(raw);
            Rc::from_raw(raw)
        };
        if let Some(result) = no_panic(None, || state.message(hwnd, msg, wp, lp)) {
            return result;
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: RECT = RECT { left: 2560, top: -81, right: 3640, bottom: 1839 };

    #[test]
    fn strips_and_gaps_are_at_their_edge() {
        let (top, bottom) = (Edge::Top.strip(MONITOR, 46), Edge::Bottom.strip(MONITOR, 48));
        assert_eq!((top.top, top.bottom), (-81, -35));
        assert_eq!((bottom.top, bottom.bottom), (1791, 1839));
        assert_eq!((Edge::Top.gap(MONITOR, top), Edge::Bottom.gap(MONITOR, bottom)), (0, 0));
        let pushed = RECT { top: -31, bottom: 1791, ..MONITOR };
        assert_eq!((Edge::Top.gap(MONITOR, pushed), Edge::Bottom.gap(MONITOR, pushed)), (50, 48));
    }

    #[test]
    fn a_gap_and_the_rest_make_up_the_bar() {
        assert_eq!(missing(48, 30), 18);
        assert_eq!(missing(48, 48), 1);
        assert_eq!(missing(48, 60), 1);
    }
}
