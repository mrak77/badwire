use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// Write a file through a unique temporary file in the same directory and
/// atomically rename it into place. The temporary file is removed on error.
pub fn atomic_write(path: &Path, data: &[u8]) -> io::Result<()> {
    let parent = parent_dir(path);
    fs::create_dir_all(parent)?;
    let mut temporary = NamedTempFile::new_in(parent)?;
    temporary.write_all(data)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

/// Preserve a file under a unique backup name without overwriting an earlier
/// backup. The original file remains in place until the caller replaces it.
pub fn backup_file(path: &Path) -> io::Result<PathBuf> {
    let parent = parent_dir(path);
    fs::create_dir_all(parent)?;
    let mut backup = tempfile::Builder::new()
        .prefix(".badwire-backup-")
        .suffix(".bak")
        .tempfile_in(parent)?;
    let mut source = fs::File::open(path)?;
    io::copy(&mut source, &mut backup)?;
    backup.as_file().sync_all()?;
    backup.into_temp_path().keep().map_err(|error| error.error)
}

/// Holds an exclusive, non-blocking flock for the lifetime of the process.
/// Closing the file releases the lock, including after a crash.
pub struct InstanceLock {
    _file: fs::File,
}

pub fn acquire_instance_lock() -> io::Result<InstanceLock> {
    let mut path = dirs::config_dir().ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "config directory is unavailable")
    })?;
    path.push("badwire");
    path.push("instance.lock");
    let parent = parent_dir(&path);
    fs::create_dir_all(parent)?;

    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&path)?;

    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
    }

    Ok(InstanceLock { _file: file })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_file_and_backup_is_preserved() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("state.json");
        atomic_write(&path, b"old").unwrap();
        let backup = backup_file(&path).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), b"old");
        atomic_write(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(fs::read(&backup).unwrap(), b"old");
    }
}
