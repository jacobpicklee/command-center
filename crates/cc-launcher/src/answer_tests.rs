use super::*;
use cc_apps::AppKind;

fn app(name: &str) -> App {
    App { id: name.into(), name: name.into(), exe: None, kind: AppKind::Shell }
}

fn file(path: &str) -> FileHit {
    FileHit { path: path.into(), folder: false }
}

fn proc(name: &str, pid: u32, mb: u64) -> Proc {
    Proc { pid, name: name.into(), path: name.into(), memory: mb << 20, started: 0 }
}

struct Given {
    apps: Vec<App>,
    loaded: bool,
    top: Vec<String>,
    files: Vec<FileHit>,
    waiting: bool,
    processes: Option<Vec<Proc>>,
    confirm: Option<Sys>,
}

fn given() -> Given {
    Given {
        apps: ["Discord", "Lockhunter", "Steam", "Settings", "Snipping Tool"].map(app).into(),
        loaded: true,
        top: ["Steam", "gone", "Discord"].map(String::from).into(),
        files: Vec::new(),
        waiting: false,
        processes: None,
        confirm: None,
    }
}

impl Given {
    fn ask(&self, query: &str) -> Answer {
        answer(
            query,
            &Sources {
                apps: &self.apps,
                loaded: self.loaded,
                boost: &|_| 0,
                top: &self.top,
                files: &self.files,
                waiting: self.waiting,
                processes: self.processes.as_deref(),
                confirm: self.confirm,
            },
        )
    }
    fn titles(&self, query: &str) -> Vec<String> {
        self.ask(query).items.into_iter().map(|i| i.title).collect()
    }
}

#[test]
fn modes() {
    assert_eq!(Mode::of("  "), Mode::Empty);
    assert_eq!(Mode::of("> ipconfig /all "), Mode::Command("ipconfig /all"));
    assert_eq!(Mode::of("kill"), Mode::Kill(""));
    assert_eq!(Mode::of("KILL  chrome "), Mode::Kill("chrome"));
    assert_eq!(Mode::of("killer"), Mode::Search("killer"));
    assert_eq!(Mode::of("kil"), Mode::Search("kil"));
    assert_eq!(Mode::of("ab猫cd"), Mode::Search("ab猫cd"));
}

#[test]
fn an_empty_query_shows_habits() {
    assert_eq!(given().titles(""), ["Steam", "Discord"]);
}

#[test]
fn apps_then_files_then_the_fallback() {
    let mut g = given();
    g.files = vec![file(r"C:\docs\disco.txt")];
    let answer = g.ask("disc");
    assert!(answer.settled);
    let titles: Vec<_> = answer.items.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, ["Discord", "disco.txt", "Search Google for “disc”"]);
    assert_eq!(answer.items[1].subtitle, r"C:\docs");
}

#[test]
fn a_late_file_may_take_the_top_only_while_nothing_is_highlighted() {
    let mut g = given();
    g.waiting = true;
    assert!(!g.ask("report").settled, "only a web search so far");
    assert!(g.ask("disc").settled, "an app is already there");
    assert!(g.ask("github.com").settled, "an address is what was meant");
}

#[test]
fn addresses_come_before_files() {
    let mut g = given();
    g.files = vec![file(r"C:\x\github.com.txt")];
    assert_eq!(g.titles("github.com"), ["Open github.com", "github.com.txt"]);
}

#[test]
fn calculations_come_first() {
    assert_eq!(given().titles("2^10"), ["1024", "Search Google for “2^10”"]);
    let mut loading = given();
    loading.loaded = false;
    assert_eq!(loading.titles("2^10"), ["1024"]);
    let answer = loading.ask("disc");
    assert_eq!((answer.items.len(), answer.status), (0, Some("Loading apps…")));
}

#[test]
fn system_commands_need_a_word_and_rank_under_equal_apps() {
    let g = given();
    assert_eq!(g.titles("lo")[..1], ["Lockhunter"]);
    assert!(!g.titles("lo").contains(&"Lock".into()));
    assert_eq!(g.titles("lock")[..2], ["Lock", "Lockhunter"], "exact beats prefix");
    assert_eq!(g.titles("loc")[..2], ["Lockhunter", "Lock"]);
    assert_eq!(g.titles("shutdown")[0], "Shut down");
    assert_eq!(g.titles("reboot")[0], "Restart");
    assert_eq!(g.titles("recycle")[0], "Empty recycle bin");
    assert_eq!(g.titles("set")[0], "Settings");
    assert!(!g.titles("tart").contains(&"Restart".into()), "no matches inside a word");
}

#[test]
fn dangerous_commands_ask_again() {
    let mut g = given();
    g.confirm = Some(Sys::Restart);
    let item = &g.ask("restart").items[0];
    assert_eq!((item.title.as_str(), item.subtitle.as_str()), ("Restart?", "Press Enter again"));
    assert!(Sys::Restart.asks_first() && Sys::ShutDown.asks_first() && Sys::SignOut.asks_first());
    assert!(!Sys::Lock.asks_first() && !Sys::Sleep.asks_first() && !Sys::EmptyBin.asks_first());
}

#[test]
fn commands_and_processes_stand_alone() {
    let mut g = given();
    assert_eq!(g.titles("> dir & echo hi"), ["dir & echo hi"]);
    assert_eq!(g.titles(">"), ["Open a command window"]);
    assert_eq!(g.ask("kill ").status, Some("Reading processes…"));
    g.processes = Some(vec![proc("a.exe", 1, 5), proc("chrome.exe", 2, 2000), proc("b.exe", 3, 50)]);
    assert_eq!(g.titles("kill"), ["chrome.exe", "b.exe", "a.exe"], "largest first");
    let found = g.ask("kill chr");
    assert_eq!(found.items.len(), 1);
    assert_eq!(found.items[0].subtitle, "PID 2 · 2.0 GB");
    assert_eq!(g.ask("kill zzz").status, Some("No matching process"));
}

#[test]
fn never_more_than_twenty() {
    let mut g = given();
    g.apps = (0..50).map(|i| app(&format!("Program {i}"))).collect();
    g.files = (0..20).map(|i| file(&format!(r"C:\program{i}.txt"))).collect();
    let items = g.ask("program").items;
    assert_eq!(items.len(), MOST);
    assert!(matches!(items.last().map(|i| &i.target), Some(Target::Search(_))));
}

#[test]
fn long_paths_keep_their_end() {
    let path = format!(r"C:\Users\someone\{}\last folder", "very long folder name\\".repeat(8));
    let short = short_path(&path, 40);
    assert!(short.starts_with(r"C:\…\") && short.ends_with(r"\last folder"), "{short}");
    assert!(short.chars().count() <= 40);
    assert_eq!(short_path(r"C:\a", 40), r"C:\a");
}
