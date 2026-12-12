use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_LOG_BYTES: u64 = 512 * 1024;
static LOG_FILE: OnceLock<Mutex<File>> = OnceLock::new();

pub fn initialize() {
    let Some(app_data) = env::var_os("APPDATA").map(PathBuf::from) else {
        eprintln!("SpotiPop could not locate the user data directory; file logging is disabled.");
        return;
    };
    let directory = app_data.join("SpotiPop");
    if let Err(error) = fs::create_dir_all(&directory) {
        eprintln!("SpotiPop could not create its diagnostic log directory: {error}");
        return;
    }
    let path = directory.join("spotipop.log");
    if let Err(error) = rotate_if_needed(&path) {
        eprintln!("SpotiPop could not rotate its diagnostic log: {error}");
    }
    match OpenOptions::new().create(true).append(true).open(&path) {
        Ok(file) => {
            let _ = LOG_FILE.set(Mutex::new(file));
            report("SpotiPop started.");
        }
        Err(error) => eprintln!("SpotiPop could not open its diagnostic log: {error}"),
    }
}

pub fn report(message: impl std::fmt::Display) {
    let message = message.to_string().replace(['\r', '\n'], " ");
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let Some(logger) = LOG_FILE.get() else {
        eprintln!("{message}");
        return;
    };
    match logger.lock() {
        Ok(mut file) => {
            if let Err(error) = writeln!(file, "{timestamp} {message}").and_then(|()| file.flush())
            {
                eprintln!("SpotiPop could not write its diagnostic log: {error}");
            }
        }
        Err(_) => eprintln!("SpotiPop diagnostic logger is unavailable: {message}"),
    }
}

fn rotate_if_needed(path: &PathBuf) -> io::Result<()> {
    let Ok(metadata) = fs::metadata(path) else {
        return Ok(());
    };
    if metadata.len() < MAX_LOG_BYTES {
        return Ok(());
    }

    let previous = path.with_extension("log.1");
    if previous.exists() {
        fs::remove_file(&previous)?;
    }
    fs::rename(path, previous)
}

#[cfg(test)]
mod tests {
    use super::{MAX_LOG_BYTES, rotate_if_needed};
    use std::{fs, time::SystemTime};

    #[test]
    fn oversized_log_is_rotated_without_losing_its_contents() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("spotipop-log-test-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("spotipop.log");
        let contents = vec![b'x'; MAX_LOG_BYTES as usize + 1];
        fs::write(&path, &contents).unwrap();

        rotate_if_needed(&path).unwrap();

        assert!(!path.exists());
        assert_eq!(
            fs::read(directory.join("spotipop.log.1")).unwrap(),
            contents
        );
        fs::remove_dir_all(directory).unwrap();
    }
}
