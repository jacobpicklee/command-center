//! Starting our own exe, as guard or as app.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::{DUPLICATE_HANDLE_OPTIONS, DuplicateHandle, HANDLE};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DETACHED_PROCESS,
    DeleteProcThreadAttributeList, EVENT_MODIFY_STATE, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
    GetExitCodeProcess, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute,
};
use windows::core::{Owned, PCWSTR, PWSTR, Result};

/// Goes before the other arguments when the new process should only start the real guard and end.
pub const START: &str = "start";

/// A guard started directly would be our child, and ending a whole process tree would take both. So this
/// starts a process that starts the guard and ends at once, which leaves the guard without a parent.
pub fn start_launcher(hwnd: isize, clean: HANDLE) -> Result<Owned<HANDLE>> {
    let process = inheritable(unsafe { GetCurrentProcess() }, PROCESS_SYNCHRONIZE.0 | PROCESS_TERMINATE.0)?;
    let clean = inheritable(clean, PROCESS_SYNCHRONIZE.0 | EVENT_MODIFY_STATE.0)?;
    let args = [std::process::id() as isize, hwnd, process.0 as isize, clean.0 as isize];
    start(&command(Some(START), args), &[*process, *clean]).map(|(launcher, _)| launcher)
}

/// Runs in the launcher. Its exit code is the process id of the guard, or 0.
pub fn launch_guard(args: [isize; 4]) -> i32 {
    let handles = [HANDLE(args[2] as _), HANDLE(args[3] as _)];
    match start(&command(None, args), &handles) {
        Ok((_, pid)) => pid as i32,
        Err(e) => {
            cc_base::log!("cannot start the guard: {e}");
            0
        }
    }
}

/// The guard that an ended launcher started.
pub fn launched_guard(launcher: HANDLE) -> Result<Owned<HANDLE>> {
    unsafe {
        let mut pid = 0;
        GetExitCodeProcess(launcher, &mut pid)?;
        Ok(Owned::new(OpenProcess(PROCESS_SYNCHRONIZE, false, pid)?))
    }
}

fn command(first: Option<&str>, args: [isize; 4]) -> String {
    let numbers = args.map(|a| a.to_string()).join(" ");
    format!("--guard {}{numbers}", first.map(|f| format!("{f} ")).unwrap_or_default())
}

pub fn start_app() -> Result<()> {
    start("", &[]).map(drop)
}

fn inheritable(handle: HANDLE, access: u32) -> Result<Owned<HANDLE>> {
    unsafe {
        let (me, mut copy) = (GetCurrentProcess(), HANDLE::default());
        DuplicateHandle(me, handle, me, &mut copy, access, true, DUPLICATE_HANDLE_OPTIONS(0))?;
        Ok(Owned::new(copy))
    }
}

/// The child gets exactly `handles`: no console, no standard handles, nothing else we have open.
fn start(args: &str, handles: &[HANDLE]) -> Result<(Owned<HANDLE>, u32)> {
    let exe: Vec<u16> = std::env::current_exe()?.as_os_str().encode_wide().chain([0]).collect();
    let quote = '"' as u16;
    let mut line = vec![quote];
    line.extend(&exe[..exe.len() - 1]);
    line.extend([quote, ' ' as u16]);
    line.extend(cc_base::wide(args));

    let list = HandleList::new(handles)?;
    let mut info = STARTUPINFOEXW { lpAttributeList: list.as_ptr(), ..Default::default() };
    info.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    info.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    let mut created = PROCESS_INFORMATION::default();
    let mut create = |flags: PROCESS_CREATION_FLAGS| unsafe {
        CreateProcessW(
            PCWSTR(exe.as_ptr()),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            !handles.is_empty(),
            flags | DETACHED_PROCESS | EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            None,
            None,
            &info.StartupInfo,
            &mut created,
        )
    };
    // A terminal may put us in a job that is killed as a whole. Leave it if it lets us.
    create(CREATE_BREAKAWAY_FROM_JOB).or_else(|_| create(PROCESS_CREATION_FLAGS(0)))?;
    unsafe {
        drop(Owned::new(created.hThread));
        Ok((Owned::new(created.hProcess), created.dwProcessId))
    }
}

/// Memory for a process attribute list that names the inherited handles.
struct HandleList<'a> {
    memory: Vec<usize>,
    _handles: &'a [HANDLE],
}

impl<'a> HandleList<'a> {
    fn new(handles: &'a [HANDLE]) -> Result<Self> {
        let mut size = 0;
        unsafe {
            // Reports the size by failing.
            let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
            let mut memory = vec![0usize; size.div_ceil(size_of::<usize>())];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(memory.as_mut_ptr().cast());
            InitializeProcThreadAttributeList(Some(list), 1, None, &mut size)?;
            let this = HandleList { memory, _handles: handles };
            if !handles.is_empty() {
                let (kind, value) = (PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize, handles.as_ptr().cast::<c_void>());
                UpdateProcThreadAttribute(list, 0, kind, Some(value), size_of_val(handles), None, None)?;
            }
            Ok(this)
        }
    }

    fn as_ptr(&self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.memory.as_ptr() as *mut c_void)
    }
}

impl Drop for HandleList<'_> {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.as_ptr()) };
    }
}
