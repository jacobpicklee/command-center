//! The volume as shown. Turning the wheel shows the new value at once; what the audio service reports back
//! meanwhile is older than that and waits until the wheel has stopped.

use crate::meter;
use crate::view::{Sign, Volume};
use cc_sys::audio::State;

const STEP: f32 = 0.02;

#[derive(Default)]
pub struct Level {
    reported: State,
    /// Volume and mute as the user just set them.
    wanted: Option<(f32, bool)>,
    percent: bool,
}

impl Level {
    pub fn report(&mut self, state: State) {
        self.reported = state;
    }

    /// The wheel has been still for a moment.
    pub fn settle(&mut self) {
        self.wanted = None;
        self.percent = false;
    }

    fn now(&self) -> (f32, bool) {
        self.wanted.unwrap_or((self.reported.volume, self.reported.muted))
    }

    fn device(&self) -> Option<&str> {
        self.reported.devices.iter().find(|d| d.default).map(|d| d.name.as_str())
    }

    pub fn has_device(&self) -> bool {
        self.device().is_some()
    }

    pub fn meter(&self) -> meter::View {
        let (volume, muted) = self.now();
        meter::View { sign: Sign::volume(volume, muted, self.has_device()), volume, muted }
    }

    /// Returns the volume and mute to set, or `None` without a device.
    pub fn wheel(&mut self, notches: f32) -> Option<(f32, bool)> {
        self.device()?;
        let (volume, muted) = self.now();
        // Louder also means audible, as with the volume keys.
        let new = ((volume + notches * STEP).clamp(0.0, 1.0), muted && notches < 0.0);
        self.percent = true;
        self.wanted = Some(new);
        Some(new)
    }

    /// Returns the mute to set.
    pub fn mute(&mut self) -> Option<bool> {
        self.device()?;
        let (volume, muted) = self.now();
        self.percent = false;
        self.wanted = Some((volume, !muted));
        Some(!muted)
    }

    pub fn view(&self) -> Volume {
        let (volume, muted) = self.now();
        Volume {
            sign: Sign::volume(volume, muted, self.device().is_some()),
            percent: self.percent.then(|| percent(volume)),
        }
    }

    pub fn tip(&self) -> String {
        let (volume, muted) = self.now();
        let Some(device) = self.device() else { return "No output device".into() };
        let state = if muted { "Muted".into() } else { format!("{}%", percent(volume)) };
        format!("{state}\n{device}")
    }
}

fn percent(volume: f32) -> u32 {
    (volume * 100.0).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_sys::audio::Device;

    fn state(volume: f32, muted: bool) -> State {
        let devices = vec![Device { id: "1".into(), name: "Speakers".into(), default: true }];
        State { volume, muted, devices }
    }

    fn level(volume: f32, muted: bool) -> Level {
        let mut level = Level::default();
        level.report(state(volume, muted));
        level
    }

    #[test]
    fn echoes_do_not_pull_the_value_back() {
        let mut l = level(0.40, false);
        l.wheel(1.0);
        l.wheel(1.0);
        l.report(state(0.42, false));
        assert_eq!(l.view().percent, Some(44));
        assert!((l.meter().volume - 0.44).abs() < 0.001, "the meter shows the same");
        let (volume, _) = l.wheel(1.0).unwrap();
        assert!((volume - 0.46).abs() < 0.001);
        l.report(state(0.46, false));
        l.settle();
        assert_eq!((l.view().percent, l.tip().as_str()), (None, "46%\nSpeakers"));
    }

    #[test]
    fn limits_and_mute() {
        let mut l = level(0.99, true);
        assert_eq!(l.wheel(1.0), Some((1.0, false)), "louder unmutes");
        let mut l = level(0.01, true);
        assert_eq!(l.wheel(-1.0), Some((0.0, true)), "softer does not");
        assert_eq!(l.mute(), Some(false));
        assert_eq!(l.mute(), Some(true), "twice in a row, before any report");
        assert_eq!(l.view().percent, None);
    }

    #[test]
    fn without_a_device_nothing_is_set() {
        let mut l = Level::default();
        assert_eq!((l.wheel(1.0), l.mute()), (None, None));
        assert_eq!(l.view().percent, None);
    }
}
