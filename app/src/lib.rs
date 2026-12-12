pub mod bridge;
pub mod diagnostics;
pub mod domain;
pub mod playback;
pub mod single_instance;
mod window_geometry;

use std::{
    cell::{Cell, RefCell},
    env,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use bridge::{BridgeService, WindowAction};
use domain::{LyricLine, LyricStatus, Snapshot};
use playback::PlaybackState;
use single_instance::SingleInstanceGuard;
use slint::winit_030::{WinitWindowAccessor, winit};
use slint::{ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel};
use window_geometry::WindowGeometryPersistence;

slint::include_modules!();

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    diagnostics::initialize();
    let preview_mode = env::args().any(|argument| argument == "--demo");
    let instance_guard = if preview_mode {
        None
    } else {
        match SingleInstanceGuard::acquire()? {
            Some(guard) => Some(guard),
            None => {
                BridgeService::activate_existing_instance()?;
                return Ok(());
            }
        }
    };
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
    let (tray_icon_image, window_icon) = spotipop_icon()?;
    let geometry_persistence = if preview_mode {
        None
    } else {
        let persistence = WindowGeometryPersistence::load();
        persistence.apply(window.window());
        Some(Rc::new(RefCell::new(persistence)))
    };
    let visible = Rc::new(Cell::new(true));
    let tray = if preview_mode {
        None
    } else {
        Some(TrayIcon::new()?)
    };

    if let Some(tray) = &tray {
        tray.set_tray_image(tray_icon_image);

        let weak_window = window.as_weak();
        let show_visible = Rc::clone(&visible);
        tray.on_show_requested(move || {
            if let Some(window) = weak_window.upgrade()
                && set_window_visibility(&window, true)
            {
                show_visible.set(true);
            }
        });

        let weak_window = window.as_weak();
        let hide_visible = Rc::clone(&visible);
        tray.on_hide_requested(move || {
            if let Some(window) = weak_window.upgrade()
                && set_window_visibility(&window, false)
            {
                hide_visible.set(false);
            }
        });

        tray.on_quit_requested(|| {
            if let Err(error) = slint::quit_event_loop() {
                diagnostics::report(format!("Could not stop the SpotiPop event loop: {error}"));
            }
        });
    }

    if preview_mode {
        playback
            .lock()
            .map_err(|_| "playback state lock is unavailable")?
            .accept(demo_snapshot(), Instant::now(), 0.0)?;
    }

    let mut last_revision = None;
    let weak_window = window.as_weak();
    let timer_visible = Rc::clone(&visible);
    let timer_playback = Arc::clone(&playback);
    let timer_bridge = bridge.clone();
    let timer_geometry_persistence = geometry_persistence.clone();
    let mut native_window_configured = false;
    let mut last_geometry_save = Instant::now();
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
                diagnostics::report("SpotiPop could not queue the lyric seek command.");
            }
        }
    });
    window.global::<UiActions>().on_drag_window({
        let weak_window = window.as_weak();
        move || {
            if let Some(window) = weak_window.upgrade() {
                window.window().with_winit_window(|native_window| {
                    if let Err(error) = native_window.drag_window() {
                        diagnostics::report(format!("Could not move borderless window: {error}"));
                    }
                });
            }
        }
    });
    window.global::<UiActions>().on_resize_window({
        let weak_window = window.as_weak();
        move || {
            if let Some(window) = weak_window.upgrade() {
                window.window().with_winit_window(|native_window| {
                    if let Err(error) =
                        native_window.drag_resize_window(winit::window::ResizeDirection::SouthEast)
                    {
                        diagnostics::report(format!("Could not resize borderless window: {error}"));
                    }
                });
            }
        }
    });
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(200), move || {
        let Some(window) = weak_window.upgrade() else {
            return;
        };

        if !native_window_configured {
            native_window_configured = configure_window(&window, window_icon.clone());
        }

        let window_action = timer_bridge.as_ref().and_then(|bridge| {
            bridge
                .lock()
                .ok()
                .and_then(|service| service.try_window_action())
        });
        match window_action {
            Some(WindowAction::Toggle) => {
                let next_visibility = !timer_visible.get();
                if set_window_visibility(&window, next_visibility) {
                    timer_visible.set(next_visibility);
                }
            }
            Some(WindowAction::Activate) if set_window_visibility(&window, true) => {
                timer_visible.set(true);
            }
            Some(WindowAction::Activate) => {}
            None => {}
        }

        let now = Instant::now();
        if now.duration_since(last_geometry_save) >= Duration::from_secs(1) {
            if let Some(persistence) = &timer_geometry_persistence
                && let Ok(mut persistence) = persistence.try_borrow_mut()
            {
                persistence.save_if_changed(window.window());
            }
            last_geometry_save = now;
        }
        let Ok(mut state) = timer_playback.lock() else {
            return;
        };
        state.tick(now, 0.0);
        let revision = UiRevision {
            connected: state.connection_status(now) == "connected",
            sequence: state.sequence(),
            active_line_id: state.active_line_id(),
            recenter_generation: state.recenter_generation(),
        };
        if last_revision != Some(revision) {
            update_window(&window, &state, now);
            last_revision = Some(revision);
        }
    });

    window.run()?;
    if let Some(persistence) = &geometry_persistence
        && let Ok(mut persistence) = persistence.try_borrow_mut()
    {
        persistence.save_if_changed(window.window());
    }
    drop(timer);
    drop(tray);
    drop(window);
    drop(playback);
    drop(bridge);
    drop(instance_guard);
    Ok(())
}

fn configure_window(window: &AppWindow, icon: winit::window::Icon) -> bool {
    let configured = window.window().with_winit_window(|native_window| {
        native_window.set_min_inner_size(Some(winit::dpi::LogicalSize::new(280.0, 160.0)));
        native_window.set_max_inner_size(Some(winit::dpi::LogicalSize::new(1_200.0, 1_200.0)));
        native_window.set_resizable(true);
        native_window.set_decorations(false);
        native_window.set_window_level(winit::window::WindowLevel::AlwaysOnTop);
        native_window.set_window_icon(Some(icon));
    });
    configured.is_some()
}

fn set_window_visibility(window: &AppWindow, visible: bool) -> bool {
    let platform_window = window.window();
    let result = if visible {
        platform_window.show()
    } else {
        platform_window.hide()
    };
    if let Err(error) = result {
        diagnostics::report(format!(
            "Could not change SpotiPop window visibility: {error}"
        ));
        false
    } else {
        true
    }
}

fn spotipop_icon() -> Result<(slint::Image, winit::window::Icon), Box<dyn std::error::Error>> {
    const TRAY_SIZE: u32 = 32;
    let icon = image::load_from_memory_with_format(
        include_bytes!("../resources/spotipop.png"),
        image::ImageFormat::Png,
    )?
    .to_rgba8();
    let pixels = image::imageops::resize(
        &icon,
        TRAY_SIZE,
        TRAY_SIZE,
        image::imageops::FilterType::Lanczos3,
    );
    let tray_icon =
        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(pixels.as_raw(), TRAY_SIZE, TRAY_SIZE);
    let window_icon = winit::window::Icon::from_rgba(pixels.into_raw(), TRAY_SIZE, TRAY_SIZE)?;
    Ok((slint::Image::from_rgba8(tray_icon), window_icon))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct UiRevision {
    connected: bool,
    sequence: Option<u64>,
    active_line_id: Option<u32>,
    recenter_generation: u64,
}

pub fn update_window(window: &AppWindow, playback: &PlaybackState, now: Instant) {
    let view = window.global::<PlaybackData>();
    let connected = playback.connection_status(now) == "connected";
    let rows = playback
        .lines()
        .iter()
        .map(|line| LyricRow {
            text: SharedString::from(line.text.as_str()),

            is_active: playback.active_line_id() == Some(line.id),
            is_timed: line.time.is_some(),
        })
        .collect::<Vec<_>>();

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

#[cfg(test)]
mod tests {
    use super::demo_snapshot;

    #[test]
    fn demo_snapshot_passes_the_production_validation_rules() {
        assert_eq!(demo_snapshot().validate(), Ok(()));
    }
}
