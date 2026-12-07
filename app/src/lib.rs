pub mod domain;
pub mod playback;

use std::{env, time::Instant};

use domain::{LyricLine, LyricStatus, Snapshot};
use playback::PlaybackState;
use slint::{ModelRc, SharedString, VecModel};

slint::include_modules!();

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let window = AppWindow::new()?;
    let now = Instant::now();
    let preview_mode = env::args().any(|argument| argument == "--demo");
    let mut playback = PlaybackState::default();

    if preview_mode {
        playback.accept(demo_snapshot(), now, 0.0)?;
    }

    update_window(&window, &playback, now, preview_mode);
    window.run()?;
    Ok(())
}

pub fn update_window(
    window: &AppWindow,
    playback: &PlaybackState,
    now: Instant,
    preview_mode: bool,
) {
    let view = window.global::<PlaybackData>();
    let connected = playback.connection_status(now) == "connected";
    let rows = playback
        .lines()
        .iter()
        .map(|line| LyricRow {
            text: SharedString::from(line.text.as_str()),
            time_label: line.time.map(format_timestamp).unwrap_or_default().into(),
            is_active: playback.active_line_id() == Some(line.id),
            is_timed: line.time.is_some(),
        })
        .collect::<Vec<_>>();

    view.set_connection_label(
        if preview_mode {
            "Demo preview"
        } else if connected {
            "Spotify connected"
        } else {
            "Waiting for Spotify"
        }
        .into(),
    );

    view.set_track_title(playback.track_title().into());
    view.set_artist(playback.artist().into());
    view.set_message(playback.message(now).into());
    view.set_has_lyrics(connected && !rows.is_empty());
    view.set_lyric_rows(ModelRc::new(VecModel::from(rows)));
}

fn demo_snapshot() -> Snapshot {
    Snapshot {
        track_id: "spotipop:demo".into(),
        title: "Night Drive".into(),
        artist: "The Satellites".into(),
        position: 2_000.0,
        duration: 15_000.0,
        playing: true,
        status: LyricStatus::Ready,
        lines: Some(vec![
            LyricLine {
                id: 1,
                time: Some(500.0),
                text: "Streetlights flicker into gold".into(),
            },
            LyricLine {
                id: 2,
                time: Some(2_500.0),
                text: "The city hums beneath the road".into(),
            },
            LyricLine {
                id: 3,
                time: Some(5_600.0),
                text: "We follow where the night winds go".into(),
            },
            LyricLine {
                id: 4,
                time: Some(9_000.0),
                text: "Until the morning starts to show".into(),
            },
        ]),
        artwork_url: None,
        sequence: 1,
        session: "demo-session".into(),
    }
}

fn format_timestamp(milliseconds: f64) -> String {
    let total_seconds = (milliseconds / 1_000.0).floor() as u64;
    format!("{:02}:{:02}", total_seconds / 60, total_seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::{demo_snapshot, format_timestamp};

    #[test]
    fn timestamps_are_formatted_as_minutes_and_seconds() {
        assert_eq!(format_timestamp(0.0), "00:00");
        assert_eq!(format_timestamp(65_900.0), "01:05");
        assert_eq!(format_timestamp(3_600_000.0), "60:00");
    }

    #[test]
    fn demo_snapshot_passes_the_production_validation_rules() {
        assert_eq!(demo_snapshot().validate(), Ok(()));
    }
}
