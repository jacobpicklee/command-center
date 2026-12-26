//! What Battle.net writes into its log while it runs. Nobody promises that format, so whatever is not understood
//! counts as nothing. The lines hold account numbers: none of them may get into our own log.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Read at once. A log is about 300 KB.
const MOST: u64 = 32 << 20;

/// What Battle.net says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Client {
    signed_in: bool,
    knows_games: bool,
    /// Another copy would open instead of telling this one, and the user would have to sign in again.
    pub several: bool,
    pub closing: bool,
    /// What it does with each product, and how that goes.
    work: BTreeMap<String, (String, String)>,
}

impl Client {
    /// Signed in, and able to start games.
    pub fn is_ready(&self) -> bool {
        self.signed_in && self.knows_games
    }

    /// An update that waits for something does not count.
    pub fn updates(&self, product: &str) -> bool {
        self.work.get(product).is_some_and(is_going_on)
    }

    pub fn updates_anything(&self) -> bool {
        self.work.values().any(is_going_on)
    }

    pub fn failed(&self, product: &str) -> bool {
        self.work.get(product).is_some_and(|(what, how)| what != "UpToDate" && matches!(&**how, "Failed" | "Error"))
    }

    /// Takes in one more line of the log.
    pub fn read(&mut self, line: &str) {
        let Some((_, said)) = line.split_once("] {Main} ") else { return };
        let from = |part: &str| line.contains(&format!("[{part}] {{Main}} "));
        if from("BNLogin") && said.starts_with("Logged into Battle.net successfully") {
            self.signed_in = true;
        } else if from("GameController") && said.starts_with("GameController initialization complete") {
            self.knows_games = true;
        } else if from("Main") && said.starts_with("Running in multiple-instance mode") {
            self.several = true;
        } else if from("Main") && said.starts_with("Shutting down Backend") {
            self.closing = true;
        } else if from("InstallManager") {
            if let Some(product) = said.strip_prefix("Update started: ") {
                self.work.insert(product.trim().into(), ("Update".into(), "Running".into()));
            } else if let Some(product) = said.strip_prefix("Update completed: ") {
                self.work.insert(product.trim().into(), ("UpToDate".into(), String::new()));
            }
        } else if from("ProductState")
            && let Some((product, fields)) = said.strip_prefix("InstallState (").and_then(|s| s.split_once("):"))
        {
            // Only what changed is there. A path with spaces in it does no harm.
            let field = |name: &str| fields.split(' ').find_map(|f| f.strip_prefix(name)).map(String::from);
            let (what, how) = (field("currentOperation="), field("currentOperationStatus="));
            if what.is_some() || how.is_some() {
                let work = self.work.entry(product.into()).or_default();
                work.0 = what.unwrap_or(std::mem::take(&mut work.0));
                work.1 = how.unwrap_or(std::mem::take(&mut work.1));
            }
        }
    }
}

fn is_going_on((what, how): &(String, String)) -> bool {
    what == "Update" && matches!(&**how, "Initializing" | "Waiting" | "Running" | "Finalizing")
}

/// The log of the Battle.net that runs, read a piece at a time.
#[derive(Debug)]
pub struct ClientLog {
    path: PathBuf,
    at: u64,
    /// The beginning of a line that is not complete yet.
    rest: Vec<u8>,
    pub client: Client,
}

impl ClientLog {
    /// `since` is when it started, which leaves out the logs of those that ran before.
    pub fn find(since: SystemTime) -> Option<ClientLog> {
        let folder = Path::new(&std::env::var_os("LOCALAPPDATA")?).join(r"Battle.net\Logs");
        ClientLog::find_in(&folder, since)
    }

    fn find_in(folder: &Path, since: SystemTime) -> Option<ClientLog> {
        let mut logs: Vec<(SystemTime, PathBuf)> = fs::read_dir(folder)
            .ok()?
            .flatten()
            .filter(|f| f.file_name().to_str().is_some_and(|n| n.starts_with("battle.net-") && n.ends_with(".log")))
            .filter_map(|f| Some((f.metadata().ok()?.created().ok()?, f.path())))
            .filter(|(created, _)| *created >= since)
            .collect();
        logs.sort();
        let path = logs.into_iter().rev().map(|(_, path)| path).find(|path| !is_messenger(path))?;
        Some(ClientLog { path, at: 0, rest: Vec::new(), client: Client::default() })
    }

    /// Reads what is new. False if that is not possible any more.
    pub fn read(&mut self) -> bool {
        let mut new = Vec::new();
        let read = File::open(&self.path).and_then(|mut file| {
            file.seek(SeekFrom::Start(self.at))?;
            file.take(MOST).read_to_end(&mut new)
        });
        let Ok(length) = read else { return false };
        self.at += length as u64;
        self.rest.append(&mut new);
        let Some(end) = self.rest.iter().rposition(|b| *b == b'\n') else { return true };
        let left = self.rest.split_off(end + 1);
        for line in std::mem::replace(&mut self.rest, left).split(|b| *b == b'\n') {
            self.client.read(String::from_utf8_lossy(line).trim_end());
        }
        true
    }
}

/// A Battle.net that only hands `--exec` to the one that runs leaves a small log too.
fn is_messenger(path: &Path) -> bool {
    let mut start = Vec::new();
    let _ = File::open(path).and_then(|file| file.take(4096).read_to_end(&mut start));
    String::from_utf8_lossy(&start).lines().take(5).any(|line| line.contains("arguments: ") && line.contains("--exec="))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use std::io::Write;

    fn after(lines: &[&str]) -> Client {
        let mut client = Client::default();
        lines.iter().for_each(|said| client.read(&format!("I 2026-01-01 10:00:00.000000 {said}")));
        client
    }

    #[test]
    fn ready_takes_two_lines() {
        let signed_in = "[BNLogin] {Main} Logged into Battle.net successfully. |x=1";
        let games = "[GameController] {Main} GameController initialization complete";
        assert!(!after(&[signed_in]).is_ready() && !after(&[games]).is_ready());
        assert!(after(&[signed_in, games]).is_ready());
        assert!(
            !after(&["[Chat] {Main} Logged into Battle.net successfully.", games]).is_ready(),
            "somebody else said it"
        );
        assert!(after(&["[Main] {Main} Running in multiple-instance mode (authoritative=true)"]).several);
        assert!(after(&["[Main] {Main} Shutting down Backend"]).closing);
        assert_eq!(after(&["", "] {Main} ", "[ProductState] {Main} InstallState (", "nonsense"]), Client::default());
    }

    #[test]
    fn updates_come_and_go() {
        let state = "[ProductState] {Main} InstallState (wowf): currentOperation=Update currentOperationStatus=";
        let running = format!("{state}Running installPath=C:/Program Files (x86)/World of Warcraft playable=1");
        let mut client = after(&[&running]);
        assert!(client.updates("wowf") && client.updates_anything() && !client.updates("wow"));
        client.read("I x [ProductState] {Main} InstallState (wowf): playable=0");
        assert!(client.updates("wowf"), "nothing about that");
        client.read("I x [ProductState] {Main} InstallState (wowf): currentOperationStatus=Paused");
        assert!(!client.updates_anything() && !client.failed("wowf"));
        client.read("I x [ProductState] {Main} InstallState (wowf): currentOperationStatus=Failed");
        assert!(client.failed("wowf") && !client.failed("wow"));
        client.read("I x [InstallManager] {Main} Update started: wowf");
        assert!(client.updates("wowf") && !client.failed("wowf"));
        client.read("I x [InstallManager] {Main} Update completed: wowf");
        assert!(!client.updates_anything());
        assert!(!after(&[&format!("{state}X").replace("=Update", "=UpToDate")]).updates_anything());
    }

    #[test]
    fn a_log_is_read_while_it_grows() {
        let folder = Folder::new();
        let start = SystemTime::UNIX_EPOCH;
        assert!(ClientLog::find_in(folder.path(), start).is_none());
        folder.write("battle.net-1.log", b"I x [Main] {Main} Command line arguments: {[0]=--autostarted}\r\n");
        std::thread::sleep(std::time::Duration::from_millis(30));
        folder.write("battle.net-2.log", b"I x [Main] {Main} Command line arguments: {[0]=--exec=launch WoW}\r\n");
        folder.write("other.log", b"");
        let mut log = ClientLog::find_in(folder.path(), start).unwrap();
        assert!(log.path.ends_with("battle.net-1.log"), "the other one only delivers a message");
        let later = SystemTime::now() + std::time::Duration::from_secs(9);
        assert!(ClientLog::find_in(folder.path(), later).is_none());

        // Battle.net keeps it open.
        let mut file = File::options().append(true).open(&log.path).unwrap();
        file.write_all(b"I x [InstallManager] {Main} Update star").unwrap();
        assert!(log.read() && !log.client.updates_anything(), "half a line");
        file.write_all(b"ted: wow\r\n").unwrap();
        assert!(log.read() && log.client.updates("wow"));
        assert!(log.read(), "nothing new");
        drop(file);
        fs::remove_file(&log.path).unwrap();
        assert!(!log.read());
    }
}
