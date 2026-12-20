//! Which of the two is shown: Spotify, or another program.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Spotify,
    /// Whatever Windows says is playing.
    Program,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    /// Nothing to show.
    Nothing,
    Paused,
    Playing,
}

/// Spotify is shown whenever it plays, and another program only while it plays and Spotify does not. While nothing
/// plays the last one stays, so a pause does not make the bar jump. An open player stays with Spotify as well, or its
/// buttons would change under the pointer.
#[derive(Default)]
pub struct Choice(Option<Source>);

impl Choice {
    pub fn now(&self) -> Option<Source> {
        self.0
    }

    pub fn update(&mut self, spotify: Activity, program: Activity, player_open: bool) {
        use Activity::{Nothing, Playing};
        let of = |source| if source == Source::Spotify { spotify } else { program };
        let find =
            |wanted: fn(Activity) -> bool| [Source::Spotify, Source::Program].into_iter().find(|s| wanted(of(*s)));
        let last = self.0.filter(|source| of(*source) != Nothing);
        if player_open && last == Some(Source::Spotify) {
            return;
        }
        self.0 = find(|a| a == Playing).or(last).or(find(|a| a != Nothing));
    }
}

#[cfg(test)]
mod tests {
    use super::Activity::{Nothing, Paused, Playing};
    use super::Source::{Program, Spotify};
    use super::*;

    /// What is shown after each pair of what Spotify and the other program do.
    fn run(steps: &[(Activity, Activity)]) -> Vec<Option<Source>> {
        let mut choice = Choice::default();
        let step = |&(spotify, program): &(Activity, Activity)| {
            choice.update(spotify, program, false);
            choice.now()
        };
        steps.iter().map(step).collect()
    }

    #[test]
    fn spotify_comes_first() {
        for (spotify, program, shown) in [
            (Nothing, Nothing, None),
            (Playing, Playing, Some(Spotify)),
            (Paused, Paused, Some(Spotify)),
            (Paused, Nothing, Some(Spotify)),
            (Paused, Playing, Some(Program)),
            (Nothing, Playing, Some(Program)),
            (Nothing, Paused, Some(Program)),
        ] {
            assert_eq!(run(&[(spotify, program)]), [shown], "{spotify:?} {program:?}");
        }
    }

    #[test]
    fn a_pause_changes_nothing() {
        let shown = run(&[(Nothing, Playing), (Nothing, Paused), (Paused, Paused), (Paused, Playing)]);
        assert_eq!(shown, [Some(Program); 4]);
        assert_eq!(run(&[(Playing, Paused), (Paused, Paused), (Playing, Paused)]), [Some(Spotify); 3]);
    }

    #[test]
    fn another_program_shows_only_while_spotify_is_silent() {
        let shown =
            run(&[(Playing, Nothing), (Playing, Playing), (Paused, Playing), (Playing, Playing), (Playing, Paused)]);
        assert_eq!(shown, [Some(Spotify), Some(Spotify), Some(Program), Some(Spotify), Some(Spotify)]);
    }

    #[test]
    fn an_open_player_stays_with_spotify() {
        let mut choice = Choice::default();
        choice.update(Playing, Playing, true);
        choice.update(Paused, Playing, true);
        assert_eq!(choice.now(), Some(Spotify));
        choice.update(Paused, Playing, false);
        assert_eq!(choice.now(), Some(Program), "closed");
        choice.update(Paused, Playing, true);
        assert_eq!(choice.now(), Some(Program), "opened with the other program");
        choice.update(Playing, Playing, true);
        assert_eq!(choice.now(), Some(Spotify));
        choice.update(Nothing, Playing, true);
        assert_eq!(choice.now(), Some(Program), "signed out");
    }

    #[test]
    fn a_source_that_is_gone_makes_room() {
        let shown = run(&[(Paused, Playing), (Paused, Nothing), (Nothing, Nothing)]);
        assert_eq!(shown, [Some(Program), Some(Spotify), None]);
    }
}
