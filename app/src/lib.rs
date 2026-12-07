pub mod bridge;
pub mod domain;
pub mod playback;

use std::{
    env,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use bridge::BridgeService;
use domain::{LyricLine, LyricStatus, Snapshot};
use playback::PlaybackState;
use slint::{ModelRc, SharedString, Timer, TimerMode, VecModel};

slint::include_modules!();

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let preview_mode = env::args().any(|argument| argument == "--demo");
    let bridge = if preview_mode {
        None
    } else {
        Some(Arc::new(Mutex::new(BridgeService::start()?)))
    };
    let playback = match &bridge {
        Some(bridge) => {
            let service = bridge
                .lock()
                .map_err(|_| std::io::Error::other("bridge service lock is poisoned"))?;
            service.playback_state()
        }
        None => Arc::new(Mutex::new(PlaybackState::default())),
    };
    let window = AppWindow::new()?;

    if preview_mode {
        playback
            .lock()
            .map_err(|_| "playback state lock is unavailable")?
            .accept(demo_snapshot(), Instant::now(), 0.0)?;
    }

    let mut last_revision = None;
    let mut visible = true;
    let weak_window = window.as_weak();
    let timer_playback = Arc::clone(&playback);
    let timer_bridge = bridge.clone();
    let seek_playback = Arc::clone(&playback);
    let seek_bridge = bridge.clone();
    window.global::<UiActions>().on_seek_lyric(move |index| {
        if index < 0 {
            return;
        }
        let now = Instant::now();
        let target = seek_playback
            .lock()
            .ok()
            .and_then(|state| state.seek_target_at_index(index as usize, now));
        let Some((track_id, position)) = target else {
            return;
        };
        if let Some(bridge) = &seek_bridge {
            let queued = bridge
                .lock()
                .is_ok_and(|service| service.enqueue_seek(&track_id, position));
            if !queued {
                eprintln!("SpotiPop could not queue the lyric seek command.");
            }
        }
    });
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(200), move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };

        let toggle_requested = timer_bridge
            .as_ref()
            .is_some_and(|bridge| bridge.lock().is_ok_and(|service| service.try_toggle()));
        if toggle_requested {
            visible = !visible;
            let platform_window = window.window();
            let result = if visible {
                platform_window.show()
            } else {
                platform_window.hide()
            };
            if let Err(error) = result {
                eprintln!("Could not toggle the SpotiPop window: {error}");
            }
        }

        let now = Instant::now();
        let Ok(mut state) = timer_playback.lock() else {
            return;
        };
        state.tick(now, 0.0);
        let revision = UiRevision {
            connected: state.connection_status(now) == "connected",
            sequence: state.sequence(),
            active_line_id: state.active_line_id(),
            recenter_generation: state.recenter_generation(),
            message: state.message(now),
        };
        if last_revision != Some(revision) {
            update_window(&window, &state, now, preview_mode);
            last_revision = Some(revision);
        }
    });

    window.run()?;
    drop(timer);
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct UiRevision {
    connected: bool,
    sequence: Option<u64>,
    active_line_id: Option<u32>,
    recenter_generation: u64,
    message: &'static str,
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
    view.set_recenter_generation(playback.recenter_generation() as i32);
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
