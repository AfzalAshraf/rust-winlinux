//! Session lifecycle and the concurrency-safe session registry.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use dashmap::DashMap;
use serde::Serialize;
use uuid::Uuid;

use crate::config::{Config, Resolution};
use crate::error::{Error, Result};
use crate::sandbox::display::DisplayGuard;
use crate::sandbox::wine::{WinePrefix, WineProcess};
use crate::util::locks::{allocate_display};
use crate::x11::capture::clamp_resolution;
use crate::x11::conn::X11Handle;

/// Parameters for [`SessionManager::create`].
#[derive(Debug, Clone)]
pub struct CreateSessionRequest {
    pub exe_path: PathBuf,
    pub args: Vec<String>,
    pub resolution: Option<Resolution>,
    pub env_vars: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
}

impl CreateSessionRequest {
    pub fn new(exe_path: impl Into<PathBuf>) -> Self {
        Self {
            exe_path: exe_path.into(),
            args: Vec::new(),
            resolution: None,
            env_vars: Vec::new(),
            cwd: None,
        }
    }
}

/// A live sandboxed Windows application.
///
/// Field declaration order matters: `wine` drops before `display` and `prefix`,
/// so the process group is killed before the X server and prefix directory go
/// away.
pub struct Session {
    pub id: String,
    pub exe_path: PathBuf,
    pub args: Vec<String>,
    pub created_at: Instant,
    pub resolution: Resolution,
    last_activity: Mutex<Instant>,
    wine: Mutex<Option<WineProcess>>,
    pub display: DisplayGuard,
    pub prefix: WinePrefix,
    pub x11: X11Handle,
}

impl Session {
    pub fn touch(&self) {
        *self.lock_activity() = Instant::now();
    }

    pub fn idle_for(&self) -> Duration {
        self.lock_activity().elapsed()
    }

    pub fn is_running(&self) -> bool {
        self.wine
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .map(WineProcess::is_running)
            .unwrap_or(false)
    }

    pub fn display(&self) -> u32 {
        self.display.display()
    }

    pub fn summary(&self) -> SessionSummary {
        SessionSummary {
            id: self.id.clone(),
            exe_path: self.exe_path.display().to_string(),
            display: self.display.display(),
            resolution: self.resolution.x_geometry(),
            age_ms: self.created_at.elapsed().as_millis() as u64,
            idle_ms: self.idle_for().as_millis() as u64,
            running: self.is_running(),
        }
    }

    pub(crate) fn lock_activity(&self) -> MutexGuard<'_, Instant> {
        self.last_activity
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Serializable session metadata.
#[derive(Debug, Clone, Serialize)]
pub struct SessionSummary {
    pub id: String,
    pub exe_path: String,
    pub display: u32,
    pub resolution: String,
    pub age_ms: u64,
    pub idle_ms: u64,
    pub running: bool,
}

/// Registry of live sessions with TTL reaping.
pub struct SessionManager {
    config: Arc<Config>,
    sessions: DashMap<String, Arc<Session>>,
}

impl SessionManager {
    pub fn new(config: Arc<Config>) -> Self {
        Self {
            config,
            sessions: DashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.sessions.get(id).map(|entry| Arc::clone(entry.value()))
    }

    pub fn list(&self) -> Vec<SessionSummary> {
        self.sessions
            .iter()
            .map(|entry| entry.value().summary())
            .collect()
    }

    /// Create a new sandbox and launch the requested `.exe`.
    pub fn create(&self, req: CreateSessionRequest) -> Result<Arc<Session>> {
        if self.sessions.len() >= self.config.max_sessions {
            return Err(Error::session(format!(
                "session limit reached ({}); destroy an idle session first",
                self.config.max_sessions
            )));
        }
        if !req.exe_path.exists() {
            return Err(Error::session(format!(
                "executable does not exist: {}",
                req.exe_path.display()
            )));
        }

        let id = Uuid::new_v4().to_string();
        let resolution = clamp_resolution(req.resolution, self.config.resolution);
        let (display, lock) = allocate_display(self.config.display_base, self.config.display_count)?;

        let prefix = WinePrefix::clone_from(&self.config.wine_base, &self.config.session_root, &id)?;
        let display_guard = DisplayGuard::start(display, lock, resolution, &self.config.window_manager)?;
        let x11 = X11Handle::connect(display)?;
        let wine = WineProcess::launch(
            &req.exe_path,
            &req.args,
            prefix.path(),
            display,
            req.cwd.as_deref(),
            &req.env_vars,
        )?;

        let session = Arc::new(Session {
            id: id.clone(),
            exe_path: req.exe_path,
            args: req.args,
            created_at: Instant::now(),
            resolution,
            last_activity: Mutex::new(Instant::now()),
            wine: Mutex::new(Some(wine)),
            display: display_guard,
            prefix,
            x11,
        });

        self.sessions.insert(id.clone(), Arc::clone(&session));
        tracing::info!(session_id = %id, display, resolution = %resolution.x_geometry(), "session created");
        Ok(session)
    }

    /// Destroy a session. Returns `false` when the id was unknown.
    pub fn destroy(&self, id: &str) -> bool {
        let removed = self.sessions.remove(id);
        if removed.is_some() {
            tracing::info!(session_id = %id, "session destroyed");
            true
        } else {
            false
        }
    }

    /// Destroy every session (used on shutdown).
    pub fn shutdown(&self) {
        let ids: Vec<String> = self.sessions.iter().map(|entry| entry.key().clone()).collect();
        for id in ids {
            self.sessions.remove(&id);
        }
    }

    /// Spawn the background task that reaps idle sessions.
    pub fn spawn_reaper(self: &Arc<Self>) {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(this.config.reap_interval());
            ticker.tick().await; // consume the immediate first tick
            loop {
                ticker.tick().await;
                this.reap_once();
            }
        });
    }

    fn reap_once(&self) {
        let ttl = self.config.session_ttl();
        let now = Instant::now();
        let expired: Vec<String> = self
            .sessions
            .iter()
            .filter(|entry| {
                let last = *entry.value().lock_activity();
                now.duration_since(last) > ttl
            })
            .map(|entry| entry.key().clone())
            .collect();

        for id in expired {
            tracing::info!(session_id = %id, "reaping idle session");
            self.sessions.remove(&id);
        }
    }
}
