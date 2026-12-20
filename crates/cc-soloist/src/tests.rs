//! A pretended Soloist, in this process or in one of its own, and what only shows with real processes.

use crate::process::{Child, Piped, raw, wait};
use crate::service::Parts;
use crate::{Command, Link, Settings, Soloist, State, now_ms, socket};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, fs, thread};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessHandleCount, GetThreadDescription, OpenProcess, OpenThread, PROCESS_SYNCHRONIZE,
    THREAD_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;

const PATIENCE: Duration = Duration::from_secs(10);

/// The server's side of a web socket.
pub struct Peer(BufReader<TcpStream>);

impl Peer {
    pub fn accept(listener: &TcpListener) -> Peer {
        let mut stream = BufReader::new(listener.accept().unwrap().0);
        stream.get_ref().set_read_timeout(Some(PATIENCE)).unwrap();
        let mut key = String::new();
        loop {
            let mut line = String::new();
            stream.read_line(&mut line).unwrap();
            if let Some(value) = line.strip_prefix("Sec-WebSocket-Key: ") {
                key = value.trim().into();
            }
            if line.trim().is_empty() {
                break;
            }
        }
        let accept = socket::accept_for(&key).unwrap();
        let mut peer = Peer(stream);
        peer.raw(
            format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {accept}\r\n\r\n"
            )
            .as_bytes(),
        );
        peer
    }

    pub fn raw(&mut self, bytes: &[u8]) {
        let _ = self.0.get_mut().write_all(bytes);
    }

    pub fn text(&mut self, text: &str) {
        let mut frame = vec![0x81];
        match text.len() {
            n @ 0..=125 => frame.push(n as u8),
            n @ 126..=0xFFFF => frame.extend([&[126][..], &(n as u16).to_be_bytes()].concat()),
            n => frame.extend([&[127][..], &(n as u64).to_be_bytes()].concat()),
        }
        frame.extend(text.as_bytes());
        self.raw(&frame);
    }

    pub fn say(&mut self, event: Value) {
        self.text(&event.to_string());
    }

    /// Kind and payload. `None` when the client has gone.
    pub fn frame(&mut self) -> Option<(u8, Vec<u8>)> {
        let mut head = [0; 2];
        self.0.read_exact(&mut head).ok()?;
        assert_eq!(head[1] & 0x80, 0x80, "a client has to mask");
        let mut long = [0; 8];
        let length = match head[1] & 0x7F {
            126 => {
                self.0.read_exact(&mut long[6..]).ok()?;
                u64::from_be_bytes(long)
            }
            127 => {
                self.0.read_exact(&mut long).ok()?;
                u64::from_be_bytes(long)
            }
            short => short.into(),
        };
        let (mut mask, mut payload) = ([0; 4], vec![0; length as usize]);
        self.0.read_exact(&mut mask).ok()?;
        self.0.read_exact(&mut payload).ok()?;
        payload.iter_mut().zip(mask.iter().cycle()).for_each(|(b, m)| *b ^= m);
        Some((head[0] & 0x0F, payload))
    }

    /// The next command.
    pub fn hear(&mut self) -> Option<Value> {
        let (1, payload) = self.frame()? else { return None };
        serde_json::from_slice(&payload).ok()
    }

    pub fn expect(&mut self, command: &str) -> Value {
        let heard = self.hear().unwrap_or_else(|| panic!("gone, instead of {command}"));
        assert_eq!(heard["command"], command);
        assert_eq!(heard["type"], "command");
        heard
    }

    /// Nothing arrives for a while.
    pub fn expect_silence(&mut self) {
        self.0.get_ref().set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        let error = self.0.fill_buf().expect_err("silence");
        assert!(matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut), "{error}");
        self.0.get_ref().set_read_timeout(Some(PATIENCE)).unwrap();
    }

    /// The first words, and the answers to the first questions.
    pub fn greet(&mut self, state: Value) {
        self.say(signed_in());
        self.expect("get_state");
        self.say(state);
        assert_eq!(self.expect("get_queue")["limit"], 100);
    }
}

pub fn signed_in() -> Value {
    json!({"type": "auth_state", "logged_in": true, "is_active": true, "device_name": "Test"})
}

pub fn snapshot(track: &str, status: &str, active: bool) -> Value {
    json!({"type": "playback_state", "status": status, "is_active": active, "volume": 42,
        "item": {"uri": track, "decorations": {"playback": {"duration_ms": 200_000}}},
        "position": {"position_ms": 10_000, "timestamp_ms": now_ms(), "speed": 1},
        "available_actions": {"play": {}, "pause": {}, "skip_next": {}}})
}

/// A folder that goes away with the test.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new() -> Folder {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!("cc soloist {} {}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let path = env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    /// Looks as if a Soloist with this process id listened here.
    pub fn claim(&self, pid: u32, listener: &TcpListener) {
        claim(&self.0, pid, listener.local_addr().unwrap().port());
    }

    /// The test program itself has to do for `soloist.exe`.
    pub fn settings(&self) -> Settings {
        Settings {
            executable: env::current_exe().unwrap().to_string_lossy().into(),
            data_dir: self.0.clone(),
            volume_file: self.0.join("volume.txt"),
            device: "Test".into(),
        }
    }

    pub fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap_or_default()
    }

    pub fn wait_for(&self, name: &str, text: &str) {
        let end = Instant::now() + PATIENCE;
        while !self.read(name).contains(text) {
            assert!(Instant::now() < end, "{text:?} never came, only {:?}", self.read(name));
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn claim(folder: &Path, pid: u32, port: u16) {
    fs::write(folder.join("soloist.pid"), format!("{pid}\n")).unwrap();
    fs::write(folder.join("ws.addr"), "127.0.0.1").unwrap();
    fs::write(folder.join("ws.port"), port.to_string()).unwrap();
}

/// Arguments that make the test program run one of the pretended programs below.
pub fn fixture(name: &str, mode: &str, folder: &Path) -> Vec<OsString> {
    let folder = folder.display();
    let args = ["--exact", &format!("tests::{name}"), "--ignored", "--nocapture"].map(OsString::from);
    args.into_iter().chain([format!("mode={mode}").into(), format!("folder={folder}").into()]).collect()
}

/// `None` if somebody runs the fixtures as if they were tests.
fn fixture_args() -> Option<(String, PathBuf)> {
    let value = |name: &str| env::args().find_map(|arg| arg.strip_prefix(name).map(str::to_owned));
    Some((value("mode=")?, value("folder=")?.into()))
}

pub fn parts(mode: &'static str) -> Parts {
    Parts {
        arguments: Arc::new(move |settings, volume| {
            let mut args = fixture("fake_soloist", mode, &settings.data_dir);
            args.push(format!("volume={volume:?}").into());
            args
        }),
        cover: Arc::new(|_, _| None),
        retry: Duration::from_millis(300),
    }
}

/// A `Soloist` and everything it says.
pub struct Run {
    pub soloist: Option<Soloist>,
    pub states: Receiver<State>,
}

impl Run {
    pub fn new(settings: Settings, parts: Parts) -> Run {
        let (tx, states) = mpsc::channel();
        let tx = Mutex::new(tx);
        let on_change = Arc::new(move |state| drop(tx.lock().unwrap().send(state)));
        Run { soloist: Some(Soloist::with(settings, parts, on_change).unwrap()), states }
    }

    pub fn until(&self, what: impl Fn(&State) -> bool) -> State {
        let end = Instant::now() + PATIENCE;
        let mut last = None;
        loop {
            match self.states.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(state) if what(&state) => return state,
                Ok(state) => last = Some(state),
                Err(_) => panic!("it never came, only {last:#?}"),
            }
        }
    }

    pub fn until_on(&self) -> State {
        self.until(|s| s.link == Link::On)
    }

    pub fn send(&self, command: Command) {
        self.soloist.as_ref().unwrap().send(command);
    }

    /// Returns how long it took.
    pub fn stop(&mut self) -> Duration {
        let start = Instant::now();
        self.soloist = None;
        start.elapsed()
    }
}

fn process(pid: u32) -> OwnedHandle {
    unsafe { OwnedHandle::from_raw_handle(OpenProcess(PROCESS_SYNCHRONIZE, false, pid).unwrap().0) }
}

pub fn has_ended(process: &OwnedHandle, within: Duration) -> bool {
    wait(&[raw(process)], Some(within)).is_some()
}

/// The process that says to be the Soloist of this folder.
pub fn soloist_of(folder: &Folder) -> OwnedHandle {
    process(folder.read("soloist.pid").trim().parse().unwrap())
}

#[test]
#[ignore = "pretends to be soloist.exe for other tests"]
fn fake_soloist() {
    let Some((mode, folder)) = fixture_args() else { return };
    let note = |text: &str| {
        let mut file = fs::File::options().create(true).append(true).open(folder.join("heard.txt")).unwrap();
        writeln!(file, "{text}").unwrap();
    };
    let volume = env::args().find(|arg| arg.starts_with("volume="));
    note(&format!("started {}", volume.unwrap_or_default()));
    match &*mode {
        "no key" => {
            eprintln!("API key secret-do-not-print was rejected");
            std::process::exit(3);
        }
        "key" => {
            let mut key = String::new();
            std::io::stdin().read_to_string(&mut key).unwrap();
            fs::write(folder.join("key.txt"), key).unwrap();
            std::process::exit(0);
        }
        "silent" => {
            fs::write(folder.join("silent.txt"), format!("{} ready", std::process::id())).unwrap();
            return thread::sleep(Duration::from_secs(30));
        }
        _ => {}
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    claim(&folder, std::process::id(), listener.local_addr().unwrap().port());
    // The first one plays. One that was started again has the track, but does nothing with it.
    let again = folder.join("again").exists();
    fs::write(folder.join("again"), "yes").unwrap();
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(40));
        std::process::exit(9); // if the test that started it is stuck
    });
    loop {
        let mut peer = Peer::accept(&listener);
        peer.say(signed_in());
        while let Some(command) = peer.hear() {
            let name = command["command"].as_str().unwrap_or_default();
            note(&command.to_string());
            match name {
                "get_state" if again => peer.say(snapshot("track:1", "paused", false)),
                "get_state" => peer.say(snapshot("track:1", "playing", true)),
                "get_queue" => peer.say(json!({"type": "queue_changed", "upcoming": []})),
                "skip_prev" => std::process::exit(5),
                _ => peer.say(json!({"type": "command_result", "command": name})),
            }
        }
        note("gone");
    }
}

/// Stands for command-center.
#[test]
#[ignore = "is killed by another test"]
fn fake_owner() {
    let Some((_, folder)) = fixture_args() else { return };
    let this = Folder(folder);
    let run = Run::new(this.settings(), parts("plays"));
    run.until_on();
    fs::write(this.0.join("ready.txt"), "ready").unwrap();
    thread::sleep(Duration::from_secs(30));
}

#[test]
fn the_soloist_we_started_ends_when_we_are_killed() {
    let folder = Folder::new();
    let exe = env::current_exe().unwrap();
    let mut owner = std::process::Command::new(exe).args(fixture("fake_owner", "", &folder.0)).spawn().unwrap();
    folder.wait_for("ready.txt", "ready");
    let soloist = soloist_of(&folder);
    assert!(!has_ended(&soloist, Duration::from_millis(100)));
    owner.kill().unwrap(); // only this one process, and nothing in it gets to run any more
    owner.wait().unwrap();
    assert!(has_ended(&soloist, Duration::from_secs(2)));
}

#[test]
fn the_soloist_we_started_ends_with_us() {
    let folder = Folder::new();
    let mut run = Run::new(folder.settings(), parts("plays"));
    let state = run.until_on();
    assert_eq!((&*state.playback.track.uri, state.playback.volume), ("track:1", 42));
    let soloist = soloist_of(&folder);
    let took = run.stop();
    assert!(took < Duration::from_secs(1), "{took:?}");
    assert!(has_ended(&soloist, Duration::ZERO));
}

#[test]
fn a_soloist_that_was_already_running_goes_on() {
    let folder = Folder::new();
    let exe = env::current_exe().unwrap();
    let (other, _stderr) = Child::start(&exe, &fixture("fake_soloist", "plays", &folder.0), Piped::Stderr).unwrap();
    folder.wait_for("again", "yes");
    for _ in 0..2 {
        // Neither leaving nor another output ends it.
        let mut run = Run::new(folder.settings(), parts("plays"));
        run.until_on();
        assert_eq!(folder.read("soloist.pid").trim(), other.id.to_string(), "no second one");
        run.soloist.as_ref().unwrap().output_changed();
        run.send(Command::Pause);
        folder.wait_for("heard.txt", "pause");
        assert!(run.stop() < Duration::from_secs(1));
        folder.wait_for("heard.txt", "gone");
        assert_eq!(other.exit_code(), None);
    }
    assert_eq!(folder.read("heard.txt").matches("started").count(), 1, "started once, by the test");
}

/// Threads of this process that belong to a `Soloist`, with the processor time each has used.
fn our_threads() -> Vec<(String, u32, u64)> {
    let mut found = Vec::new();
    unsafe {
        let all = OwnedHandle::from_raw_handle(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).unwrap().0);
        let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
        let mut more = Thread32First(raw(&all), &mut entry);
        while more.is_ok() {
            if entry.th32OwnerProcessID == std::process::id()
                && let Ok(thread) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, entry.th32ThreadID)
            {
                let thread = OwnedHandle::from_raw_handle(thread.0);
                let name = GetThreadDescription(raw(&thread)).unwrap().to_string().unwrap();
                let mut cycles = 0;
                QueryThreadCycleTime(raw(&thread), &mut cycles).unwrap();
                if name.starts_with("soloist") {
                    found.push((name, entry.th32ThreadID, cycles));
                }
            }
            more = Thread32Next(raw(&all), &mut entry);
        }
    }
    found.sort();
    found
}

/// In a process of its own, where no other test has threads of the same names.
#[test]
#[ignore = "is started by another test"]
fn idle_threads() {
    let Some((mode, folder)) = fixture_args() else { return };
    let mut settings = Folder(folder).settings();
    let expected: &[&str] = match &*mode {
        "missing" => {
            settings.executable = "there-is-no-such-program.exe".into();
            &["soloist"]
        }
        _ => &["soloist", "soloist-exit", "soloist-log", "soloist-session"],
    };
    let mut run = Run::new(settings, parts("plays"));
    run.until(|s| s.link == if mode == "missing" { Link::Missing } else { Link::On });
    thread::sleep(Duration::from_millis(1_800)); // the volume is saved after a second
    let before = our_threads();
    assert_eq!(before.iter().map(|t| &*t.0).collect::<Vec<_>>(), expected);
    thread::sleep(Duration::from_secs(3));
    // Not a single instruction: even one wake-up would show.
    assert_eq!(our_threads(), before);
    run.stop();
    thread::sleep(Duration::from_millis(100));
    assert_eq!(our_threads(), [], "all have ended");
    std::process::exit(77);
}

fn handles_and_memory() -> (u32, usize) {
    let mut handles = 0;
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    unsafe {
        GetProcessHandleCount(GetCurrentProcess(), &mut handles).unwrap();
        let size = size_of_val(&memory) as u32;
        GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut memory).cast(), size).unwrap();
    }
    (handles, memory.PrivateUsage)
}

/// Also in a process of its own, for the same reason.
#[test]
#[ignore = "is started by another test"]
fn over_and_over() {
    let Some((_, folder)) = fixture_args() else { return };
    let folder = Folder(folder);
    let once = || {
        let mut run = Run::new(folder.settings(), parts("plays"));
        let before = handles_and_memory();
        run.until_on();
        let on = handles_and_memory();
        run.stop();
        (before, on)
    };
    once();
    let (handles, memory) = handles_and_memory();
    let (before, on) = once();
    for _ in 0..20 {
        once();
    }
    let after = handles_and_memory();
    let kb = |bytes: usize| bytes / 1024;
    eprintln!("KB: start {}, connected {}, 20 runs later {}", kb(before.1), kb(on.1), kb(after.1));
    eprintln!("handles: {handles}, connected {}, later {}", on.0, after.0);
    assert!(after.0 <= handles + 5, "handles are left");
    assert!(after.1 <= memory + 1024 * 1024, "memory is left");
    std::process::exit(77);
}

fn run_alone(name: &str, mode: &str) {
    let folder = Folder::new();
    let args = fixture(name, mode, &folder.0);
    let output = std::process::Command::new(env::current_exe().unwrap()).args(args).output().unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(77), "{said}");
    println!("{said}");
}

#[test]
fn no_thread_wakes_up_while_nothing_happens() {
    run_alone("idle_threads", "connected");
}

#[test]
fn no_thread_wakes_up_without_a_soloist() {
    run_alone("idle_threads", "missing");
}

#[test]
fn nothing_is_left_behind() {
    run_alone("over_and_over", "");
}
