//! Fetches files into `.update`, checks them there, and moves them into place once all are there. Every step can be cut
//! off: the next check finds what is still missing, and what waits in `.update` is used then.

use crate::net::Source;
use crate::progress::{Halt, Reporter, for_each};
use crate::staging::Staging;
use crate::unpack::{Broken, Unpacker};
use crate::{Check, Error, GameFile, Progress, Result, failed, paths, reason, sha1};
use cc_base::Callback;
use std::cmp::Reverse;
use std::fs::{self, File};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL, ERROR_SHARING_VIOLATION,
};
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_NORMAL, GetDiskFreeSpaceExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    SetFileAttributesW,
};
use windows::core::HSTRING;

pub const THREADS: usize = 6;
const TRIES: usize = 3;
/// Space that stays free, as Windows needs some too.
const SPARE: u64 = 64 << 20;

/// What an update needs to know from outside of the game's folder.
pub struct Outside<'a> {
    pub net: &'a dyn Source,
    /// Free bytes on the disk of a folder.
    pub free: &'a dyn Fn(&Path) -> Option<u64>,
    /// Whether a program from a folder runs.
    pub running: &'a dyn Fn(&Path) -> windows::core::Result<bool>,
}

pub fn free_space(folder: &Path) -> Option<u64> {
    let mut free = 0;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(folder), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// The folders that are being updated right now.
static UPDATING: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Updating(String);

impl Updating {
    fn start(folder: &Path) -> Result<Updating> {
        let key = paths::key(&folder.to_string_lossy());
        let mut all = UPDATING.lock().unwrap_or_else(|e| e.into_inner());
        if all.contains(&key) {
            return failed("The game is being updated already");
        }
        all.push(key.clone());
        Ok(Updating(key))
    }
}

impl Drop for Updating {
    fn drop(&mut self) {
        UPDATING.lock().unwrap_or_else(|e| e.into_inner()).retain(|key| *key != self.0);
    }
}

/// Does `work` while no update of `folder` can begin. `None` if one is going on.
pub fn unless_updating<T>(folder: &Path, work: impl FnOnce() -> T) -> Option<T> {
    let all = UPDATING.lock().unwrap_or_else(|e| e.into_inner());
    (!all.contains(&paths::key(&folder.to_string_lossy()))).then(work)
}

/// Removes what an update left behind that is no longer needed.
pub fn tidy(folder: &Path) {
    unless_updating(folder, || Staging::at(folder).keep_only(&[]));
}

struct Job<'a> {
    file: &'a GameFile,
    /// Of the download.
    size: u64,
}

pub fn update_in(
    folder: &Path,
    check: &Check,
    outside: &Outside,
    stop: &AtomicBool,
    progress: &Callback<Progress>,
) -> Result<()> {
    paths::check(&check.outdated)?;
    if check.outdated.is_empty() {
        return Ok(());
    }
    let _updating = Updating::start(folder)?;
    refuse_if_running(folder, outside)?;
    if stop.load(Ordering::Relaxed) {
        return Err(Error::Stopped);
    }
    let root = fs::create_dir_all(folder)
        .and_then(|()| fs::canonicalize(folder)) // as `\\?\`, which takes long paths, and every name as it is
        .or_else(|e| failed(format!("Cannot use the game's folder: {}", reason(&e))))?;
    let staging = Staging::create(&root)?;
    staging.keep_only(&check.outdated);

    let reporter = Reporter::new(progress);
    let of = check.outdated.len();
    reporter.tell(|| Progress::Downloading { done: 0, of, bytes: 0, of_bytes: check.bytes });
    let jobs = jobs(&staging, &check.outdated, outside.net, stop)?;
    enough_space(&root, &jobs, outside)?;

    let download = Download {
        net: outside.net,
        stop,
        staging: &staging,
        reporter: &reporter,
        done: AtomicUsize::new(of - jobs.len()),
        of,
        bytes: AtomicU64::new(0),
        shown: AtomicU64::new(0),
        of_bytes: jobs.iter().map(|job| job.size).sum(),
    };
    for_each(THREADS, &jobs, stop, || (), |_, job, halt| download.file(job.file, halt))?;
    reporter.tell_always(Progress::Downloading { done: of, of, bytes: download.of_bytes, of_bytes: download.of_bytes });

    refuse_if_running(folder, outside)?;
    let moves = prepare(&root, &staging, &check.outdated)?;
    // Once more, as late as possible.
    refuse_if_running(folder, outside)?;
    if stop.load(Ordering::Relaxed) {
        return Err(Error::Stopped);
    }
    reporter.tell_always(Progress::Installing);
    for (file, from, to) in &moves {
        patiently(|| move_into_place(from, to)).or_else(|e| failed(in_use(file, &e)))?;
    }
    staging.keep_only(&[]);
    Ok(())
}

fn refuse_if_running(folder: &Path, outside: &Outside) -> Result<()> {
    match (outside.running)(folder) {
        Ok(false) => Ok(()),
        Ok(true) => failed("Close the game first. It cannot be updated while it is running"),
        Err(e) => failed(format!("Cannot tell whether the game is running: {}", e.message())),
    }
}

/// What still has to be downloaded, the biggest first.
fn jobs<'a>(staging: &Staging, files: &'a [GameFile], net: &dyn Source, stop: &AtomicBool) -> Result<Vec<Job<'a>>> {
    let jobs = Mutex::new(Vec::new());
    let buffer = || vec![0; 64 << 10];
    for_each(THREADS, files, stop, buffer, |buffer, file, halt| {
        let whole = staging.whole(file);
        // After a power cut, a file can have its name and size but not its contents.
        match fs::symlink_metadata(&whole) {
            Ok(found) if found.is_file() && sha1::of_file(&whole, buffer, halt)?.0 == file.sha1 => return Ok(()),
            Ok(found) if found.is_dir() => {
                return failed("There is a folder where the download should go: .update");
            }
            Ok(_) => fs::remove_file(&whole).or_else(|e| failed(disk(&e)))?,
            Err(_) => {}
        }
        let job = Job { file, size: size(net, file)? };
        jobs.lock().unwrap_or_else(|e| e.into_inner()).push(job);
        Ok(())
    })?;
    let mut jobs = jobs.into_inner().unwrap_or_else(|e| e.into_inner());
    jobs.sort_by_key(|job| Reverse(job.size));
    Ok(jobs)
}

pub fn size(net: &dyn Source, file: &GameFile) -> Result<u64> {
    net.size(&file.url).map_err(|e| net_error(file, e))
}

fn net_error(file: &GameFile, e: cc_net::Error) -> Error {
    match e {
        cc_net::Error::Stopped | cc_net::Error::Offline(_) => e.into(),
        e => Error::Failed(format!("Cannot download {}: {e}", file.path)),
    }
}

/// Nobody says how big the unpacked files are. They are at least as big as the download, and about as big as the ones
/// they replace, which stay until all new ones are there.
fn enough_space(root: &Path, jobs: &[Job], outside: &Outside) -> Result<()> {
    if jobs.is_empty() {
        return Ok(());
    }
    let installed = |file: &GameFile| fs::metadata(paths::join(root, &file.path)).map_or(0, |found| found.len());
    let need = jobs.iter().map(|job| job.size.max(installed(job.file))).fold(SPARE, u64::saturating_add);
    match (outside.free)(root) {
        Some(free) if free < need => {
            failed(format!("There is not enough space on the disk. {} more is needed", amount(need - free)))
        }
        _ => Ok(()),
    }
}

/// Rounded up, so that making this much room is enough.
fn amount(bytes: u64) -> String {
    const MB: u64 = 1 << 20;
    let mb = bytes.div_ceil(MB);
    if mb < 1000 { format!("{mb} MB") } else { format!("{:.1} GB", (mb as f64 / 102.4).ceil() / 10.0) }
}

fn disk(e: &io::Error) -> String {
    let code = e.raw_os_error().map(|code| code as u32);
    if [ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL].iter().any(|full| code == Some(full.0)) {
        return "The disk is full. Make room and update again: what was downloaded is kept".into();
    }
    format!("The download cannot be saved: {}", reason(e))
}

struct Download<'a> {
    net: &'a dyn Source,
    stop: &'a AtomicBool,
    staging: &'a Staging,
    reporter: &'a Reporter<'a>,
    done: AtomicUsize,
    of: usize,
    bytes: AtomicU64,
    /// A file that is fetched again must not make the number go back.
    shown: AtomicU64,
    of_bytes: u64,
}

impl Download<'_> {
    fn file(&self, file: &GameFile, halt: &Halt) -> Result<()> {
        for _ in 0..TRIES {
            let mut arrived = 0;
            let part = self.staging.part(file);
            let right = self.fetch(file, &part, &mut arrived, halt);
            if let Ok(true) = right {
                patiently(|| fs::rename(&part, self.staging.whole(file))).or_else(|e| failed(disk(&e)))?;
                self.done.fetch_add(1, Ordering::Relaxed);
                self.tell();
                return Ok(());
            }
            let _ = fs::remove_file(&part);
            self.bytes.fetch_sub(arrived, Ordering::Relaxed);
            right?;
        }
        failed(format!("{} arrived damaged {TRIES} times. Try again later", file.path))
    }

    /// Whether what arrived in `part` is right.
    fn fetch(&self, file: &GameFile, part: &Path, arrived: &mut u64, halt: &Halt) -> Result<bool> {
        let mut unpacker = File::create(part).and_then(Unpacker::new).or_else(|e| failed(disk(&e)))?;
        let mut broken = None;
        let fetched = self.net.download(&file.url, self.stop, &mut |bytes| {
            if halt.is_set() {
                return Err(String::new());
            }
            *arrived += bytes.len() as u64;
            self.bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
            self.tell();
            unpacker.push(bytes).map_err(|why| {
                broken = Some(why);
                String::new()
            })
        });
        match (broken, fetched) {
            (Some(Broken::Contents), _) => return Ok(false),
            (Some(Broken::Disk(e)), _) => return failed(disk(&e)),
            (None, Err(_)) if halt.is_set() => return Err(Error::Stopped),
            (None, Err(e)) => return Err(net_error(file, e)),
            (None, Ok(())) => {}
        }
        match unpacker.finish() {
            Ok((digest, out)) if digest == file.sha1 => {
                // The check trusts size and time later. After a power cut they could be right, and the contents not.
                out.sync_all().or_else(|e| failed(disk(&e)))?;
                Ok(true)
            }
            Ok(_) | Err(Broken::Contents) => Ok(false),
            Err(Broken::Disk(e)) => failed(disk(&e)),
        }
    }

    fn tell(&self) {
        self.reporter.tell(|| {
            let bytes = self.bytes.load(Ordering::Relaxed).min(self.of_bytes);
            let bytes = self.shown.fetch_max(bytes, Ordering::Relaxed).max(bytes);
            Progress::Downloading {
                done: self.done.load(Ordering::Relaxed),
                of: self.of,
                bytes,
                of_bytes: self.of_bytes,
            }
        });
    }
}

type Move<'a> = (&'a GameFile, PathBuf, PathBuf);

/// Finds what would go wrong halfway before the first file moves.
fn prepare<'a>(root: &Path, staging: &Staging, files: &'a [GameFile]) -> Result<Vec<Move<'a>>> {
    let mut moves = Vec::new();
    for file in files {
        let (from, to) = (staging.whole(file), paths::join(root, &file.path));
        if !from.is_file() {
            return failed(format!("The download of {} is gone. Update again", file.path));
        }
        paths::make_folders(root, &file.path)?;
        match fs::symlink_metadata(&to) {
            Ok(found) if found.is_dir() => {
                return failed(format!("There is a folder where a file of the game should be: {}", file.path));
            }
            Ok(found) if found.is_file() => {
                let replaceable = || File::options().access_mode(DELETE.0).open(&to).map(drop);
                patiently(replaceable).or_else(|e| failed(in_use(file, &e)))?;
            }
            _ => {}
        }
        moves.push((file, from, to));
    }
    Ok(moves)
}

fn in_use(file: &GameFile, e: &io::Error) -> String {
    format!("Cannot replace {}: {}", file.path, reason(e))
}

/// Virus scanners hold on to new files for a moment.
fn patiently(mut work: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..20 {
        match work() {
            Err(e) if [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION].iter().any(|busy| is(&e, busy.0)) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            other => return other,
        }
    }
    work()
}

fn is(e: &io::Error, code: u32) -> bool {
    e.raw_os_error() == Some(code as i32)
}

fn move_into_place(from: &Path, to: &Path) -> io::Result<()> {
    let (from, target) = (HSTRING::from(from), HSTRING::from(to));
    unsafe {
        if fs::symlink_metadata(to).is_ok_and(|found| found.permissions().readonly()) {
            SetFileAttributesW(&target, FILE_ATTRIBUTE_NORMAL)?;
        }
        let moved = MoveFileExW(&from, &target, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH);
        // As the code it was, not as an HRESULT, so that `patiently` can tell.
        moved.map_err(|_| io::Error::last_os_error())
    }
}

#[cfg(test)]
#[path = "update_tests.rs"]
mod tests;
