use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

pub const MAX_POSITION_MS: f64 = 86_400_000.0;
pub const MAX_SAFE_SEQUENCE: u64 = 9_007_199_254_740_991;
pub const MAX_LYRIC_LINES: usize = 5_000;

const MAX_TRACK_ID_LENGTH: usize = 200;
const MAX_METADATA_LENGTH: usize = 2_000;
const MAX_SESSION_LENGTH: usize = 100;
const MAX_LINE_LENGTH: usize = 10_000;
const MAX_ARTWORK_URL_LENGTH: usize = 2_048;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    pub id: u32,
    pub time: Option<f64>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricStatus {
    Ready,
    Loading,
    Unavailable,
    Error,
    Idle,
    Unsupported,
    RateLimited,
    AuthRequired,
}

impl LyricStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Loading => "loading",
            Self::Unavailable => "unavailable",
            Self::Error => "error",
            Self::Idle => "idle",
            Self::Unsupported => "unsupported",
            Self::RateLimited => "rate_limited",
            Self::AuthRequired => "auth_required",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    #[serde(rename = "trackID")]
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub position: f64,
    pub duration: f64,
    pub playing: bool,
    pub status: LyricStatus,
    pub lines: Option<Vec<LyricLine>>,
    #[serde(rename = "artworkURL")]
    pub artwork_url: Option<String>,
    pub sequence: u64,
    pub session: String,
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum SnapshotError {
    #[error("snapshot is invalid")]
    Invalid,
}

impl Snapshot {
    pub fn validate(&self) -> Result<(), SnapshotError> {
        if !valid_time(self.position)
            || !valid_time(self.duration)
            || utf16_len(&self.track_id) > MAX_TRACK_ID_LENGTH
            || utf16_len(&self.title) > MAX_METADATA_LENGTH
            || utf16_len(&self.artist) > MAX_METADATA_LENGTH
            || self.session.is_empty()
            || utf16_len(&self.session) > MAX_SESSION_LENGTH
            || self.sequence > MAX_SAFE_SEQUENCE
            || self
                .lines
                .as_ref()
                .is_some_and(|lines| lines.len() > MAX_LYRIC_LINES)
        {
            return Err(SnapshotError::Invalid);
        }

        if let Some(artwork_url) = &self.artwork_url
            && (utf16_len(artwork_url) > MAX_ARTWORK_URL_LENGTH || !valid_artwork_url(artwork_url))
        {
            return Err(SnapshotError::Invalid);
        }

        let Some(lines) = &self.lines else {
            return Ok(());
        };

        let all_timed = lines.first().is_some_and(|line| line.time.is_some());
        let mut previous_time = None;
        let mut ids = HashSet::with_capacity(lines.len());

        for line in lines {
            if utf16_len(&line.text) > MAX_LINE_LENGTH
                || line.time.is_some() != all_timed
                || !ids.insert(line.id)
            {
                return Err(SnapshotError::Invalid);
            }

            if let Some(time) = line.time {
                if !valid_time(time) || previous_time.is_some_and(|previous| time < previous) {
                    return Err(SnapshotError::Invalid);
                }
                previous_time = Some(time);
            }
        }

        Ok(())
    }
}

fn valid_time(value: f64) -> bool {
    value.is_finite() && (0.0..MAX_POSITION_MS).contains(&value)
}

fn utf16_len(value: &str) -> usize {
    value.encode_utf16().count()
}

fn valid_artwork_url(value: &str) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };

    url.scheme() == "https"
        && matches!(
            url.host_str(),
            Some("i.scdn.co" | "image-cdn-ak.spotifycdn.com" | "image-cdn-fa.spotifycdn.com")
        )
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.port_or_known_default() == Some(443)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot {
            track_id: "spotify:track:abc".into(),
            title: "Title".into(),
            artist: "Artist".into(),
            position: 1_200.0,
            duration: 200_000.0,
            playing: true,
            status: LyricStatus::Ready,
            lines: Some(vec![
                LyricLine {
                    id: 0,
                    time: Some(1_000.0),
                    text: "first".into(),
                },
                LyricLine {
                    id: 1,
                    time: Some(2_000.0),
                    text: "next".into(),
                },
            ]),
            artwork_url: Some("https://i.scdn.co/image/abc".into()),
            sequence: 1,
            session: "session-a".into(),
        }
    }

    #[test]
    fn snapshot_round_trip_preserves_companion_wire_names() {
        let value = snapshot();
        let encoded = serde_json::to_string(&value).expect("snapshot serializes");
        assert!(encoded.contains("\"trackID\""));
        assert!(encoded.contains("\"artworkURL\""));

        let decoded: Snapshot = serde_json::from_str(&encoded).expect("snapshot deserializes");
        assert_eq!(decoded, value);
        assert_eq!(decoded.validate(), Ok(()));
    }

    #[test]
    fn accepts_missing_lines_plain_lyrics_and_equal_timestamps() {
        let mut value = snapshot();
        value.lines = None;
        assert_eq!(value.validate(), Ok(()));

        value.lines = Some(vec![LyricLine {
            id: 0,
            time: None,
            text: "plain".into(),
        }]);
        assert_eq!(value.validate(), Ok(()));

        value.lines = Some(vec![
            LyricLine {
                id: 0,
                time: Some(1_000.0),
                text: "first".into(),
            },
            LyricLine {
                id: 1,
                time: Some(1_000.0),
                text: "simultaneous".into(),
            },
        ]);
        assert_eq!(value.validate(), Ok(()));
    }

    #[test]
    fn rejects_non_finite_or_out_of_range_positions_and_times() {
        for invalid in [f64::NAN, f64::INFINITY, -1.0, MAX_POSITION_MS] {
            let mut value = snapshot();
            value.position = invalid;
            assert_eq!(value.validate(), Err(SnapshotError::Invalid));

            let mut value = snapshot();
            value.lines.as_mut().unwrap()[0].time = Some(invalid);
            assert_eq!(value.validate(), Err(SnapshotError::Invalid));
        }
    }

    #[test]
    fn rejects_unknown_mixed_or_descending_lyric_times() {
        let mut value = snapshot();
        value.lines.as_mut().unwrap()[1].time = Some(500.0);
        assert_eq!(value.validate(), Err(SnapshotError::Invalid));

        value.lines.as_mut().unwrap()[1].time = None;
        assert_eq!(value.validate(), Err(SnapshotError::Invalid));

        value.lines.as_mut().unwrap()[0].time = None;
        value.lines.as_mut().unwrap()[1].time = Some(2_000.0);
        assert_eq!(value.validate(), Err(SnapshotError::Invalid));
    }

    #[test]
    fn rejects_duplicate_ids_oversized_values_and_unsafe_sequences() {
        let mut value = snapshot();
        value.lines.as_mut().unwrap()[1].id = 0;
        assert_eq!(value.validate(), Err(SnapshotError::Invalid));

        let mut value = snapshot();
        value.title = "x".repeat(MAX_METADATA_LENGTH + 1);
        assert_eq!(value.validate(), Err(SnapshotError::Invalid));

        let mut value = snapshot();
        value.sequence = MAX_SAFE_SEQUENCE + 1;
        assert_eq!(value.validate(), Err(SnapshotError::Invalid));

        let mut value = snapshot();
        value.session.clear();
        assert_eq!(value.validate(), Err(SnapshotError::Invalid));
    }

    #[test]
    fn artwork_must_use_an_approved_https_spotify_host() {
        let mut value = snapshot();
        for invalid in [
            "http://i.scdn.co/image/abc",
            "https://evil.example/image/abc",
            "https://user@i.scdn.co/image/abc",
            "https://i.scdn.co:444/image/abc",
            "https://i.scdn.co/image/abc#fragment",
        ] {
            value.artwork_url = Some(invalid.into());
            assert_eq!(value.validate(), Err(SnapshotError::Invalid), "{invalid}");
        }
    }
}
