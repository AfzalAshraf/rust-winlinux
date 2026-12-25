//! Xvfb + window manager lifecycle with zero-leak cleanup.
//!
//! Every child is placed in its own process group and gets
//! `PR_SET_PDEATHSIG(SIGKILL)`, so it dies with the daemon even if the daemon is
//! `SIGKILL`ed. The [`DisplayGuard`] RAII destructor additionally `SIGKILL`s the
//! whole process group, which covers `wineserver` helpers that re-parent.

use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nix::sys::signal::{kill, Signal};
use nix::unistd::Pid;

use crate::config::Resolution;
use crate::error::{Error, Result};
use crate::util::locks::DisplayLock;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
const WM_SETTLE: Duration = Duration::from_millis(250);

/// Owns one virtual display and its window manager.
pub struct DisplayGuard {
    display: u32,
    xvfb: Option<Child>,
    wm: Option<Child>,
    // Held for the lifetime of the display; the underscore only suppresses the
    // "never read" lint, the field is still dropped (releasing the lock).
    _lock: DisplayLock,
    log_dir: PathBuf,
}

impl DisplayGuard {
    /// Start `Xvfb :display` and the configured window manager.
    ///
    /// `lock` must already be held for `display` (see
    /// [`crate::util::locks::allocate_display`]); taking it here keeps display
    /// allocation and Xvfb startup atomic across processes.
    pub fn start(
        display: u32,
        lock: DisplayLock,
        resolution: Resolution,
        window_manager: &str,
    ) -> Result<Self> {
        let log_dir = PathBuf::from(format!("/tmp/win-agent-sandbox/display-{display}"));
        std::fs::create_dir_all(&log_dir)?;

        let xvfb_log = std::fs::File::create(log_dir.join("xvfb.log"))?;
        let mut cmd = Command::new("Xvfb");
        cmd.arg(format!(":{display}"))
            .arg("-screen")
            .arg("0")
            .arg(resolution.x_geometry())
            .arg("-nolisten")
            .arg("tcp")
            .arg("-noreset")
            .arg("-ac")
            .arg("+extension")
            .arg("GLX")
            .arg("+extension")
            .arg("RANDR")
            .arg("+extension")
            .arg("RENDER")
            .arg("-verbose")
            .arg("0")
            .stdin(Stdio::null())
            .stdout(Stdio::from(xvfb_log.try_clone()?))
            .stderr(Stdio::from(xvfb_log));
        cmd.process_group(0);
        set_pdeathsig(&mut cmd);

        let xvfb = cmd
            .spawn()
            .map_err(|err| Error::display(format!("failed to spawn Xvfb: {err}")))?;

        let mut guard = Self {
            display,
            xvfb: Some(xvfb),
            wm: None,
            _lock: lock,
            log_dir,
        };

        guard.wait_until_ready(STARTUP_TIMEOUT)?;

        if !window_manager.is_empty() {
            guard.spawn_window_manager(window_manager)?;
        }

        tracing::info!(display = display, resolution = %resolution.x_geometry(), "virtual display ready");
        Ok(guard)
    }

    pub fn display(&self) -> u32 {
        self.display
    }

    pub fn display_name(&self) -> String {
        format!(":{}", self.display)
    }

    fn wait_until_ready(&mut self, timeout: Duration) -> Result<()> {
        let socket = PathBuf::from(format!("/tmp/.X11-unix/X{}", self.display));
        let started = Instant::now();

        loop {
            if socket.exists() {
                if let Ok((conn, _)) = x11rb::connect(Some(&self.display_name())) {
                    drop(conn);
                    return Ok(());
                }
            }

            if let Some(child) = self.xvfb.as_mut() {
                if let Ok(Some(status)) = child.try_wait() {
                    return Err(Error::display(format!(
                        "Xvfb exited during startup with status {status}"
                    )));
                }
            }

            if started.elapsed() >= timeout {
                return Err(Error::timeout(timeout));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn spawn_window_manager(&mut self, window_manager: &str) -> Result<()> {
        let wm_log = std::fs::File::create(self.log_dir.join("wm.log"))?;
        let mut cmd = Command::new(window_manager);
        cmd.env("DISPLAY", self.display_name())
            .stdin(Stdio::null())
            .stdout(Stdio::from(wm_log.try_clone()?))
            .stderr(Stdio::from(wm_log));
        cmd.process_group(0);
        set_pdeathsig(&mut cmd);

        let child = cmd.spawn().map_err(|err| {
            Error::display(format!("failed to spawn window manager {window_manager}: {err}"))
        })?;
        self.wm = Some(child);
        std::thread::sleep(WM_SETTLE);
        Ok(())
    }
}

impl Drop for DisplayGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.wm.take() {
            kill_process_group(&mut child);
        }
        if let Some(mut child) = self.xvfb.take() {
            kill_process_group(&mut child);
        }
    }
}

/// `PR_SET_PDEATHSIG(SIGKILL)` plus a same-process-group launch.
pub(crate) fn set_pdeathsig(cmd: &mut Command) {
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            if libc::getppid() == 1 {
                // The parent died before we exec'd; do not outlive it.
                libc::_exit(127);
            }
            Ok(())
        });
    }
}

pub(crate) fn kill_process_group(child: &mut Child) {
    let pid = child.id() as i32;
    let _ = kill(Pid::from_raw(-pid), Signal::SIGKILL);
    let _ = kill(Pid::from_raw(pid), Signal::SIGKILL);
    let _ = child.wait();
}
