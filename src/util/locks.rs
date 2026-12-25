//! Cross-process display allocation.
//!
//! Xvfb owns `/tmp/.X<n>.lock`, so the daemon uses its own lock namespace
//! (`/tmp/win-agent-sandbox/X<n>.lock`) to serialise display allocation between
//! competing daemon processes. Locks are advisory, stale-lock aware and released
//! by a [`DisplayLock`] RAII guard.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

const LOCK_DIR: &str = "/tmp/win-agent-sandbox";

/// RAII guard for one display number.
pub struct DisplayLock {
    display: u32,
    path: PathBuf,
    _file: File,
}

impl DisplayLock {
    /// Try to acquire the lock for `display`, reclaiming it if the previous
    /// owner is gone.
    pub fn acquire(display: u32) -> Result<Self> {
        fs::create_dir_all(LOCK_DIR)?;
        let path = PathBuf::from(format!("{LOCK_DIR}/X{display}.lock"));

        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let _ = writeln!(file, "{}", std::process::id());
                    let _ = file.sync_all();
                    return Ok(Self {
                        display,
                        path,
                        _file: file,
                    });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if Self::is_stale(&path) {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    return Err(Error::display(format!(
                        "display :{display} is already allocated by another process"
                    )));
                }
                Err(err) => return Err(Error::Io(err)),
            }
        }
    }

    fn is_stale(path: &Path) -> bool {
        let content = match fs::read_to_string(path) {
            Ok(content) => content,
            Err(_) => return true,
        };
        let pid: i32 = content.trim().parse().unwrap_or(-1);
        if pid <= 0 {
            return true;
        }
        !Path::new(&format!("/proc/{pid}")).exists()
    }

    pub fn display(&self) -> u32 {
        self.display
    }
}

impl Drop for DisplayLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Allocate the first free display in `[base, base + count)`.
pub fn allocate_display(base: u32, count: u32) -> Result<(u32, DisplayLock)> {
    for display in base..base.saturating_add(count) {
        if Path::new(&format!("/tmp/.X11-unix/X{display}")).exists() {
            continue;
        }
        match DisplayLock::acquire(display) {
            Ok(lock) => return Ok((display, lock)),
            Err(_) => continue,
        }
    }
    Err(Error::display(
        "no free X11 display available in the configured range",
    ))
}
