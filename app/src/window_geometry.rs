use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::PathBuf,
};

use serde::{Deserialize, Serialize};
use slint::{PhysicalPosition, PhysicalSize, Window};

const SETTINGS_VERSION: u32 = 1;
const MIN_WIDTH: u32 = 280;
const MAX_WIDTH: u32 = 2_000;
const MIN_HEIGHT: u32 = 240;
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

    fn apply(self, window: &Window) {
        window.set_size(PhysicalSize::new(self.width, self.height));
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
}

impl WindowGeometryPersistence {
    pub(super) fn load() -> Self {
        let path = env::var_os("APPDATA")
            .map(PathBuf::from)
            .map(|directory| directory.join("SpotiPop").join("window-geometry.json"));
        let mut persistence = Self {
            path,
            last_saved: None,
        };

        let Some(path) = &persistence.path else {
            eprintln!(
                "SpotiPop could not locate the Windows user data directory; window geometry will not persist."
            );
            return persistence;
        };
        match fs::read(path) {
            Ok(bytes) => match serde_json::from_slice::<GeometryFile>(&bytes) {
                Ok(file) if file.version == SETTINGS_VERSION => {
                    persistence.last_saved = file.window.validate();
                    if persistence.last_saved.is_none() {
                        eprintln!("SpotiPop ignored invalid saved window geometry.");
                    }
                }
                Ok(_) => eprintln!(
                    "SpotiPop ignored window geometry from an unsupported settings version."
                ),
                Err(error) => eprintln!("SpotiPop could not read saved window geometry: {error}"),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => eprintln!("SpotiPop could not read saved window geometry: {error}"),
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
        if geometry.validate().is_none() || self.last_saved == Some(geometry) {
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
            eprintln!("SpotiPop could not save window geometry: {error}");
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

    let temporary_path = path.with_extension(format!("{}.tmp", std::process::id()));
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
        SETTINGS_VERSION, WindowGeometry, write_atomically,
    };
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
