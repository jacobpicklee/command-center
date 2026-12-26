//! Only this module, on a temporary config, with Windows' real clipboard history. Holds the desktop lock.
//!
//! `live` copies two texts of its own, pastes one of them into a window of its own through the panel, deletes the
//! other one, and then opens and closes the panel 40 times and reports memory. Everything it copied leaves the
//! history again, and the clipboard gets back what was on it. Ends when somebody moves the mouse during the rounds.
//!
//! `live hand [seconds]` only waits for Win+V.
//!
//! Prints counts and whether things worked, never what is on the clipboard.

use cc_core::{Action, App, Ctx, Event, Module, ModuleDef, Part, Result};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;
use windows::ApplicationModel::DataTransfer::{Clipboard, ClipboardHistoryItem, DataPackage, StandardDataFormats};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId, GetProcessHandleCount};
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_MOUSE, SendInput, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, w};

const STEP: u32 = 1;
const END: u32 = 2;
const CYCLES: usize = 40;

static TEST: &[ModuleDef] = &[
    CLIPBOARD,
    ModuleDef {
        id: "driver",
        name: "",
        about: "",
        listed: false,
        parts: &[Part { name: "driver", load: Driver::load }],
    },
];
static HAND: &[ModuleDef] = &[
    CLIPBOARD,
    ModuleDef { id: "clock", name: "", about: "", listed: false, parts: &[Part { name: "clock", load: clock }] },
];
const CLIPBOARD: ModuleDef = ModuleDef {
    id: "clipboard",
    name: "Clipboard",
    about: "",
    listed: true,
    parts: &[Part { name: "clipboard", load: cc_clipboard::load }],
};

struct Clock(Ctx);

fn clock(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let seconds = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(50);
    ctx.once(END, Duration::from_secs(seconds));
    Ok(Box::new(Clock(ctx.clone())))
}

impl Module for Clock {
    fn event(&mut self, event: Event) {
        if let Event::Timer(END) = event {
            println!("{}", usage());
            self.0.quit();
        }
    }
}

/// Our own entries start like this, so that nothing else is ever touched.
fn mark() -> String {
    format!("cc-clipboard-test-{}", std::process::id())
}

fn ours() -> Result<Vec<ClipboardHistoryItem>> {
    let items = Clipboard::GetHistoryItemsAsync()?.join()?.Items()?;
    let is_ours = |item: &ClipboardHistoryItem| -> Result<bool> {
        let content = item.Content()?;
        Ok(content.Contains(&StandardDataFormats::Text()?)?
            && content.GetTextAsync()?.join()?.to_string_lossy().starts_with(&mark()))
    };
    let all = (0..items.Size()?).map(|i| items.GetAt(i)).collect::<Result<Vec<_>>>()?;
    Ok(all.into_iter().filter(|i| is_ours(i).unwrap_or(false)).collect())
}

fn copy(text: &str) -> Result<()> {
    let package = DataPackage::new()?;
    package.SetText(&text.into())?;
    Clipboard::SetContent(&package)?;
    Clipboard::Flush()
}

/// What was on the clipboard, byte by byte. Formats that are made from others are left out.
struct Before(Vec<(u32, Vec<u8>)>);

impl Before {
    fn read() -> Result<Before> {
        let mut formats = Vec::new();
        unsafe {
            OpenClipboard(None)?;
            let mut format = 0;
            loop {
                format = EnumClipboardFormats(format);
                if format == 0 {
                    break;
                }
                // Bitmaps, metafiles and palettes are handles of another kind. The bytes come as CF_DIB too.
                if matches!(format, 2 | 3 | 9 | 14 | 0x80..=0x8E | 0x300..=0x3FF) {
                    continue;
                }
                let Ok(data) = GetClipboardData(format) else { continue };
                let memory = HGLOBAL(data.0);
                let (size, from) = (GlobalSize(memory), GlobalLock(memory).cast::<u8>());
                if !from.is_null() {
                    formats.push((format, std::slice::from_raw_parts(from, size).to_vec()));
                    let _ = GlobalUnlock(memory);
                }
            }
            CloseClipboard()?;
        }
        Ok(Before(formats))
    }

    /// Without a second entry in the history.
    fn restore(&self, owner: HWND) -> Result<()> {
        let hide = unsafe { RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")) };
        let hidden = (hide, vec![0u8; 4]);
        unsafe {
            OpenClipboard(Some(owner))?;
            EmptyClipboard()?;
            for (format, bytes) in self.0.iter().filter(|(f, _)| *f != hide).chain([&hidden]) {
                let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))?;
                let to = GlobalLock(memory).cast::<u8>();
                if !to.is_null() {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
                    let _ = GlobalUnlock(memory);
                }
                if SetClipboardData(*format, Some(HANDLE(memory.0))).is_err() {
                    let _ = GlobalFree(Some(memory));
                }
            }
            CloseClipboard()
        }
    }
}

/// A window with a text field, on a thread of its own, as another program would have.
fn text_window() -> Option<(isize, isize)> {
    unsafe extern "system" fn procedure(hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            if m == WM_ACTIVATE && wp.0 & 0xffff != 0 {
                let _ = GetWindow(hwnd, GW_CHILD).and_then(|edit| SetFocus(Some(edit)));
                return LRESULT(0);
            }
            if m == WM_DESTROY {
                PostQuitMessage(0);
            }
            DefWindowProcW(hwnd, m, wp, lp)
        }
    }
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || unsafe {
        let make = || -> Result<(HWND, HWND)> {
            let module = GetModuleHandleW(None)?.into();
            let class = w!("CcClipboardTest");
            let cursor = LoadCursorW(None, IDC_ARROW)?;
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: module,
                lpszClassName: class,
                hCursor: cursor,
                ..Default::default()
            });
            let (title, style) = (w!("Clipboard test"), WS_OVERLAPPEDWINDOW | WS_VISIBLE);
            let top = WS_EX_TOPMOST;
            let window = CreateWindowExW(top, class, title, style, 100, 100, 500, 120, None, None, Some(module), None)?;
            let style = WS_CHILD | WS_VISIBLE | WS_BORDER;
            let edit = CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                w!(""),
                style,
                10,
                10,
                460,
                30,
                Some(window),
                None,
                Some(module),
                None,
            )?;
            // Windows refuses unless this process had the last input, so send an empty one.
            let nothing = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
            SendInput(&[nothing], size_of::<INPUT>() as i32);
            let _ = SetForegroundWindow(window);
            let _ = SetFocus(Some(edit));
            Ok((window, edit))
        };
        let Ok((window, edit)) = make() else { return };
        let _ = tell.send((window.0 as isize, edit.0 as isize));
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    });
    told.recv_timeout(Duration::from_secs(3)).ok()
}

fn text_of(edit: isize) -> String {
    let mut text = [0u16; 512];
    let size = WPARAM(text.len());
    let n = unsafe { SendMessageW(HWND(edit as _), WM_GETTEXT, Some(size), Some(LPARAM(text.as_mut_ptr() as isize))) };
    String::from_utf16_lossy(text.get(..n.0 as usize).unwrap_or_default())
}

/// The module's panel, if it is up.
fn panel() -> Option<HWND> {
    unsafe extern "system" fn find(hwnd: HWND, out: LPARAM) -> BOOL {
        let mut class = [0u16; 64];
        let length = unsafe { GetClassNameW(hwnd, &mut class) }.max(0) as usize;
        let is_panel = String::from_utf16_lossy(&class[..length]) == "CommandCenterSurface"
            && unsafe { IsWindowVisible(hwnd) }.as_bool();
        if is_panel {
            unsafe { *(out.0 as *mut HWND) = hwnd };
        }
        (!is_panel).into()
    }
    let mut found = HWND::default();
    let _ = unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(find), LPARAM(&raw mut found as isize)) };
    (!found.is_invalid()).then_some(found)
}

fn post(message: u32, value: usize) {
    if let Some(hwnd) = panel() {
        let _ = unsafe { PostMessageW(Some(hwnd), message, WPARAM(value), LPARAM(0)) };
    }
}

fn type_text(text: &str) {
    text.chars().for_each(|c| post(WM_CHAR, c as usize));
}

fn pointer() -> (i32, i32) {
    let mut at = POINT::default();
    let _ = unsafe { GetCursorPos(&mut at) };
    (at.x, at.y)
}

fn usage() -> String {
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let mut handles = 0;
    unsafe {
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let process = GetCurrentProcess();
        let _ = K32GetProcessMemoryInfo(process, (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(), size);
        let _ = GetProcessHandleCount(process, &mut handles);
    }
    format!("{:.2} MB private, {handles} handles", memory.PrivateUsage as f64 / (1024.0 * 1024.0))
}

struct Driver {
    ctx: Ctx,
    before: Before,
    window: isize,
    edit: isize,
    step: usize,
    cycle: usize,
    /// Where the pointer was when the rounds began.
    pointer: Option<(i32, i32)>,
}

impl Driver {
    fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
        println!("start: {}", usage());
        let before = Before::read()?;
        let (window, edit) = text_window().ok_or_else(windows::core::Error::empty)?;
        ctx.once(STEP, Duration::from_millis(700));
        // Should a step never come.
        ctx.once(END, Duration::from_secs(50));
        Ok(Box::new(Driver { ctx: ctx.clone(), before, window, edit, step: 0, cycle: 0, pointer: None }))
    }

    fn in_front(&self) -> bool {
        unsafe { GetForegroundWindow() }.0 as isize == self.window
    }

    fn step(&mut self) -> Result<()> {
        let mut wait = 300;
        match self.step {
            0 => copy(&format!("{} first", mark()))?,
            1 => copy(&format!("{} second", mark()))?,
            2 => {
                println!("our entries in the history: {} of 2", ours()?.len());
                println!("the test window is in front: {}", self.in_front());
                if !self.in_front() {
                    return Err(windows::core::Error::empty());
                }
                self.ctx.act(Action::Clipboard);
            }
            3 => {
                println!("panel: {}, {}", panel().is_some(), usage());
                type_text("FIRST ");
                type_text(&mark());
            }
            4 => {
                // Pasting waits for these to be up, which they are.
                post(WM_KEYDOWN, 0x0D);
                wait = 600;
            }
            5 => {
                println!("panel gone: {}, window in front: {}", panel().is_none(), self.in_front());
                println!("pasted the right one: {}", text_of(self.edit) == format!("{} first", mark()));
                self.ctx.act(Action::Clipboard);
            }
            6 => {
                type_text("second ");
                type_text(&mark());
            }
            7 => post(WM_KEYDOWN, 0x2E),
            8 => {
                post(WM_KEYDOWN, 0x1B);
                let left = ours()?;
                println!("after deleting one: {} left", left.len());
            }
            9 => println!("closed: {}, nothing more was pasted: {}", panel().is_none(), {
                text_of(self.edit) == format!("{} first", mark())
            }),
            // Two steps for each round.
            _ if self.cycle < CYCLES => {
                if *self.pointer.get_or_insert_with(pointer) != pointer() {
                    println!("somebody uses the PC, so the test ends here");
                    return Err(windows::core::Error::empty());
                }
                if panel().is_some() {
                    self.cycle += 1;
                    post(WM_KEYDOWN, 0x1B);
                    if self.cycle == 1 || self.cycle.is_multiple_of(10) {
                        println!("open, round {}: {}", self.cycle, usage());
                    }
                } else {
                    self.ctx.act(Action::Clipboard);
                }
                wait = 200;
            }
            _ => {
                println!("end: {}", usage());
                self.ctx.quit();
                return Ok(());
            }
        }
        self.step += 1;
        self.ctx.once(STEP, Duration::from_millis(wait));
        Ok(())
    }
}

impl Module for Driver {
    fn event(&mut self, event: Event) {
        match event {
            Event::Timer(STEP) => {
                if let Err(e) = self.step() {
                    println!("stopped at step {}: {e}", self.step);
                    self.ctx.quit();
                }
            }
            Event::Timer(END) => self.ctx.quit(),
            _ => {}
        }
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        let deleted =
            ours().unwrap_or_default().iter().filter(|i| Clipboard::DeleteItemFromHistory(*i).is_ok()).count();
        println!("deleted our last {deleted}; left: {}", ours().map_or(0, |o| o.len()));
        println!("clipboard as before: {}", self.before.restore(HWND(self.window as _)).is_ok());
        let _ = unsafe { PostMessageW(Some(HWND(self.window as _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

/// The desktop lock, given back on every way out.
struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn main() -> Result<()> {
    let lock = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/live-desktop.lock");
    if std::fs::create_dir(&lock).is_err() {
        println!("somebody else holds target\\live-desktop.lock");
        return Ok(());
    }
    let _lock = Lock(lock);
    let hand = std::env::args().nth(1).is_some_and(|a| a == "hand");
    let config = std::env::temp_dir().join("cc-clipboard-live.toml");
    let hotkeys = "[hotkeys]\noverlay = \"Ctrl+Alt+Shift+F23\"\nlauncher = \"Ctrl+Alt+Shift+F24\"\n";
    std::fs::write(&config, hotkeys)?;
    App::with_config(if hand { HAND } else { TEST }, |_| {}, config.clone())?.run();
    Ok(std::fs::remove_file(config)?)
}
