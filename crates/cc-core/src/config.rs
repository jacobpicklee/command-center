use crate::Hotkey;
use cc_base::log;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// `%APPDATA%\command-center\config.toml`. Anything missing gets its default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub start_with_windows: bool,
    /// Tray icons that stay out of the bar, as lower-case exe names without `.exe`.
    pub hidden_tray_icons: Vec<String>,
    /// App ids from `cc-apps`, in dock order.
    pub dock_pins: Vec<String>,
    /// App ids from `cc-apps`, in Start menu order.
    pub start_pins: Vec<String>,
    pub hotkeys: Hotkeys,
    pub modules: Modules,
    pub music: Music,
    pub games: Games,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub overlay: Hotkey,
    pub launcher: Hotkey,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Modules {
    pub bars: bool,
    pub launcher: bool,
    pub start: bool,
    pub center: bool,
    pub music: bool,
    pub games: bool,
    pub screenshots: bool,
    pub clipboard: bool,
    pub switcher: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Music {
    /// Full path of `soloist.exe`, or only its name to look for it on PATH.
    pub soloist: String,
}

/// What the Games pages list. Tokens and passwords are never in here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Games {
    pub accounts: Vec<GameAccount>,
    pub groups: Vec<GameGroup>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GameAccount {
    /// `cc_play::Game::id`.
    pub game: String,
    /// As shown. Unique within the game.
    pub name: String,
    /// The character to start with, counted from 0. `None` asks in the game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<u8>,
}

/// Accounts that start together, in this order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GameGroup {
    pub game: String,
    pub name: String,
    pub accounts: Vec<String>,
}

impl Default for Hotkeys {
    fn default() -> Hotkeys {
        let ctrl = |vk| Hotkey { ctrl: true, alt: false, shift: false, win: false, vk };
        Hotkeys { overlay: ctrl(0xC0), launcher: ctrl(0x09) }
    }
}

impl Default for Music {
    fn default() -> Music {
        Music { soloist: "soloist.exe".into() }
    }
}

impl Default for Modules {
    fn default() -> Modules {
        Modules {
            bars: true,
            launcher: true,
            start: true,
            center: true,
            music: true,
            games: true,
            screenshots: true,
            clipboard: true,
            switcher: true,
        }
    }
}

impl Modules {
    pub fn get(&self, id: &str) -> bool {
        match id {
            "bars" => self.bars,
            "launcher" => self.launcher,
            "start" => self.start,
            "center" => self.center,
            "music" => self.music,
            "games" => self.games,
            "screenshots" => self.screenshots,
            "clipboard" => self.clipboard,
            "switcher" => self.switcher,
            _ => true,
        }
    }
    pub fn set(&mut self, id: &str, on: bool) {
        match id {
            "bars" => self.bars = on,
            "launcher" => self.launcher = on,
            "start" => self.start = on,
            "center" => self.center = on,
            "music" => self.music = on,
            "games" => self.games = on,
            "screenshots" => self.screenshots = on,
            "clipboard" => self.clipboard = on,
            "switcher" => self.switcher = on,
            _ => {}
        }
    }
}

impl Config {
    /// A broken file is kept as `config.broken.toml` and defaults are used, so a typo never stops us.
    pub(crate) fn load(path: &Path) -> Config {
        let Ok(text) = std::fs::read_to_string(path) else { return Config::default() };
        toml::from_str(&text).unwrap_or_else(|e| {
            log!("config ignored: {e}");
            let _ = std::fs::copy(path, path.with_extension("broken.toml"));
            Config::default()
        })
    }

    pub(crate) fn save(&self, path: &Path) {
        let Ok(text) = toml::to_string_pretty(self) else { return };
        let temp = path.with_extension("tmp");
        if let Err(e) = std::fs::write(&temp, text).and_then(|_| std::fs::rename(&temp, path)) {
            log!("config not saved: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_partial_files() {
        let account = |name: &str, slot| GameAccount { game: "clash".into(), name: name.into(), slot };
        let group = GameGroup { game: "clash".into(), name: "both".into(), accounts: vec!["a".into(), "b".into()] };
        let config = Config {
            dock_pins: vec!["a".into()],
            games: Games { accounts: vec![account("a", Some(2)), account("b", None)], groups: vec![group] },
            ..Default::default()
        };
        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
        let partial: Config = toml::from_str("[hotkeys]\noverlay = \"Ctrl+F1\"").unwrap();
        assert_eq!(partial.hotkeys.overlay.to_string(), "Ctrl+F1");
        assert_eq!(partial.hotkeys.launcher.to_string(), "Ctrl+Tab");
        assert!(partial.modules.bars);
    }
}
