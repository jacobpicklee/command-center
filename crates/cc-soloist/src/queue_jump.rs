//! Soloist cannot play an entry of the queue, only skip. So going to one is a row of skips, each sent only after the
//! one before has arrived where it should.

use crate::protocol::QUEUE;
use crate::{Can, Playback};
use serde_json::Value;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const STEP: Duration = Duration::from_secs(8);

#[derive(Debug, PartialEq, Eq)]
pub enum Progress {
    Waiting,
    /// Send the next skip.
    Next,
    Done,
}

pub struct QueueJump {
    /// `queue_id` and `uri` of every track on the way.
    steps: VecDeque<(String, String)>,
    accepted: bool,
    queue_updated: bool,
    /// When to give up waiting for the current skip.
    pub deadline: Instant,
}

impl QueueJump {
    /// The caller sends the first skip.
    pub fn new(playback: &Playback, index: usize, id: &str, now: Instant) -> Result<QueueJump, String> {
        if !playback.can(Can::Next) {
            return Err("Skipping is unavailable right now.".into());
        }
        if index >= QUEUE || playback.queue.get(index).is_none_or(|track| track.queue_id != id) {
            return Err("The queue changed. Select the track again.".into());
        }
        let way = playback.queue.iter().take(index + 1);
        let steps: VecDeque<_> = way.map(|track| (track.queue_id.clone(), track.uri.clone())).collect();
        if steps.iter().any(|(id, uri)| id.is_empty() || uri.is_empty()) {
            return Err("This queue entry is not ready to play.".into());
        }
        Ok(QueueJump { steps, accepted: false, queue_updated: false, deadline: now + STEP })
    }

    /// Call it after every event, with `playback` already up to date.
    pub fn observe(&mut self, event: &Value, playback: &Playback, now: Instant) -> Result<Progress, String> {
        if !playback.logged_in {
            return Err("Queue selection stopped because Soloist signed out.".into());
        }
        self.accepted |= event["type"] == "command_result" && event["command"] == "skip_next";
        self.queue_updated |= event["type"] == "queue_changed";
        let Some((id, uri)) = self.steps.front() else { return Ok(Progress::Done) };
        let head = playback.queue.first().map(|track| &track.queue_id);
        let arrived = self.accepted && self.queue_updated && head != Some(id) && playback.track.uri == *uri;
        if !arrived || self.steps.len() > 1 && !playback.can(Can::Next) {
            return Ok(Progress::Waiting);
        }
        self.steps.pop_front();
        let Some((next, _)) = self.steps.front() else { return Ok(Progress::Done) };
        if head != Some(next) {
            return Err("The queue changed while skipping. Select the track again.".into());
        }
        (self.accepted, self.queue_updated, self.deadline) = (false, false, now + STEP);
        Ok(Progress::Next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Track;
    use serde_json::json;

    fn playback() -> Playback {
        let track = |id: &str| Track { uri: format!("spotify:track:{id}"), queue_id: id.into(), ..Default::default() };
        Playback {
            logged_in: true,
            available_actions: ["skip_next".into()].into(),
            queue: ["a", "b", "c"].map(track).into(),
            ..Default::default()
        }
    }

    fn accepted() -> Value {
        json!({"type": "command_result", "command": "skip_next"})
    }

    #[test]
    fn reaches_the_selected_row_one_confirmed_skip_at_a_time() {
        let mut state = playback();
        let now = Instant::now();
        let mut jump = QueueJump::new(&state, 2, "c", now).unwrap();
        for step in 0..3 {
            assert_eq!(jump.observe(&accepted(), &state, now).unwrap(), Progress::Waiting);
            let next = state.queue.remove(0);
            // The queue can change before the track does.
            assert_eq!(jump.observe(&json!({"type": "queue_changed"}), &state, now).unwrap(), Progress::Waiting);
            state.track = next;
            let expected = if step == 2 { Progress::Done } else { Progress::Next };
            assert_eq!(jump.observe(&json!({"type": "track_changed"}), &state, now).unwrap(), expected);
        }
    }

    #[test]
    fn tells_the_same_song_apart_by_its_queue_entry() {
        let mut state = playback();
        state.queue[1].uri = state.queue[0].uri.clone();
        state.track.uri = state.queue[0].uri.clone();
        let now = Instant::now();
        let mut jump = QueueJump::new(&state, 1, "b", now).unwrap();
        for expected in [Progress::Next, Progress::Done] {
            jump.observe(&accepted(), &state, now).unwrap();
            state.track = state.queue.remove(0);
            assert_eq!(jump.observe(&json!({"type": "queue_changed"}), &state, now).unwrap(), expected);
        }
    }

    #[test]
    fn waits_until_skipping_is_allowed_again() {
        let mut state = playback();
        let now = Instant::now();
        let mut jump = QueueJump::new(&state, 1, "b", now).unwrap();
        jump.observe(&accepted(), &state, now).unwrap();
        state.track = state.queue.remove(0);
        state.available_actions.clear();
        assert_eq!(jump.observe(&json!({"type": "queue_changed"}), &state, now).unwrap(), Progress::Waiting);
        state.available_actions.insert("skip_next".into());
        assert_eq!(jump.observe(&json!({"type": "playback_state"}), &state, now).unwrap(), Progress::Next);
    }

    #[test]
    fn refuses_stale_unavailable_and_incomplete_selections() {
        let now = Instant::now();
        assert!(QueueJump::new(&playback(), 3, "c", now).is_err());
        assert!(QueueJump::new(&playback(), 1, "a", now).is_err());
        let mut state = playback();
        state.queue[0].uri.clear();
        assert!(QueueJump::new(&state, 1, "b", now).is_err());
        state = playback();
        state.available_actions.clear();
        assert!(QueueJump::new(&state, 0, "a", now).is_err());
        state = playback();
        state.logged_in = false;
        assert!(QueueJump::new(&state, 0, "a", now).is_err());
    }

    #[test]
    fn stops_if_the_queue_becomes_another_one() {
        let mut state = playback();
        let now = Instant::now();
        let mut jump = QueueJump::new(&state, 2, "c", now).unwrap();
        assert_eq!(jump.deadline, now + STEP);
        jump.observe(&accepted(), &state, now).unwrap();
        state.track = state.queue.remove(0);
        state.queue.remove(0);
        assert!(jump.observe(&json!({"type": "queue_changed"}), &state, now).is_err());
    }
}
