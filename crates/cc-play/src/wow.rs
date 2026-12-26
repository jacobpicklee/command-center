//! World of Warcraft. Battle.net signs in, updates and starts it, so there are no accounts and no files here: only
//! what is installed, what runs, and how to ask Battle.net.

mod client;
mod version;

use crate::{Result, failed, note, process, reason};
use cc_base::wide;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RegGetValueW};
use windows::core::PCWSTR;

pub use client::{Client, ClientLog};
pub use process::Id;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wow {
    Forever,
    Retail,
}

impl Wow {
    pub const ALL: [Wow; 2] = [Wow::Forever, Wow::Retail];

    pub fn name(self) -> &'static str {
        match self {
            Wow::Forever => "Forever",
            Wow::Retail => "Retail",
        }
    }

    fn folder(self) -> &'static str {
        match self {
            Wow::Forever => "_forever_",
            Wow::Retail => "_retail_",
        }
    }

    /// What Battle.net calls it in its log and on its servers.
    pub fn product(self) -> &'static str {
        match self {
            Wow::Forever => "wowf",
            Wow::Retail => "wow",
        }
    }

    /// The same for `--exec`, which wants it in another case.
    fn code(self) -> &'static str {
        match self {
            Wow::Forever => "WoWF",
            Wow::Retail => "WoW",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The game itself. `None` for Classic, a test server and whatever else is in the folder.
    Game(Option<Wow>),
    /// Voice chat, the built-in browser or the crash reporter.
    Helper,
}

/// Where everything is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Install {
    root: PathBuf,
    client: PathBuf,
}

impl Install {
    /// `None` without the game or without Battle.net.
    pub fn find() -> Option<Install> {
        let root = installed("World of Warcraft")?;
        let client = installed("Battle.net")?.join("Battle.net.exe");
        (root.is_dir() && client.is_file()).then_some(Install { root, client })
    }

    pub fn exe(&self, wow: Wow) -> PathBuf {
        self.root.join(wow.folder()).join("Wow.exe")
    }

    /// Where its addons are.
    pub(crate) fn interface(&self, wow: Wow) -> PathBuf {
        self.root.join(wow.folder()).join("Interface")
    }

    pub fn has(&self, wow: Wow) -> bool {
        self.exe(wow).is_file()
    }

    /// Whether a program is one of the games or their helpers.
    pub fn owns(&self, exe: &Path) -> bool {
        self.kind(&exe.to_string_lossy()).is_some()
    }

    fn kind(&self, exe: &str) -> Option<Kind> {
        let exe = exe.to_uppercase();
        let inside = exe.strip_prefix(&process::start_of(&self.root.to_string_lossy()))?;
        let (folder, file) = inside.split_once('\\')?;
        if !folder.starts_with('_') {
            return None;
        }
        match inside.rsplit('\\').next()? {
            "WOWVOICEPROXY.EXE" | "BLIZZARDBROWSER.EXE" | "BLIZZARDERROR.EXE" => Some(Kind::Helper),
            // Add-on managers may be called something similar.
            name if name == file && name.starts_with("WOW") && !name.starts_with("WOWUP") => {
                Some(Kind::Game(Wow::ALL.into_iter().find(|w| w.folder().eq_ignore_ascii_case(folder))))
            }
            _ => None,
        }
    }

    /// What runs of the games, and the processes of Battle.net.
    pub fn running(&self) -> Result<Running> {
        let mut running = Running::default();
        let client = self.client.to_string_lossy().to_uppercase();
        let wanted = |name: &str| {
            let name = name.to_uppercase();
            ["WOW", "BLIZZARD", "BATTLE.NET"].iter().any(|start| name.starts_with(start))
        };
        for (id, exe) in process::list(wanted).or_else(|e| failed(format!("Cannot list the programs: {e}")))? {
            if exe.to_uppercase() == client {
                running.client.push(id);
            } else if let Some(kind) = self.kind(&exe) {
                running.games.push((id, kind));
            }
        }
        Ok(running)
    }

    /// Starts Battle.net, which signs in by itself.
    pub fn start_client(&self) -> Result<()> {
        self.tell_client("--autostarted")
    }

    /// Asks the Battle.net that runs to start a game. It has to be ready, and must not allow several copies: another
    /// one would open instead, and make the user sign in again.
    pub fn launch(&self, wow: Wow) -> Result<()> {
        self.tell_client(&format!("--exec=\"launch {}\"", wow.code()))
    }

    fn tell_client(&self, arguments: &str) -> Result<()> {
        process::start(&self.client, arguments).or_else(|e| failed(format!("Cannot start Battle.net: {}", reason(&e))))
    }

    /// The build that is installed, to compare with [`Install::newest`].
    pub fn build(&self, wow: Wow) -> Option<String> {
        let path = self.root.join(".build.info");
        let text = std::fs::read_to_string(path).inspect_err(|e| note(&format!("no build info: {e}"))).ok()?;
        version::installed(&text, wow.product()).map(|(_, build)| build)
    }

    /// Asks Blizzard's server for the newest build.
    pub fn newest(&self, wow: Wow) -> Result<String> {
        let text = std::fs::read_to_string(self.root.join(".build.info")).unwrap_or_default();
        let region = version::installed(&text, wow.product()).map_or("us".into(), |(region, _)| region);
        version::newest(&cc_net::Client::new()?, wow.product(), &region)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Running {
    pub games: Vec<(Id, Kind)>,
    pub client: Vec<Id>,
}

/// Ends a process, unless its number belongs to another one by now. Blocks until it is gone, up to two seconds.
pub fn end(id: Id) -> Result<()> {
    process::end(id).or_else(|e| failed(format!("Windows does not let it be closed: {}", e.message())))
}

/// Where Windows' list of installed programs says that this one is.
fn installed(name: &str) -> Option<PathBuf> {
    let key = wide(&format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{name}"));
    let value = wide("InstallLocation");
    let mut buffer = [0u16; 1024];
    let mut size = size_of_val(&buffer) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6432KEY,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let path = PathBuf::from(cc_base::from_wide(&buffer));
    (status == ERROR_SUCCESS && path.is_absolute()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_told_apart_by_folder() {
        let install = Install { root: r"C:\Games\World of Warcraft".into(), client: r"C:\B\Battle.net.exe".into() };
        let kind = |path: &str| install.kind(&format!(r"C:\GAMES\world of warcraft\{path}"));
        assert_eq!(kind(r"_retail_\Wow.exe"), Some(Kind::Game(Some(Wow::Retail))));
        assert_eq!(kind(r"_forever_\WoW.exe"), Some(Kind::Game(Some(Wow::Forever))));
        assert_eq!(kind(r"_classic_era_\WowClassic.exe"), Some(Kind::Game(None)));
        assert_eq!(kind(r"_xptr_\Wow.exe"), Some(Kind::Game(None)));
        assert_eq!(kind(r"_retail_\Utils\WowVoiceProxy.exe"), Some(Kind::Helper));
        assert_eq!(kind(r"_forever_\BlizzardError.exe"), Some(Kind::Helper));
        assert_eq!(kind("World of Warcraft Launcher.exe"), None);
        assert_eq!(kind(r"_retail_\Interface\Setup.exe"), None);
        assert_eq!(kind(r"_retail_\Tools\WowTool.exe"), None);
        assert_eq!(kind(r"_retail_\WowUp-CF.exe"), None);
        assert_eq!(kind(r"WowUp\WowUp-CF.exe"), None);
        assert_eq!(install.kind(r"C:\Games\World of Warcraft 2\_retail_\Wow.exe"), None);
        assert!(!install.owns(Path::new("")));
    }

    #[test]
    fn looking_works_on_any_pc() {
        assert_eq!(installed("nothing is called this"), None);
        if let Some(install) = Install::find() {
            install.running().unwrap();
        }
    }
}
