//! Copy-on-Write Wine prefixes and supervised `wine` processes.

use std::io::BufRead;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;

use crate::error::{Error, Result};
use crate::sandbox::display::{kill_process_group, set_pdeathsig};

/// Locate a Wine binary across the common distribution layouts.
fn find_binary(env_key: &str, names: &[&str]) -> String {
    if let Ok(explicit) = std::env::var(env_key) {
        if !explicit.is_empty() {
            return explicit;
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for name in names {
            for dir in std::env::split_paths(&paths) {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return candidate.to_string_lossy().into_owned();
                }
            }
        }
    }
    names[0].to_string()
}

/// A per-session `WINEPREFIX` cloned from the golden prefix.
pub struct WinePrefix {
    path: PathBuf,
}

impl WinePrefix {
    /// Clone `base` into `session_root/<id>` using `cp --reflink=auto -a`.
    ///
    /// On Btrfs/XFS/ZFS this is a metadata-only operation, so a session boots in
    /// well under 500 ms. On filesystems without reflink support `cp -a` still
    /// works, just more slowly.
    pub fn clone_from(base: &Path, session_root: &Path, id: &str) -> Result<Self> {
        if !base.exists() {
            return Err(Error::wine(format!(
                "golden Wine prefix {} does not exist; run scripts/build-wine-base.sh first",
                base.display()
            )));
        }
        std::fs::create_dir_all(session_root)?;
        let dest = session_root.join(id);
        if dest.exists() {
            let _ = std::fs::remove_dir_all(&dest);
        }

        let status = Command::new("cp")
            .arg("--reflink=auto")
            .arg("-a")
            .arg(base)
            .arg(&dest)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .status()
            .map_err(|err| Error::wine(format!("failed to run cp: {err}")))?;

        if !status.success() {
            let _ = std::fs::remove_dir_all(&dest);
            return Err(Error::wine(format!(
                "copying {base:?} to {dest:?} failed with status {status}"
            )));
        }

        tracing::debug!(prefix = %dest.display(), "cloned Wine prefix");
        Ok(Self { path: dest })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for WinePrefix {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// A supervised `wine` process bound to one prefix and display.
pub struct WineProcess {
    child: Option<Child>,
    prefix: PathBuf,
    display: u32,
}

impl WineProcess {
    pub fn launch(
        exe: &Path,
        args: &[String],
        prefix: &Path,
        display: u32,
        cwd: Option<&Path>,
        envs: &[(String, String)],
    ) -> Result<Self> {
        let wine = find_binary(
            "WIN_AGENT_WINE_BIN",
            &["wine", "wine64", "/usr/bin/wine", "/usr/bin/wine64", "/usr/lib/wine/wine64"],
        );

        let mut cmd = Command::new(&wine);
        cmd.arg(exe).args(args);
        cmd.env("WINEPREFIX", prefix)
            .env("DISPLAY", format!(":{display}"))
            .env("WINEDEBUG", "-all")
            // Never pop the Mono/Gecko installer in front of an agent.
            .env("WINEDLLOVERRIDES", "mscoree,mshtml=")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        for (key, value) in envs {
            cmd.env(key, value);
        }
        if let Some(cwd) = cwd {
            cmd.current_dir(cwd);
        }

        cmd.process_group(0);
        set_pdeathsig(&mut cmd);

        let mut child = cmd
            .spawn()
            .map_err(|err| Error::wine(format!("failed to spawn {wine}: {err}")))?;

        // Drain Wine's stderr so a chatty process can never block on a full
        // pipe, and surface the lines in the daemon log.
        if let Some(stderr) = child.stderr.take() {
            thread::spawn(move || {
                let reader = std::io::BufReader::new(stderr);
                for line in reader.lines() {
                    match line {
                        Ok(line) => tracing::debug!("[wine] {line}"),
                        Err(_) => break,
                    }
                }
            });
        }

        tracing::info!(exe = %exe.display(), pid = child.id(), display, "wine process started");
        Ok(Self {
            child: Some(child),
            prefix: prefix.to_path_buf(),
            display,
        })
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    pub fn is_running(&mut self) -> bool {
        match self.child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(Some(_)) => false,
                _ => true,
            },
            None => false,
        }
    }
}

impl Drop for WineProcess {
    fn drop(&mut self) {
        // Best effort: ask wineserver to terminate its clients. The handle is
        // intentionally dropped (not awaited) so a stuck client cannot block
        // daemon shutdown; the SIGKILL below is the hard guarantee.
        let wineserver = find_binary(
            "WIN_AGENT_WINE_SERVER",
            &["wineserver", "/usr/bin/wineserver", "/usr/lib/wine/wineserver"],
        );
        let _ = Command::new(wineserver)
            .env("WINEPREFIX", &self.prefix)
            .env("DISPLAY", format!(":{}", self.display))
            .arg("-k")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        if let Some(mut child) = self.child.take() {
            kill_process_group(&mut child);
        }
    }
}
