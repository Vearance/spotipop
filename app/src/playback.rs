use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use crate::domain::{LyricLine, LyricStatus, Snapshot, SnapshotError};

const DISCONNECT_AFTER: Duration = Duration::from_secs(6);
const SEEK_THRESHOLD_MS: f64 = 1_800.0;
const RETIRED_SESSION_LIMIT: usize = 20;

#[derive(Clone, Debug, Default)]
pub struct PlaybackState {
    snapshot: Option<Snapshot>,
    lines: Vec<LyricLine>,
    active_line_id: Option<u32>,
    received_at: Option<Instant>,
    retired_sessions: VecDeque<String>,
    connected: bool,
    animate_line: bool,
    recenter: u64,
}

impl PlaybackState {
    pub fn accept(
        &mut self,
        incoming: Snapshot,
        now: Instant,
        offset_ms: f64,
    ) -> Result<bool, SnapshotError> {
        incoming.validate()?;

        if self.retired_sessions.contains(&incoming.session) {
            return Ok(false);
        }
        if self.snapshot.as_ref().is_some_and(|current| {
            current.session == incoming.session && incoming.sequence <= current.sequence
        }) {
            return Ok(false);
        }

        let track_changed = self
            .snapshot
            .as_ref()
            .is_some_and(|current| current.track_id != incoming.track_id);
        self.animate_line = self.is_fresh(now)
            && self
                .snapshot
                .as_ref()
                .is_some_and(|current| current.session == incoming.session)
            && !track_changed
            && (incoming.position - self.predicted_position(now)).abs() < SEEK_THRESHOLD_MS;

        if let Some(current) = &self.snapshot
            && current.session != incoming.session
        {
            self.retired_sessions.push_back(current.session.clone());
            if self.retired_sessions.len() > RETIRED_SESSION_LIMIT {
                self.retired_sessions.pop_front();
            }
        }

        if track_changed {
            self.lines.clear();
        }
        if let Some(lines) = &incoming.lines
            && self.lines != *lines
        {
            self.lines.clone_from(lines);
        }

        self.snapshot = Some(incoming);
        self.received_at = Some(now);
        self.tick(now, offset_ms);
        if track_changed || !self.animate_line {
            self.recenter = self.recenter.wrapping_add(1);
        }
        Ok(true)
    }

    pub fn tick(&mut self, now: Instant, offset_ms: f64) {
        self.connected = self.is_fresh(now);
        if !self.connected {
            return;
        }

        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let position = snapshot.duration.min(self.predicted_position(now)) + offset_ms;
        self.active_line_id = self
            .lines
            .iter()
            .rev()
            .find(|line| line.time.is_some_and(|time| time <= position))
            .map(|line| line.id);
    }

    pub fn seek_position(&self, line: &LyricLine, now: Instant) -> Option<f64> {
        let snapshot = self.snapshot.as_ref()?;
        if !self.is_fresh(now) || !self.lines.contains(line) {
            return None;
        }

        let time = line.time?;
        (time.is_finite() && time >= 0.0 && time <= snapshot.duration).then_some(time)
    }

    pub fn seek_target_at_index(&self, index: usize, now: Instant) -> Option<(String, f64)> {
        let snapshot = self.snapshot.as_ref()?;
        let line = self.lines.get(index)?;
        Some((snapshot.track_id.clone(), self.seek_position(line, now)?))
    }

    pub fn validated_seek_target(
        &self,
        track_id: &str,
        position: f64,
        now: Instant,
    ) -> Option<f64> {
        let snapshot = self.snapshot.as_ref()?;
        (self.is_fresh(now)
            && snapshot.track_id == track_id
            && position.is_finite()
            && (0.0..=snapshot.duration).contains(&position))
        .then_some(position)
    }

    pub fn sequence(&self) -> Option<u64> {
        self.snapshot.as_ref().map(|snapshot| snapshot.sequence)
    }

    pub fn connection_status(&self, now: Instant) -> &'static str {
        if self.is_fresh(now) {
            "connected"
        } else {
            "waitingForSpotify"
        }
    }

    pub fn message(&self, now: Instant) -> &'static str {
        let Some(snapshot) = &self.snapshot else {
            return "Open Spotify to get started";
        };
        if !self.is_fresh(now) {
            return "Waiting for Spotify…";
        }

        match snapshot.status {
            LyricStatus::Loading => "Finding lyrics…",
            LyricStatus::Ready => "",
            LyricStatus::Idle => "Play something on Spotify",
            LyricStatus::Unsupported => "Lyrics aren’t available for this item",
            LyricStatus::AuthRequired => "Sign in to Spotify to load lyrics",
            LyricStatus::RateLimited => "Spotify needs a moment. Try another track later.",
            LyricStatus::Error => "Couldn’t load lyrics for this track",
            LyricStatus::Unavailable => "No lyrics for this track",
        }
    }

    pub fn lines(&self) -> &[LyricLine] {
        &self.lines
    }

    pub fn track_title(&self) -> &str {
        self.snapshot
            .as_ref()
            .map_or("", |snapshot| snapshot.title.as_str())
    }

    pub fn artist(&self) -> &str {
        self.snapshot
            .as_ref()
            .map_or("", |snapshot| snapshot.artist.as_str())
    }

    pub fn active_line_id(&self) -> Option<u32> {
        self.active_line_id
    }

    pub fn animate_line(&self) -> bool {
        self.animate_line
    }

    pub fn recenter_generation(&self) -> u64 {
        self.recenter
    }

    fn is_fresh(&self, now: Instant) -> bool {
        self.received_at
            .is_some_and(|received| now.saturating_duration_since(received) <= DISCONNECT_AFTER)
    }

    fn predicted_position(&self, now: Instant) -> f64 {
        let Some(snapshot) = &self.snapshot else {
            return 0.0;
        };
        let elapsed_ms = self
            .received_at
            .map(|received| now.saturating_duration_since(received).as_secs_f64() * 1_000.0)
            .unwrap_or_default();
        snapshot.position + if snapshot.playing { elapsed_ms } else { 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot {
            track_id: "track".into(),
            title: "Title".into(),
            artist: "Artist".into(),
            position: 0.0,
            duration: 6_000.0,
            playing: true,
            status: LyricStatus::Ready,
            lines: Some(vec![
                LyricLine {
                    id: 10,
                    time: Some(1_000.0),
                    text: "first".into(),
                },
                LyricLine {
                    id: 20,
                    time: Some(2_500.0),
                    text: "second".into(),
                },
                LyricLine {
                    id: 21,
                    time: Some(2_500.0),
                    text: "simultaneous".into(),
                },
                LyricLine {
                    id: 30,
                    time: Some(5_000.0),
                    text: "last".into(),
                },
            ]),
            artwork_url: None,
            sequence: 1,
            session: "first".into(),
        }
    }

    #[test]
    fn duplicate_and_out_of_order_snapshots_do_not_refresh_state() {
        let start = Instant::now();
        let mut playback = PlaybackState::default();
        let mut initial = snapshot();
        initial.sequence = 2;
        assert_eq!(playback.accept(initial.clone(), start, 0.0), Ok(true));

        initial.title = "stale".into();
        assert_eq!(
            playback.accept(initial, start + Duration::from_secs(5), 0.0),
            Ok(false)
        );
        playback.tick(start + Duration::from_secs(7), 0.0);
        assert_eq!(
            playback.connection_status(start + Duration::from_secs(7)),
            "waitingForSpotify"
        );
        assert_eq!(
            playback.message(start + Duration::from_secs(7)),
            "Waiting for Spotify…"
        );
    }

    #[test]
    fn session_changes_retire_the_previous_session() {
        let start = Instant::now();
        let mut playback = PlaybackState::default();
        let mut value = snapshot();
        value.sequence = 50;
        assert_eq!(playback.accept(value.clone(), start, 0.0), Ok(true));

        value.session = "second".into();
        value.sequence = 1;
        value.title = "new session".into();
        assert_eq!(
            playback.accept(value.clone(), start + Duration::from_secs(1), 0.0),
            Ok(true)
        );

        value.session = "first".into();
        value.sequence = 51;
        assert_eq!(
            playback.accept(value, start + Duration::from_secs(2), 0.0),
            Ok(false)
        );
        assert_eq!(playback.message(start + Duration::from_secs(2)), "");
    }

    #[test]
    fn current_line_uses_monotonic_time_and_last_duplicate_timestamp() {
        let start = Instant::now();
        let mut playback = PlaybackState::default();
        assert_eq!(playback.accept(snapshot(), start, 0.0), Ok(true));
        assert_eq!(playback.active_line_id(), None);

        playback.tick(start + Duration::from_millis(1_000), 0.0);
        assert_eq!(playback.active_line_id(), Some(10));
        playback.tick(start + Duration::from_millis(2_500), 0.0);
        assert_eq!(playback.active_line_id(), Some(21));
        playback.tick(start + Duration::from_secs(6), -3_500.0);
        assert_eq!(playback.active_line_id(), Some(21));
    }

    #[test]
    fn paused_playback_does_not_predict_position_forward() {
        let start = Instant::now();
        let mut playback = PlaybackState::default();
        let mut value = snapshot();
        value.duration = 2_000.0;
        value.position = 1_000.0;
        value.playing = false;
        assert_eq!(playback.accept(value, start, 0.0), Ok(true));

        playback.tick(start + Duration::from_secs(5), 0.0);
        assert_eq!(playback.active_line_id(), Some(10));
    }

    #[test]
    fn heartbeat_preserves_missing_lines_and_empty_lines_clear_them() {
        let start = Instant::now();
        let mut playback = PlaybackState::default();
        let mut value = snapshot();
        value.position = 1_000.0;
        assert_eq!(playback.accept(value.clone(), start, 0.0), Ok(true));
        let accepted_lines = playback.lines().to_vec();

        value.sequence = 2;
        value.lines = None;
        assert_eq!(
            playback.accept(value.clone(), start + Duration::from_millis(200), 0.0),
            Ok(true)
        );
        assert_eq!(playback.lines(), accepted_lines);

        value.sequence = 3;
        value.lines = Some(Vec::new());
        assert_eq!(
            playback.accept(value, start + Duration::from_millis(300), 0.0),
            Ok(true)
        );
        assert!(playback.lines().is_empty());
        assert_eq!(playback.active_line_id(), None);
    }

    #[test]
    fn changed_track_clears_lyrics_and_recenter_generation_advances() {
        let start = Instant::now();
        let mut playback = PlaybackState::default();
        assert_eq!(playback.accept(snapshot(), start, 0.0), Ok(true));
        let first_generation = playback.recenter_generation();

        let mut next = snapshot();
        next.track_id = "other-track".into();
        next.sequence = 2;
        next.lines = None;
        assert_eq!(
            playback.accept(next, start + Duration::from_secs(1), 0.0),
            Ok(true)
        );
        assert!(playback.lines().is_empty());
        assert!(playback.recenter_generation() > first_generation);
    }

    #[test]
    fn seek_requires_fresh_timed_line_on_current_track_within_duration() {
        let start = Instant::now();
        let mut playback = PlaybackState::default();
        let mut value = snapshot();
        value.duration = 2_500.0;
        assert_eq!(playback.accept(value.clone(), start, 0.0), Ok(true));

        assert_eq!(
            playback.seek_position(&playback.lines()[0].clone(), start),
            Some(1_000.0)
        );
        assert_eq!(
            playback.seek_target_at_index(0, start),
            Some(("track".to_owned(), 1_000.0))
        );
        assert_eq!(playback.seek_target_at_index(10, start), None);
        assert_eq!(
            playback.seek_position(&playback.lines()[3].clone(), start),
            None
        );
        assert_eq!(
            playback.seek_position(&playback.lines()[0].clone(), start + Duration::from_secs(7)),
            None
        );

        value.sequence = 2;
        value.lines = Some(vec![LyricLine {
            id: 0,
            time: None,
            text: "plain".into(),
        }]);
        assert_eq!(
            playback.accept(value, start + Duration::from_secs(1), 0.0),
            Ok(true)
        );
        assert_eq!(
            playback.seek_position(&playback.lines()[0].clone(), start),
            None
        );
    }
}
