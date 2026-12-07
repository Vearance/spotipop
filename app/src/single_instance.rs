use std::{
    env, fs,
    fs::{File, OpenOptions},
    io,
    path::Path,
};

pub struct SingleInstanceGuard {
    _lock_file: File,
}

impl SingleInstanceGuard {
    pub fn acquire() -> io::Result<Option<Self>> {
        let app_data = env::var_os("APPDATA")
            .map(std::path::PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "APPDATA is unavailable"))?;
        let directory = app_data.join("SpotiPop");
        fs::create_dir_all(&directory)?;
        Self::acquire_at(&directory.join("instance.lock"))
    }

    fn acquire_at(path: &Path) -> io::Result<Option<Self>> {
        let lock_file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        match lock_file.try_lock() {
            Ok(()) => Ok(Some(Self {
                _lock_file: lock_file,
            })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(error)) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{env, fs};

    use uuid::Uuid;

    use super::SingleInstanceGuard;

    #[test]
    fn lock_is_exclusive_and_released_when_guard_drops() {
        let directory = env::temp_dir().join(format!("spotipop-instance-{}", Uuid::new_v4()));
        fs::create_dir_all(&directory).expect("test directory is created");
        let path = directory.join("instance.lock");

        let first = SingleInstanceGuard::acquire_at(&path)
            .expect("first lock operation succeeds")
            .expect("first process acquires the lock");
        assert!(
            SingleInstanceGuard::acquire_at(&path)
                .expect("second lock operation succeeds")
                .is_none()
        );

        drop(first);
        assert!(
            SingleInstanceGuard::acquire_at(&path)
                .expect("lock operation succeeds after release")
                .is_some()
        );
        fs::remove_dir_all(directory).expect("test directory is removed");
    }
}
