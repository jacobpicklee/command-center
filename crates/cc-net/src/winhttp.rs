//! The few WinHTTP calls we need. They run in the background, and the calling thread waits for them: WinHTTP's own
//! timeouts are up to 4 seconds late, and a server that sends one header now and then would block it for ever.

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use cc_base::{from_wide, no_panic, wide};
use windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, ERROR_IO_PENDING};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::System::Diagnostics::Debug::{
    FORMAT_MESSAGE_FROM_HMODULE, FORMAT_MESSAGE_FROM_SYSTEM, FORMAT_MESSAGE_IGNORE_INSERTS, FormatMessageW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::core::{PCWSTR, PWSTR, w};

use crate::address::Address;
use crate::{Error, Header};

const CONNECTIONS: u32 = 8;
/// How long a wait can go on after `stop` was set.
const LOOK_AT_STOP: Duration = Duration::from_millis(200);

type Result<T> = std::result::Result<T, Failure>;

/// A Windows error number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure(pub u32);

impl Failure {
    pub const TIMEOUT: Failure = Failure(ERROR_WINHTTP_TIMEOUT);
    pub const CUT: Failure = Failure(ERROR_WINHTTP_CONNECTION_ERROR);
    const CANCELLED: Failure = Failure(ERROR_WINHTTP_OPERATION_CANCELLED);
    const INVALID: Failure = Failure(ERROR_INVALID_PARAMETER.0);

    /// What Windows calls it, in the language of Windows.
    fn text(self) -> String {
        let mut buffer = [0u16; 512];
        unsafe {
            let winhttp = GetModuleHandleW(w!("winhttp.dll")).map(|m| m.0.cast_const()).ok();
            let from = if winhttp.is_some() { FORMAT_MESSAGE_FROM_HMODULE } else { Default::default() };
            FormatMessageW(
                from | FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
                winhttp,
                self.0,
                0,
                PWSTR(buffer.as_mut_ptr()),
                buffer.len() as u32 - 1,
                None,
            );
        }
        let text = from_wide(&buffer).split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() { "Windows does not say why".into() } else { text }
    }
}

impl From<windows::core::Error> for Failure {
    fn from(e: windows::core::Error) -> Failure {
        // Windows wraps its own numbers as 0x8007xxxx.
        Failure(e.code().0 as u32 & 0xFFFF)
    }
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Error {
        Error::Offline(failure.text())
    }
}

struct Handle(*mut c_void);

// WinHTTP handles may be used from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Handle {
    /// For calls that return a handle, or null and an error.
    fn new(raw: *mut c_void) -> Result<Handle> {
        if raw.is_null() { Err(windows::core::Error::from_thread().into()) } else { Ok(Handle(raw)) }
    }

    fn set(&self, option: u32, value: u32) -> Result<()> {
        Ok(unsafe { WinHttpSetOption(Some(self.0), option, Some(&value.to_ne_bytes())) }?)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

pub struct Session(Handle);

impl Session {
    pub fn open() -> Result<Session> {
        let (agent, none) = (w!("command-center"), PCWSTR::null());
        let proxy = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let handle = Handle::new(unsafe { WinHttpOpen(agent, proxy, none, none, WINHTTP_FLAG_ASYNC) })?;
        // Short enough to try the next address of a server. Fast fallback tries IPv4 alongside IPv6.
        handle.set(WINHTTP_OPTION_CONNECT_TIMEOUT, 4000)?;
        handle.set(WINHTTP_OPTION_IPV6_FAST_FALLBACK, 1)?;
        handle.set(WINHTTP_OPTION_MAX_CONNS_PER_SERVER, CONNECTIONS)?;
        handle.set(WINHTTP_OPTION_MAX_CONNS_PER_1_0_SERVER, CONNECTIONS)?;
        let tls = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
        handle.set(WINHTTP_OPTION_SECURE_PROTOCOLS, tls)?;
        Ok(Session(handle))
    }
}

/// What a request and WinHTTP's threads share. WinHTTP has its own reference until it is done with the handle, so
/// both buffers outlive a request that was given up.
struct Shared {
    step: Mutex<Step>,
    changed: Condvar,
    body: Vec<u8>,
    /// WinHTTP writes here during `Step::Running`, and nobody else looks at it then.
    buffer: UnsafeCell<Box<[u8]>>,
}

// `step` decides who may touch `buffer`.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

#[derive(Clone, Copy)]
enum Step {
    Idle,
    Running,
    Done(Result<usize>),
}

impl Shared {
    fn step(&self) -> MutexGuard<'_, Step> {
        self.step.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn done(&self, result: Result<usize>) {
        *self.step() = Step::Done(result);
        self.changed.notify_all();
    }
}

/// WinHTTP's threads call this after every step, and a last time when the handle is gone.
unsafe extern "system" fn on_status(_: *mut c_void, context: usize, status: u32, info: *mut c_void, length: u32) {
    no_panic((), || {
        let shared = context as *const Shared;
        if shared.is_null() {
            return;
        }
        if status == WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING {
            drop(unsafe { Arc::from_raw(shared) });
            return;
        }
        let shared = unsafe { &*shared };
        match status {
            WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE | WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE => {
                shared.done(Ok(0))
            }
            WINHTTP_CALLBACK_STATUS_READ_COMPLETE => shared.done(Ok(length as usize)),
            WINHTTP_CALLBACK_STATUS_REQUEST_ERROR if !info.is_null() => {
                shared.done(Err(Failure(unsafe { (*info.cast::<WINHTTP_ASYNC_RESULT>()).dwError })))
            }
            _ => {}
        }
    });
}

/// When to give up waiting.
#[derive(Clone, Copy)]
pub struct Limit<'a> {
    pub until: Instant,
    pub stop: Option<&'a AtomicBool>,
}

pub struct Ask<'a> {
    pub method: &'a str,
    pub address: &'a Address,
    pub headers: &'a [Header<'a>],
    pub body: &'a [u8],
    /// The most that `read` returns at once.
    pub piece: usize,
}

/// A request whose status and headers have arrived.
pub struct Request {
    // Dropped in this order.
    handle: Handle,
    _connection: Handle,
    shared: Arc<Shared>,
}

impl Request {
    /// Looks up the server, connects, asks and waits for the headers, all before `limit`.
    pub fn send(session: &Session, ask: &Ask, limit: Limit) -> Result<Request> {
        let length = u32::try_from(ask.body.len()).map_err(|_| Failure::INVALID)?;
        if !ask.headers.iter().all(|(name, value)| is_header(name, value)) {
            return Err(Failure::INVALID);
        }
        let (host, method, path) = (wide(&ask.address.host), wide(ask.method), wide(&ask.address.path));
        let (host, method, path) = (PCWSTR(host.as_ptr()), PCWSTR(method.as_ptr()), PCWSTR(path.as_ptr()));
        let (secure, none) =
            (if ask.address.secure { WINHTTP_FLAG_SECURE } else { Default::default() }, PCWSTR::null());
        let shared = Arc::new(Shared {
            step: Mutex::new(Step::Idle),
            changed: Condvar::new(),
            body: ask.body.to_vec(),
            buffer: UnsafeCell::new(vec![0; ask.piece].into()),
        });
        unsafe {
            let connection = Handle::new(WinHttpConnect(session.0.0, host, ask.address.port, 0))?;
            let types = std::ptr::null();
            let handle = Handle::new(WinHttpOpenRequest(connection.0, method, path, none, none, types, secure))?;
            let request = Request { handle, _connection: connection, shared };
            // Without authentication, a server cannot ask for the user's Windows account.
            let off = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
            request.handle.set(WINHTTP_OPTION_DISABLE_FEATURE, off)?;
            for (name, value) in ask.headers {
                let line: Vec<u16> = format!("{name}: {value}").encode_utf16().collect();
                WinHttpAddRequestHeaders(request.handle.0, &line, WINHTTP_ADDREQ_FLAG_ADD)?;
            }
            let context = request.listen()?;
            let body = (length > 0).then_some(request.shared.body.as_ptr().cast());
            request.run(limit, || Ok(WinHttpSendRequest(request.handle.0, None, body, length, length, context)?))?;
            request.run(limit, || Ok(WinHttpReceiveResponse(request.handle.0, std::ptr::null_mut())?))?;
            Ok(request)
        }
    }

    /// From here on WinHTTP reports to `shared`, and gives its reference back when the handle is closed.
    fn listen(&self) -> Result<usize> {
        let context = Arc::into_raw(self.shared.clone());
        let steps = WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE
            | WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE
            | WINHTTP_CALLBACK_STATUS_READ_COMPLETE
            | WINHTTP_CALLBACK_STATUS_REQUEST_ERROR
            | WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING;
        let set = unsafe {
            let value = (context as usize).to_ne_bytes();
            WinHttpSetOption(Some(self.handle.0), WINHTTP_OPTION_CONTEXT_VALUE, Some(&value)).and_then(|()| {
                let before = WinHttpSetStatusCallback(self.handle.0, Some(on_status), steps, 0);
                // WINHTTP_INVALID_STATUS_CALLBACK is -1, and there was no callback before.
                if before.is_some() { Err(windows::core::Error::from_thread()) } else { Ok(()) }
            })
        };
        if let Err(e) = set {
            drop(unsafe { Arc::from_raw(context) });
            return Err(e.into());
        }
        Ok(context as usize)
    }

    /// Starts one step and waits for it.
    fn run(&self, limit: Limit, start: impl FnOnce() -> Result<()>) -> Result<usize> {
        {
            let mut step = self.shared.step();
            // Somebody gave up waiting, so WinHTTP may still be using the buffer.
            if matches!(*step, Step::Running) {
                return Err(Failure::CANCELLED);
            }
            *step = Step::Running;
        }
        // It may be done before `start` returns, on this thread.
        if let Err(failure) = start() {
            *self.shared.step() = Step::Idle;
            return Err(failure);
        }
        let mut step = self.shared.step();
        loop {
            if let Step::Done(result) = *step {
                *step = Step::Idle;
                return result;
            }
            if limit.stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
                return Err(Failure::CANCELLED);
            }
            let left = limit.until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Failure::TIMEOUT);
            }
            let time = if limit.stop.is_some() { left.min(LOOK_AT_STOP) } else { left };
            step = self.shared.changed.wait_timeout(step, time).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    pub fn status(&self) -> Result<u16> {
        let (mut status, mut size) = (0u32, size_of::<u32>() as u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        let buffer = (&raw mut status).cast();
        unsafe {
            WinHttpQueryHeaders(self.handle.0, what, PCWSTR::null(), Some(buffer), &mut size, std::ptr::null_mut())
        }?;
        Ok(status as u16)
    }

    /// `None` also for one that is longer than any we use.
    pub fn header(&self, name: &str) -> Option<String> {
        let name = wide(name);
        let mut buffer = [0u16; 512];
        let mut size = size_of_val(&buffer) as u32;
        let (name, to) = (PCWSTR(name.as_ptr()), Some(buffer.as_mut_ptr().cast()));
        unsafe { WinHttpQueryHeaders(self.handle.0, WINHTTP_QUERY_CUSTOM, name, to, &mut size, std::ptr::null_mut()) }
            .ok()?;
        Some(from_wide(&buffer))
    }

    /// How long the body is, if the server says so.
    pub fn length(&self) -> Option<u64> {
        self.header("Content-Length")?.trim().parse().ok()
    }

    /// Waits for the next bytes. None at all is the end, or a cut that WinHTTP did not notice.
    pub fn read(&mut self, limit: Limit) -> Result<&[u8]> {
        let read = self.run(limit, || {
            // Only reached while no other step is running.
            let buffer = unsafe { &mut *self.shared.buffer.get() };
            let (to, size) = (buffer.as_mut_ptr().cast(), buffer.len() as u32);
            // Plain WinHttpReadData waits until the buffer is full, which takes for ever on a slow connection.
            match unsafe { WinHttpReadDataEx(self.handle.0, to, size, std::ptr::null_mut(), 0, 0, None) } {
                0 => Ok(()),
                code if code == ERROR_IO_PENDING.0 => Ok(()),
                code => Err(Failure(code)),
            }
        })?;
        // It is done, and the next step needs `&mut self`.
        unsafe { &*self.shared.buffer.get() }.get(..read).ok_or(Failure::INVALID)
    }
}

/// A line break in a value would start another header.
fn is_header(name: &str, value: &str) -> bool {
    let token = |b: u8| b.is_ascii_alphanumeric() || b"-_".contains(&b);
    !name.is_empty() && name.bytes().all(token) && value.bytes().all(|b| (b' '..=b'~').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::{Server, head};

    #[test]
    fn every_failure_has_a_sentence() {
        for code in [12002, 12007, 12029, 12030, 12152, 12175, 87] {
            let text = Failure(code).text();
            assert!(text.len() > 10 && !text.contains(&code.to_string()) && !text.contains("does not say"), "{text}");
        }
        assert_eq!(Failure(54321).text(), "Windows does not say why");
    }

    #[test]
    fn windows_lets_go_of_every_request() {
        let server = Server::start(|asked, out| {
            if asked.path == "/half" {
                head(out, 200, "Content-Length: 9\r\n");
            }
            std::thread::sleep(Duration::from_secs(3));
            false
        });
        let session = Session::open().unwrap();
        let soon = || Limit { until: Instant::now() + Duration::from_millis(200), stop: None };
        let address = Address::parse(&server.url("/half")).unwrap();
        let ask = Ask { method: "GET", address: &address, headers: &[], body: b"", piece: 100 };
        let mut request = Request::send(&session, &ask, soon()).unwrap();
        // Given up in the middle of a step: the buffer stays alive, and nobody may start another step.
        assert_eq!(request.read(soon()), Err(Failure::TIMEOUT));
        assert_eq!(request.read(soon()), Err(Failure::CANCELLED));
        let shared = Arc::downgrade(&request.shared);
        assert_eq!(shared.strong_count(), 2);
        drop(request);
        let end = Instant::now() + Duration::from_secs(2);
        while shared.strong_count() > 0 {
            assert!(Instant::now() < end, "WinHTTP still has its reference");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn headers_stay_on_one_line() {
        assert!(is_header("Authorization", "Bearer abc=="));
        for (name, value) in [("A", "b\r\nC: d"), ("A", "b\n"), ("A: b\r\nC", "d"), ("", "a"), ("A", "ü"), ("A", "\0")]
        {
            assert!(!is_header(name, value), "{name:?} {value:?}");
        }
    }
}
