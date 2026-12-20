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

/// A source stays until it stops and the other one plays, or until it has nothing left to show. So a pause does not
/// make the bar jump from one to the other.
#[derive(Default)]
pub struct Choice(Option<Source>);

impl Choice {
    pub fn now(&self) -> Option<Source> {
        self.0
    }

    pub fn update(&mut self, spotify: Activity, program: Activity) {
        use Activity::{Nothing, Playing};
        let of = |source| if source == Source::Spotify { spotify } else { program };
        let find =
            |wanted: fn(Activity) -> bool| [Source::Spotify, Source::Program].into_iter().find(|s| wanted(of(*s)));
        let playing = find(|a| a == Playing);
        self.0 = match self.0 {
            Some(source) if of(source) == Playing => Some(source),
            Some(source) if of(source) != Nothing => playing.or(Some(source)),
            _ => playing.or(find(|a| a != Nothing)),
        };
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
            choice.update(spotify, program);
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
    fn the_other_one_takes_over_once_it_plays_alone() {
        let shown =
            run(&[(Playing, Nothing), (Playing, Playing), (Paused, Playing), (Playing, Playing), (Playing, Paused)]);
        assert_eq!(shown, [Some(Spotify), Some(Spotify), Some(Program), Some(Program), Some(Spotify)]);
    }

    #[test]
    fn a_source_that_is_gone_makes_room() {
        let shown = run(&[(Paused, Playing), (Paused, Nothing), (Nothing, Nothing)]);
        assert_eq!(shown, [Some(Program), Some(Spotify), None]);
    }
}
