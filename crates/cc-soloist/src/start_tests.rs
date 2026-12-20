use super::*;
use crate::tests::{Folder, fixture};
use std::net::TcpListener;

#[test]
fn the_arguments() {
    let folder = Folder::new();
    let settings = folder.settings();
    let data: OsString = folder.0.clone().into();
    let expected: [OsString; 8] = [
        "--device-name".into(),
        "Test".into(),
        "--data-dir".into(),
        data.clone(),
        "--ws".into(),
        "127.0.0.1:0".into(),
        "--initial-volume".into(),
        "7".into(),
    ];
    assert_eq!(arguments(&settings, Some(7)), expected);
    assert_eq!(arguments(&settings, None), expected[..6]);
    assert_eq!(key_arguments(&settings), ["setup-api-key".into(), "--data-dir".into(), data]);
}

#[test]
fn only_addresses_of_this_pc() {
    let folder = Folder::new();
    let write = |address: &str, port: &str| {
        fs::write(folder.0.join("ws.addr"), address).unwrap();
        fs::write(folder.0.join("ws.port"), port).unwrap();
        read_endpoint(&folder.0)
    };
    assert_eq!(read_endpoint(&folder.0), Ok(None));
    assert_eq!(write("127.0.0.1\n", "9090\n"), Ok(Some("127.0.0.1:9090".parse().unwrap())));
    assert_eq!(write("::1", "9090"), Ok(Some("[::1]:9090".parse().unwrap())));
    for (address, port) in [
        ("0.0.0.0", "9090"),
        ("192.168.1.1", "9090"),
        ("example.com", "9090"),
        ("127.0.0.1", "0"),
        ("127.0.0.1", "70000"),
        ("127.0.0.1", "\0\0\0\0"),
        ("127.0.0.1", &"9".repeat(1000)),
    ] {
        assert!(write(address, port).is_err(), "{address}:{port}");
    }
}

#[test]
fn reads_the_process_id() {
    let folder = Folder::new();
    assert_eq!(read_pid(&folder.0), Ok(None));
    for (text, expected) in [("12\n", Some(12)), ("0", None), ("-5", None), ("", None), ("abc", None)] {
        fs::write(folder.0.join("soloist.pid"), text).unwrap();
        assert_eq!(read_pid(&folder.0).ok().flatten(), expected, "{text}");
    }
}

#[test]
fn recognizes_a_process_by_its_program() {
    let me = fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
    assert_eq!(runs(std::process::id(), &me), Ok(true));
    assert_eq!(runs(std::process::id(), Path::new(r"C:\other.exe")), Ok(false));
    assert_eq!(runs(u32::MAX - 3, &me), Ok(false));
    let args = fixture("fake_soloist", "silent", &Folder::new().0);
    let (child, _stderr) = Child::start(&me, &args, Piped::Stderr).unwrap();
    assert_eq!(runs(child.id, &me), Ok(true));
    child.kill();
    assert_eq!(runs(child.id, &me), Ok(false), "still known to Windows, but over");
}

#[test]
fn finds_programs() {
    assert!(find_executable("there-is-no-such-program.exe").is_none());
    assert!(find_executable(r"C:\there\is\none.exe").is_none());
    assert!(find_executable("").is_none());
    assert!(find_executable("a\0b").is_none());
    assert!(find_executable("cmd").is_some_and(|p| p.ends_with("cmd.exe")));
    assert!(find_executable(" cmd.exe ").is_some());
}

#[test]
fn reasons_do_not_repeat_the_log() {
    let why = why_it_ended(1, "API key secret-do-not-print was rejected");
    assert!(why.contains("API key") && !why.contains("secret"));
    assert!(why_it_ended(1, "this build has expired").contains("current Soloist build"));
    assert!(why_it_ended(1, "Already running").contains("Another Soloist"));
    assert!(why_it_ended(0xC000_0005, "").contains("installed build"));
}

#[test]
fn the_key_goes_through_stdin() {
    let folder = Folder::new();
    let settings = folder.settings();
    let key = |mode: &'static str, key: &str| {
        set_up_key(&settings, &move |s: &Settings| fixture("fake_soloist", mode, &s.data_dir), key)
    };
    assert_eq!(key("key", "  some-key-123 "), Ok(()));
    assert_eq!(folder.read("key.txt"), "some-key-123\n");
    let refused = key("no key", "some-key-123").unwrap_err();
    assert!(!refused.contains("some-key") && !refused.contains("secret"));
    for bad in ["", "   ", "two\nlines", &"k".repeat(3000)] {
        assert!(key("key", bad).is_err());
    }
    let missing = Settings { executable: "there-is-no-such-program.exe".into(), ..folder.settings() };
    assert!(crate::set_up_key(&missing, "some-key-123").unwrap_err().contains("not found"));
}

#[test]
fn settings_are_checked() {
    let folder = Folder::new();
    assert!(check(&folder.settings()).is_ok());
    assert!(check(&Settings { device: " ".into(), ..folder.settings() }).is_err());
    assert!(check(&Settings { device: "x".repeat(101), ..folder.settings() }).is_err());
    assert!(check(&Settings { data_dir: "relative".into(), ..folder.settings() }).is_err());
}

#[test]
fn tells_about_new_files() {
    let folder = Folder::new();
    let changes = Changes::of(&folder.0).unwrap();
    let ready = |ms| wait(&[changes.handle()], Some(Duration::from_millis(ms))).is_some();
    assert!(!ready(0));
    folder.claim(1, &TcpListener::bind("127.0.0.1:0").unwrap());
    assert!(ready(2_000));
}
