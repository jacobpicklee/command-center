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
}

impl Default for Hotkeys {
    fn default() -> Hotkeys {
        let ctrl = |vk| Hotkey { ctrl: true, alt: false, shift: false, win: false, vk };
        Hotkeys { overlay: ctrl(0xC0), launcher: ctrl(0x09) }
    }
}

impl Default for Modules {
    fn default() -> Modules {
        Modules { bars: true, launcher: true, start: true, center: true }
    }
}

impl Modules {
    pub fn get(&self, id: &str) -> bool {
        match id {
            "bars" => self.bars,
            "launcher" => self.launcher,
            "start" => self.start,
            "center" => self.center,
            _ => true,
        }
    }
    pub fn set(&mut self, id: &str, on: bool) {
        match id {
            "bars" => self.bars = on,
            "launcher" => self.launcher = on,
            "start" => self.start = on,
            "center" => self.center = on,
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
        let config = Config { dock_pins: vec!["a".into()], ..Default::default() };
        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
        let partial: Config = toml::from_str("[hotkeys]\noverlay = \"Ctrl+F1\"").unwrap();
        assert_eq!(partial.hotkeys.overlay.to_string(), "Ctrl+F1");
        assert_eq!(partial.hotkeys.launcher.to_string(), "Ctrl+Tab");
        assert!(partial.modules.bars);
    }
}
