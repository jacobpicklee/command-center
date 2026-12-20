//! Notices when Windows plays through another device.

use cc_sys::audio::State;

/// The id of the default output device as it was last seen.
#[derive(Default)]
pub struct Output(Option<String>);

impl Output {
    /// True if sound now goes to another device than before. Having none for a moment, as while one is unplugged, does
    /// not count: the next one does.
    pub fn changed(&mut self, state: &State) -> bool {
        let Some(device) = state.devices.iter().find(|d| d.default) else { return false };
        let before = self.0.replace(device.id.clone());
        before.is_some_and(|before| before != device.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_sys::audio::Device;

    #[test]
    fn only_another_default_counts() {
        let state = |default: &str, volume: f32| {
            let device = |id: &str| Device { id: id.into(), name: id.into(), default: id == default };
            State { volume, muted: false, devices: vec![device("a"), device("b")] }
        };
        let mut output = Output::default();
        assert!(!output.changed(&State::default()), "nothing to play on yet");
        assert!(!output.changed(&state("a", 0.5)), "the first one");
        assert!(!output.changed(&state("a", 0.7)), "only louder");
        assert!(output.changed(&state("b", 0.7)));
        assert!(!output.changed(&state("none", 0.7)));
        assert!(!output.changed(&state("b", 0.7)), "back to the same");
        assert!(!output.changed(&State::default()));
        assert!(output.changed(&state("a", 0.7)), "unplugged, then another one");
    }
}
