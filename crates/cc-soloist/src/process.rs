//! Processes that end with us, and waiting without a tick.

use crate::log;
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString, c_void};
use std::fs::File;
use std::io::{self, Read};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::JobObjects::{
    CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateEventW, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST, PROCESS_INFORMATION, ResetEvent,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, SetEvent, UpdateProcThreadAttribute, WaitForMultipleObjects,
    WaitForSingleObject,
};
use windows::core::{PCWSTR, PWSTR, Result};

const TAIL: usize = 8 * 1024;

pub fn raw(handle: &impl AsRawHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

fn owned(handle: HANDLE) -> OwnedHandle {
    unsafe { OwnedHandle::from_raw_handle(handle.0) }
}

/// Which of `handles` is ready, or `None` after `limit`. With several ready it is the first.
pub fn wait(handles: &[HANDLE], limit: Option<Duration>) -> Option<usize> {
    // Rounded up, or the last fraction of a millisecond would be a busy loop.
    let ms = limit.map_or(INFINITE, |l| l.as_nanos().div_ceil(1_000_000).min(u128::from(INFINITE - 1)) as u32);
    let event = unsafe { WaitForMultipleObjects(handles, false, ms) };
    if event == WAIT_TIMEOUT {
        return None;
    }
    let ready = event.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
    if ready < handles.len() {
        return Some(ready);
    }
    // Only with a bad handle. Slow is better than a loop that never rests.
    log!("waiting failed: {}", windows::core::Error::from_thread());
    thread::sleep(limit.unwrap_or(Duration::from_secs(1)).min(Duration::from_secs(1)));
    None
}

/// Waits for a thread, but not forever: a Windows call that never returns must not freeze the one who is leaving.
pub fn join(thread: JoinHandle<()>, ms: u32) {
    if unsafe { WaitForSingleObject(raw(&thread), ms) } == WAIT_OBJECT_0 {
        let _ = thread.join();
    } else {
        log!("{:?} did not stop in time; leaving it behind", thread.thread().name());
    }
}

/// Stays set until somebody resets it.
pub struct Event(OwnedHandle);

impl Event {
    pub fn new() -> Result<Event> {
        Ok(Event(owned(unsafe { CreateEventW(None, true, false, None)? })))
    }

    pub fn set(&self) {
        let _ = unsafe { SetEvent(self.handle()) };
    }

    pub fn reset(&self) {
        let _ = unsafe { ResetEvent(self.handle()) };
    }

    pub fn is_set(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle(), 0) == WAIT_OBJECT_0 }
    }

    pub fn handle(&self) -> HANDLE {
        raw(&self.0)
    }
}

/// A process in a job of its own. The job holds the process from its first instruction, and we have its only handle.
/// So Windows ends the process, and whatever that has started, when this is dropped and also when we are killed.
pub struct Child {
    process: OwnedHandle,
    job: OwnedHandle,
    pub id: u32,
}

/// The standard handle that is connected to us. The other two lead nowhere.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Piped {
    Stdin,
    Stderr,
}

impl Child {
    pub fn start(exe: &Path, args: &[OsString], piped: Piped) -> io::Result<(Child, File)> {
        let job = job()?;
        let nothing = File::options().read(true).write(true).open(r"\\.\NUL")?;
        let (reader, writer) = io::pipe()?;
        let (ours, theirs) = match piped {
            Piped::Stdin => (OwnedHandle::from(writer), OwnedHandle::from(reader)),
            Piped::Stderr => (OwnedHandle::from(reader), OwnedHandle::from(writer)),
        };
        // Only those two: anything else that happens to be inheritable stays with us.
        let handles = [raw(&nothing), raw(&theirs)];
        for handle in handles {
            unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)? };
        }
        let jobs = [raw(&job)];
        let list = Attributes::new(&handles, &jobs)?;
        let mut info = STARTUPINFOEXW { lpAttributeList: list.as_ptr(), ..Default::default() };
        let start = &mut info.StartupInfo;
        start.cb = size_of::<STARTUPINFOEXW>() as u32;
        start.dwFlags = STARTF_USESTDHANDLES;
        (start.hStdInput, start.hStdOutput, start.hStdError) = match piped {
            Piped::Stdin => (handles[1], handles[0], handles[0]),
            Piped::Stderr => (handles[0], handles[0], handles[1]),
        };
        let path: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
        let mut line = command_line(exe, args);
        let mut created = PROCESS_INFORMATION::default();
        unsafe {
            CreateProcessW(
                PCWSTR(path.as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                true,
                CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
                None,
                None,
                (&raw const info).cast(),
                &mut created,
            )?;
        }
        drop(owned(created.hThread));
        Ok((Child { process: owned(created.hProcess), job, id: created.dwProcessId }, File::from(ours)))
    }

    /// Ready when the process has ended.
    pub fn handle(&self) -> HANDLE {
        raw(&self.process)
    }

    /// `None` while it runs.
    pub fn exit_code(&self) -> Option<u32> {
        let mut code = 0;
        wait(&[self.handle()], Some(Duration::ZERO))?;
        unsafe { GetExitCodeProcess(self.handle(), &mut code) }.ok().map(|_| code)
    }

    /// Calls `then` on a thread of its own once the process has ended.
    pub fn on_exit(&self, then: impl FnOnce() + Send + 'static) -> io::Result<JoinHandle<()>> {
        let process = self.process.try_clone()?;
        thread::Builder::new().name("soloist-exit".into()).spawn(move || {
            unsafe { WaitForSingleObject(raw(&process), INFINITE) };
            then();
        })
    }

    /// Without a window there is nothing to ask it to close, so this is the only way.
    pub fn kill(&self) {
        unsafe {
            let _ = TerminateJobObject(raw(&self.job), 1);
            WaitForSingleObject(self.handle(), 1_000);
        }
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.kill();
    }
}

fn job() -> Result<OwnedHandle> {
    unsafe {
        let job = owned(CreateJobObjectW(None, None)?);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = size_of_val(&limits) as u32;
        SetInformationJobObject(raw(&job), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size)?;
        Ok(job)
    }
}

/// Memory for a process attribute list.
struct Attributes<'a> {
    memory: Vec<usize>,
    _used: [&'a [HANDLE]; 2],
}

impl<'a> Attributes<'a> {
    fn new(inherited: &'a [HANDLE], jobs: &'a [HANDLE]) -> Result<Self> {
        let mut size = 0;
        unsafe {
            // Reports the size by failing.
            let _ = InitializeProcThreadAttributeList(None, 2, None, &mut size);
            let mut memory = vec![0usize; size.div_ceil(size_of::<usize>())];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(memory.as_mut_ptr().cast());
            InitializeProcThreadAttributeList(Some(list), 2, None, &mut size)?;
            let this = Attributes { memory, _used: [inherited, jobs] };
            let lists = [(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, inherited), (PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs)];
            for (kind, value) in lists {
                let data = Some(value.as_ptr().cast::<c_void>());
                UpdateProcThreadAttribute(list, 0, kind as usize, data, size_of_val(value), None, None)?;
            }
            Ok(this)
        }
    }

    fn as_ptr(&self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.memory.as_ptr() as *mut c_void)
    }
}

impl Drop for Attributes<'_> {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.as_ptr()) };
    }
}

fn command_line(exe: &Path, args: &[OsString]) -> Vec<u16> {
    let mut line = Vec::new();
    quote(exe.as_os_str(), &mut line);
    for arg in args {
        line.push(b' '.into());
        quote(arg, &mut line);
    }
    line.push(0);
    line
}

/// Programs take their arguments apart themselves. By the usual rules a backslash is only special before a quote.
fn quote(arg: &OsStr, line: &mut Vec<u16>) {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    line.push(QUOTE);
    let mut backslashes = 0;
    for c in arg.encode_wide() {
        if c == QUOTE {
            line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
        }
        backslashes = if c == BACKSLASH { backslashes + 1 } else { 0 };
        line.push(c);
    }
    line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
    line.push(QUOTE);
}

/// Empties a pipe until the other side is gone, as a full one would stop that program, and keeps the end of it.
pub struct Tail {
    bytes: Arc<Mutex<VecDeque<u8>>>,
    thread: Option<JoinHandle<()>>,
}

impl Tail {
    pub fn of(mut pipe: File) -> io::Result<Tail> {
        let bytes = Arc::new(Mutex::new(VecDeque::new()));
        let kept = bytes.clone();
        let thread = thread::Builder::new().name("soloist-log".into()).spawn(move || {
            let mut buffer = [0; 1024];
            while let Ok(n @ 1..) = pipe.read(&mut buffer) {
                let mut kept = kept.lock().unwrap_or_else(|e| e.into_inner());
                let excess = (kept.len() + n).saturating_sub(TAIL);
                kept.drain(..excess);
                kept.extend(&buffer[..n]);
            }
        })?;
        Ok(Tail { bytes, thread: Some(thread) })
    }

    /// What the program wrote last. Call it after its end.
    pub fn text(&mut self) -> String {
        if let Some(thread) = self.thread.take() {
            join(thread, 300);
        }
        let mut bytes = self.bytes.lock().unwrap_or_else(|e| e.into_inner());
        String::from_utf8_lossy(bytes.make_contiguous()).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_survive_the_command_line() {
        let args = [r"C:\a b\", "plain", "", r#"say "hi""#, r#"back\"slash"#, "Ünï ✓"].map(OsString::from);
        let line = command_line(Path::new(r"C:\x y\a.exe"), &args);
        let text = String::from_utf16(&line[..line.len() - 1]).unwrap();
        assert_eq!(text, r#""C:\x y\a.exe" "C:\a b\\" "plain" "" "say \"hi\"" "back\\\"slash" "Ünï ✓""#);
    }

    #[test]
    fn waiting_says_which_and_ends_in_time() {
        let (a, b) = (Event::new().unwrap(), Event::new().unwrap());
        let both = [a.handle(), b.handle()];
        assert_eq!(wait(&both, Some(Duration::from_millis(1))), None);
        b.set();
        assert_eq!(wait(&both, None), Some(1));
        assert!(b.is_set() && !a.is_set());
        b.reset();
        assert_eq!(wait(&both, Some(Duration::ZERO)), None);
    }

    #[test]
    fn keeps_only_the_end_of_the_log() {
        use std::io::Write;
        let (reader, mut writer) = io::pipe().unwrap();
        let mut tail = Tail::of(File::from(OwnedHandle::from(reader))).unwrap();
        writer.write_all(&vec![b'a'; 100_000]).unwrap();
        writer.write_all(b"the end").unwrap();
        drop(writer);
        let text = tail.text();
        assert_eq!(text.len(), TAIL);
        assert!(text.ends_with("athe end"));
    }
}
