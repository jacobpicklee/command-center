//! Windows' own clipboard history, on a thread that lives as long as the panel.
//!
//! What is in it is the user's business: nothing here is logged except error codes.

use cc_core::{Image, Result, log};
use std::os::windows::io::AsRawHandle;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use windows::ApplicationModel::DataTransfer::{
    Clipboard, ClipboardHistoryItem, ClipboardHistoryItemsResultStatus, SetHistoryItemAsContentStatus,
    StandardDataFormats,
};
use windows::Storage::Streams::{Buffer, DataReader, InputStreamOptions};
use windows::Win32::Foundation::{E_ACCESSDENIED, E_INVALIDARG, HANDLE, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::GetThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP,
};
use windows::core::Error;

/// Enough to search in. A copied file can have megabytes.
const LONGEST_TEXT: usize = 4_000;
const LARGEST_PICTURE: u64 = 64 << 20;
/// Between 1601, where WinRT's time starts, and 1970.
const EPOCH: i64 = 11_644_473_600;

/// Counts from the newest entry when the history was read. Stays the same when others are deleted.
pub type Number = usize;

/// Without `Debug`, as this is what the user copied and has no place in a log.
#[derive(Clone)]
pub enum Kind {
    /// The start of it.
    Text(String),
    Picture,
    Other,
}

#[derive(Clone)]
pub struct Entry {
    pub number: Number,
    pub kind: Kind,
    /// Seconds since 1970.
    pub time: i64,
}

pub enum News {
    /// The history is turned off or cannot be read.
    Unavailable,
    /// Newest first.
    Entries(Vec<Entry>),
    Picture(Number, Image),
    /// It is on the clipboard now, or not.
    Copied(bool),
    Deleted(Number),
}

enum Job {
    /// With the longer side in pixels.
    Picture(Number, u32),
    Copy(Number),
    Delete(Number),
}

/// Dropping it ends the thread once it is done with its current job.
pub struct History {
    jobs: Option<Sender<Job>>,
    thread: u32,
}

impl History {
    /// Reads the history and then waits for jobs. `tell` runs on the thread.
    pub fn open(tell: impl Fn(News) + Send + 'static) -> Result<History> {
        let (jobs, work) = channel();
        let thread = std::thread::Builder::new().name("cc-clipboard".into()).spawn(move || {
            cc_base::no_panic((), || run(&work, &tell));
        })?;
        Ok(History { jobs: Some(jobs), thread: unsafe { GetThreadId(HANDLE(thread.as_raw_handle())) } })
    }

    pub fn picture(&self, number: Number, longest: u32) {
        self.send(Job::Picture(number, longest));
    }

    /// Makes an entry what is on the clipboard.
    pub fn copy(&self, number: Number) {
        self.send(Job::Copy(number));
    }

    pub fn delete(&self, number: Number) {
        self.send(Job::Delete(number));
    }

    fn send(&self, job: Job) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(job);
            self.wake();
        }
    }

    fn wake(&self) {
        let _ = unsafe { PostThreadMessageW(self.thread, WM_APP, WPARAM(0), LPARAM(0)) };
    }
}

impl Drop for History {
    fn drop(&mut self) {
        self.jobs = None;
        self.wake();
    }
}

struct Com;

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn run(work: &Receiver<Job>, tell: &impl Fn(News)) {
    let mut message = MSG::default();
    // Makes the message queue, so that no wake-up gets lost.
    let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
    // The clipboard only talks to threads of this kind, and such a thread has to handle messages.
    if let Err(e) = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok() {
        log!("no clipboard history: {e}");
        return tell(News::Unavailable);
    }
    let _com = Com;
    let items = match read() {
        Ok(Some(items)) => items,
        Ok(None) => return tell(News::Unavailable),
        Err(e) => {
            log!("no clipboard history: {e}");
            return tell(News::Unavailable);
        }
    };
    tell(News::Entries(items.iter().enumerate().filter_map(|(i, item)| entry(i, item).ok()).collect()));
    loop {
        loop {
            match work.try_recv() {
                Ok(job) => carry_out(&items, job, tell),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if unsafe { GetMessageW(&mut message, None, 0, 0) }.0 <= 0 {
            return;
        }
        unsafe { DispatchMessageW(&message) };
    }
}

/// `None` while the user has the history turned off.
fn read() -> Result<Option<Vec<ClipboardHistoryItem>>> {
    if !Clipboard::IsHistoryEnabled()? {
        return Ok(None);
    }
    let result = Clipboard::GetHistoryItemsAsync()?.join()?;
    match result.Status()? {
        ClipboardHistoryItemsResultStatus::Success => {}
        ClipboardHistoryItemsResultStatus::ClipboardHistoryDisabled => return Ok(None),
        _ => return Err(E_ACCESSDENIED.into()),
    }
    let list = result.Items()?;
    (0..list.Size()?).map(|i| list.GetAt(i)).collect::<Result<_>>().map(Some)
}

fn entry(number: Number, item: &ClipboardHistoryItem) -> Result<Entry> {
    let content = item.Content()?;
    let kind = if content.Contains(&StandardDataFormats::Text()?)? {
        let text = content.GetTextAsync()?.join()?;
        let start = text.get(..text.len().min(LONGEST_TEXT)).unwrap_or_default();
        Kind::Text(String::from_utf16_lossy(start))
    } else if content.Contains(&StandardDataFormats::Bitmap()?)? {
        Kind::Picture
    } else {
        Kind::Other
    };
    Ok(Entry { number, kind, time: item.Timestamp()?.universal_time / 10_000_000 - EPOCH })
}

fn carry_out(items: &[ClipboardHistoryItem], job: Job, tell: &impl Fn(News)) {
    match job {
        Job::Picture(number, longest) => match items.get(number).map(|item| picture(item, longest)) {
            Some(Ok(image)) => tell(News::Picture(number, image)),
            Some(Err(e)) => log!("no preview of a copied picture: {e}"),
            None => {}
        },
        Job::Copy(number) => {
            let status = items.get(number).map(Clipboard::SetHistoryItemAsContent);
            if !matches!(status, Some(Ok(SetHistoryItemAsContentStatus::Success))) {
                log!("an entry of the clipboard history could not be copied");
            }
            tell(News::Copied(matches!(status, Some(Ok(SetHistoryItemAsContentStatus::Success)))));
        }
        Job::Delete(number) => {
            if items.get(number).is_some_and(|item| Clipboard::DeleteItemFromHistory(item).unwrap_or(false)) {
                tell(News::Deleted(number));
            } else {
                log!("an entry of the clipboard history could not be deleted");
            }
        }
    }
}

fn picture(item: &ClipboardHistoryItem, longest: u32) -> Result<Image> {
    let stream = item.Content()?.GetBitmapAsync()?.join()?.OpenReadAsync()?.join()?;
    let size = stream.Size()?;
    if size == 0 || size > LARGEST_PICTURE {
        return Err(Error::from(E_INVALIDARG));
    }
    let buffer = stream.ReadAsync(&Buffer::Create(size as u32)?, size as u32, InputStreamOptions::None)?.join()?;
    let mut bytes = vec![0; buffer.Length()? as usize];
    DataReader::FromBuffer(&buffer)?.ReadBytes(&mut bytes)?;
    Image::from_bytes(&bytes, longest)
}
