use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
};

use serde::{Deserialize, Serialize};
use slint::winit_030::{WinitWindowAccessor, winit};
use slint::{PhysicalPosition, PhysicalSize, Window};
use uuid::Uuid;

const SETTINGS_VERSION: u32 = 1;
const MIN_WIDTH: u32 = 280;
const MAX_WIDTH: u32 = 2_000;
const MIN_HEIGHT: u32 = 160;
const MAX_HEIGHT: u32 = 1_600;
const MIN_POSITION: i32 = -32_768;
const MAX_POSITION: i32 = 32_768;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct WindowGeometry {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

impl WindowGeometry {
    fn from_window(window: &Window) -> Self {
        let position = window.position();
        let size = window.size();
        Self {
            x: position.x,
            y: position.y,
            width: size.width,
            height: size.height,
        }
    }

    fn validate(self) -> Option<Self> {
        (self.width >= MIN_WIDTH
            && self.width <= MAX_WIDTH
            && self.height >= MIN_HEIGHT
            && self.height <= MAX_HEIGHT
            && (MIN_POSITION..=MAX_POSITION).contains(&self.x)
            && (MIN_POSITION..=MAX_POSITION).contains(&self.y))
        .then_some(self)
    }

    fn overlaps_monitor(
        self,
        position: winit::dpi::PhysicalPosition<i32>,
        size: winit::dpi::PhysicalSize<u32>,
    ) -> bool {
        const MIN_VISIBLE_WIDTH: i64 = 80;
        const MIN_VISIBLE_HEIGHT: i64 = 40;

        let left = i64::from(self.x).max(i64::from(position.x));
        let top = i64::from(self.y).max(i64::from(position.y));
        let right = (i64::from(self.x) + i64::from(self.width))
            .min(i64::from(position.x) + i64::from(size.width));
        let bottom = (i64::from(self.y) + i64::from(self.height))
            .min(i64::from(position.y) + i64::from(size.height));
        right - left >= MIN_VISIBLE_WIDTH && bottom - top >= MIN_VISIBLE_HEIGHT
    }

    fn apply(self, window: &Window) {
        window.set_size(PhysicalSize::new(self.width, self.height));
        let has_visible_position = window.with_winit_window(|native_window| {
            native_window
                .available_monitors()
                .any(|monitor| self.overlaps_monitor(monitor.position(), monitor.size()))
        });
        if has_visible_position == Some(false) {
            crate::diagnostics::report(
                "SpotiPop did not restore a window position outside the current monitors.",
            );
            return;
        }
        window.set_position(PhysicalPosition::new(self.x, self.y));
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct GeometryFile {
    version: u32,
    window: WindowGeometry,
}

pub(super) struct WindowGeometryPersistence {
    path: Option<PathBuf>,
    last_saved: Option<WindowGeometry>,
    can_write: bool,
}

impl WindowGeometryPersistence {
    pub(super) fn load() -> Self {
        let path = env::var_os("APPDATA")
            .map(PathBuf::from)
            .map(|directory| directory.join("SpotiPop").join("window-geometry.json"));
        let mut persistence = Self {
            path,
            last_saved: None,
            can_write: true,
        };

        let Some(path) = &persistence.path else {
            crate::diagnostics::report(
                "SpotiPop could not locate the Windows user data directory; window geometry will not persist.",
            );
            return persistence;
        };
        let mut rejected_settings = false;
        match fs::read(path) {
            Ok(bytes) => match serde_json::from_slice::<GeometryFile>(&bytes) {
                Ok(file) if file.version == SETTINGS_VERSION => {
                    persistence.last_saved = file.window.validate();
                    if persistence.last_saved.is_none() {
                        crate::diagnostics::report(
                            "SpotiPop ignored invalid saved window geometry.",
                        );
                        rejected_settings = true;
                    }
                }
                Ok(_) => {
                    crate::diagnostics::report(
                        "SpotiPop ignored window geometry from an unsupported settings version.",
                    );
                    rejected_settings = true;
                }
                Err(error) => {
                    crate::diagnostics::report(format!(
                        "SpotiPop could not parse saved window geometry: {error}"
                    ));
                    rejected_settings = true;
                }
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                crate::diagnostics::report(format!(
                    "SpotiPop could not read saved window geometry: {error}"
                ));
                persistence.can_write = false;
            }
        }
        if rejected_settings {
            match preserve_rejected_file(path) {
                Ok(backup_path) => crate::diagnostics::report(format!(
                    "SpotiPop preserved rejected window geometry at {}.",
                    backup_path.display()
                )),
                Err(error) => {
                    crate::diagnostics::report(format!(
                        "SpotiPop could not preserve rejected window geometry: {error}"
                    ));
                    persistence.can_write = false;
                }
            }
        }
        persistence
    }

    pub(super) fn apply(&self, window: &Window) {
        if let Some(geometry) = self.last_saved {
            geometry.apply(window);
        }
    }

    pub(super) fn save_if_changed(&mut self, window: &Window) {
        let geometry = WindowGeometry::from_window(window);
        if !self.can_write || geometry.validate().is_none() || self.last_saved == Some(geometry) {
            return;
        }
        let Some(path) = &self.path else {
            return;
        };
        if let Err(error) = write_atomically(
            path,
            &GeometryFile {
                version: SETTINGS_VERSION,
                window: geometry,
            },
        ) {
            crate::diagnostics::report(format!("SpotiPop could not save window geometry: {error}"));
            return;
        }
        self.last_saved = Some(geometry);
    }
}

fn write_atomically(path: &PathBuf, settings: &GeometryFile) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "settings path has no parent")
    })?;
    fs::create_dir_all(parent)?;

    let temporary_path = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary_path)?;
        serde_json::to_writer(&mut file, settings).map_err(io::Error::other)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        replace_file(&temporary_path, path)?;
        sync_parent_directory(parent)?;
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&temporary_path);
    }
    result
}

fn preserve_rejected_file(path: &PathBuf) -> io::Result<PathBuf> {
    for _ in 0..3 {
        let backup_path = path.with_extension(format!("invalid-{}", Uuid::new_v4()));
        let mut source = File::open(path)?;
        let mut backup = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&backup_path)
        {
            Ok(backup) => backup,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        if let Err(error) = io::copy(&mut source, &mut backup).and_then(|_| backup.sync_all()) {
            let _ = fs::remove_file(&backup_path);
            return Err(error);
        }
        return Ok(backup_path);
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a unique recovery filename",
    ))
}

fn replace_file(source: &PathBuf, destination: &PathBuf) -> io::Result<()> {
    fs::rename(source, destination)
}

#[cfg(unix)]
fn sync_parent_directory(parent: &std::path::Path) -> io::Result<()> {
    fs::File::open(parent)?.sync_all()
}

#[cfg(not(unix))]
fn sync_parent_directory(_parent: &std::path::Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        GeometryFile, MAX_HEIGHT, MAX_POSITION, MAX_WIDTH, MIN_HEIGHT, MIN_POSITION, MIN_WIDTH,
        SETTINGS_VERSION, WindowGeometry, preserve_rejected_file, write_atomically,
    };
    use slint::winit_030::winit;
    use std::{fs, time::SystemTime};

    fn valid_geometry() -> WindowGeometry {
        WindowGeometry {
            x: -200,
            y: 100,
            width: 420,
            height: 430,
        }
    }

    #[test]
    fn valid_window_geometry_is_preserved() {
        assert_eq!(valid_geometry().validate(), Some(valid_geometry()));
    }

    #[test]
    fn saved_window_position_requires_a_useful_visible_area() {
        let monitor_position = winit::dpi::PhysicalPosition::new(0, 0);
        let monitor_size = winit::dpi::PhysicalSize::new(1_920, 1_080);
        assert!(valid_geometry().overlaps_monitor(monitor_position, monitor_size));
        assert!(
            WindowGeometry {
                x: -300,
                ..valid_geometry()
            }
            .overlaps_monitor(monitor_position, monitor_size)
        );
        assert!(
            !WindowGeometry {
                x: -500,
                ..valid_geometry()
            }
            .overlaps_monitor(monitor_position, winit::dpi::PhysicalSize::new(500, 500))
        );
    }

    #[test]
    fn dimensions_outside_supported_bounds_are_rejected() {
        for geometry in [
            WindowGeometry {
                width: MIN_WIDTH - 1,
                ..valid_geometry()
            },
            WindowGeometry {
                width: MAX_WIDTH + 1,
                ..valid_geometry()
            },
            WindowGeometry {
                height: MIN_HEIGHT - 1,
                ..valid_geometry()
            },
            WindowGeometry {
                height: MAX_HEIGHT + 1,
                ..valid_geometry()
            },
        ] {
            assert_eq!(geometry.validate(), None);
        }
    }

    #[test]
    fn implausible_positions_are_rejected() {
        assert_eq!(
            WindowGeometry {
                x: MIN_POSITION - 1,
                ..valid_geometry()
            }
            .validate(),
            None
        );
        assert_eq!(
            WindowGeometry {
                y: MAX_POSITION + 1,
                ..valid_geometry()
            }
            .validate(),
            None
        );
    }

    #[test]
    fn settings_round_trip_with_a_schema_version() {
        let settings = GeometryFile {
            version: SETTINGS_VERSION,
            window: valid_geometry(),
        };
        let encoded = serde_json::to_vec(&settings).unwrap();
        assert_eq!(
            serde_json::from_slice::<GeometryFile>(&encoded)
                .unwrap()
                .window,
            valid_geometry()
        );
    }

    #[test]
    fn rejected_settings_are_preserved_in_a_recovery_copy() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("spotipop-geometry-backup-test-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("window-geometry.json");
        let invalid_data = b"not valid settings";
        fs::write(&path, invalid_data).unwrap();

        let backup = preserve_rejected_file(&path).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), invalid_data);
        assert_eq!(fs::read(&path).unwrap(), invalid_data);

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn save_replaces_an_existing_file_with_valid_json() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("spotipop-geometry-test-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("window-geometry.json");
        fs::write(&path, b"old settings").unwrap();

        write_atomically(
            &path,
            &GeometryFile {
                version: SETTINGS_VERSION,
                window: valid_geometry(),
            },
        )
        .unwrap();
        let written = fs::read(&path).unwrap();
        let parsed: GeometryFile = serde_json::from_slice(&written).unwrap();
        assert_eq!(parsed.window, valid_geometry());

        fs::remove_dir_all(directory).unwrap();
    }
}
