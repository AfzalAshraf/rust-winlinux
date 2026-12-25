//! Daemon configuration: TOML file plus environment overrides.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Fixed resolution of a session's virtual display.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
    pub depth: u8,
}

impl Default for Resolution {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            depth: 24,
        }
    }
}

impl Resolution {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            depth: 24,
        }
    }

    /// X11 `-screen` geometry, e.g. `1280x720x24`.
    pub fn x_geometry(&self) -> String {
        format!("{}x{}x{}", self.width, self.height, self.depth)
    }
}

/// Frame-diff "settle" detection knobs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SettleConfig {
    /// How often to poll the framebuffer while waiting for the UI to settle.
    pub poll_interval_ms: u64,
    /// Number of consecutive identical frames required to consider the UI idle.
    pub stable_frames: u32,
    /// Upper bound for a single settle wait.
    pub timeout_ms: u64,
}

impl Default for SettleConfig {
    fn default() -> Self {
        Self {
            poll_interval_ms: 100,
            stable_frames: 2,
            timeout_ms: 2000,
        }
    }
}

/// Image encoding format for screenshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptureFormat {
    Jpeg,
    Png,
}

impl Default for CaptureFormat {
    fn default() -> Self {
        Self::Jpeg
    }
}

impl CaptureFormat {
    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "jpeg" | "jpg" => Some(Self::Jpeg),
            "png" => Some(Self::Png),
            _ => None,
        }
    }
}

/// Screenshot encoding defaults.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureConfig {
    pub format: CaptureFormat,
    pub jpeg_quality: u8,
    /// Downscale factor applied when the caller does not request one (1.0 = native).
    pub default_scale: f32,
    pub max_scale: f32,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            format: CaptureFormat::default(),
            jpeg_quality: 80,
            default_scale: 1.0,
            max_scale: 1.0,
        }
    }
}

/// MCP transport selection.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    /// Serve MCP over stdin/stdout (the default, and the recommended transport).
    pub stdio: bool,
    /// Bind address for the optional HTTP/SSE transport, e.g. `0.0.0.0:8080`.
    pub http_bind: Option<String>,
    /// Largest accepted JSON-RPC request body in bytes.
    pub max_request_bytes: usize,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            stdio: true,
            http_bind: None,
            max_request_bytes: 8 * 1024 * 1024,
        }
    }
}

/// Logging configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LogConfig {
    pub level: String,
    pub json: bool,
    pub ansi: bool,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            level: "info".into(),
            json: true,
            ansi: false,
        }
    }
}

/// Whole-daemon configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// First display number in the allocatable range (`:100`).
    pub display_base: u32,
    /// Number of display numbers in the allocatable range.
    pub display_count: u32,
    /// Default session resolution.
    pub resolution: Resolution,
    /// Pre-warmed, read-only golden Wine prefix.
    pub wine_base: PathBuf,
    /// Where per-session copy-on-write prefixes live.
    pub session_root: PathBuf,
    /// Maximum number of concurrently live sessions.
    pub max_sessions: usize,
    /// Idle time after which a session is reaped.
    pub session_ttl_secs: u64,
    /// How often the reaper task runs.
    pub reap_interval_secs: u64,
    /// Window manager binary spawned inside each Xvfb (`openbox`, `fluxbox`, ...).
    pub window_manager: String,
    pub settle: SettleConfig,
    pub capture: CaptureConfig,
    pub mcp: McpConfig,
    pub log: LogConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            display_base: 100,
            display_count: 100,
            resolution: Resolution::default(),
            wine_base: PathBuf::from("/opt/wine-base"),
            session_root: PathBuf::from("/tmp/win-agent-sandbox/sessions"),
            max_sessions: 8,
            session_ttl_secs: 900,
            reap_interval_secs: 30,
            window_manager: "openbox".into(),
            settle: SettleConfig::default(),
            capture: CaptureConfig::default(),
            mcp: McpConfig::default(),
            log: LogConfig::default(),
        }
    }
}

impl Config {
    /// Load configuration from an optional TOML path, then apply env overrides.
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let mut cfg = match path {
            Some(path) => {
                let text = std::fs::read_to_string(path).map_err(|e| {
                    Error::config(format!("cannot read {}: {e}", path.display()))
                })?;
                toml::from_str::<Config>(&text).map_err(|e| {
                    Error::config(format!("invalid TOML in {}: {e}", path.display()))
                })?
            }
            None => Self::default(),
        };
        cfg.apply_env();
        cfg.validate()?;
        Ok(cfg)
    }

    fn apply_env(&mut self) {
        if let Ok(v) = std::env::var("WIN_AGENT_DISPLAY_BASE") {
            if let Ok(parsed) = v.parse() {
                self.display_base = parsed;
            }
        }
        if let Ok(v) = std::env::var("WIN_AGENT_DISPLAY_COUNT") {
            if let Ok(parsed) = v.parse() {
                self.display_count = parsed;
            }
        }
        if let Ok(v) = std::env::var("WIN_AGENT_WINE_BASE") {
            self.wine_base = PathBuf::from(v);
        }
        if let Ok(v) = std::env::var("WIN_AGENT_SESSION_ROOT") {
            self.session_root = PathBuf::from(v);
        }
        if let Ok(v) = std::env::var("WIN_AGENT_MAX_SESSIONS") {
            if let Ok(parsed) = v.parse() {
                self.max_sessions = parsed;
            }
        }
        if let Ok(v) = std::env::var("WIN_AGENT_SESSION_TTL_SECS") {
            if let Ok(parsed) = v.parse() {
                self.session_ttl_secs = parsed;
            }
        }
        if let Ok(v) = std::env::var("WIN_AGENT_WINDOW_MANAGER") {
            self.window_manager = v;
        }
        if let Ok(v) = std::env::var("WIN_AGENT_STDIO") {
            self.mcp.stdio = matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes");
        }
        if let Ok(v) = std::env::var("WIN_AGENT_HTTP_BIND") {
            self.mcp.http_bind = Some(v);
        }
        if let Ok(v) = std::env::var("WIN_AGENT_LOG_LEVEL") {
            self.log.level = v;
        }
    }

    fn validate(&self) -> Result<()> {
        if self.resolution.width == 0 || self.resolution.height == 0 {
            return Err(Error::config("resolution width/height must be non-zero"));
        }
        if !matches!(self.resolution.depth, 15 | 16 | 24 | 32) {
            return Err(Error::config(
                "resolution depth must be one of 15, 16, 24, 32",
            ));
        }
        if self.display_base == 0 || self.display_count == 0 {
            return Err(Error::config("display_base and display_count must be non-zero"));
        }
        if self.display_base.saturating_add(self.display_count) > 256 {
            return Err(Error::config("display range must stay below :256"));
        }
        if self.max_sessions == 0 {
            return Err(Error::config("max_sessions must be non-zero"));
        }
        if !(1..=100).contains(&self.capture.jpeg_quality) {
            return Err(Error::config("capture.jpeg_quality must be in 1..=100"));
        }
        if self.capture.default_scale <= 0.0 || self.capture.max_scale <= 0.0 {
            return Err(Error::config("capture scale factors must be positive"));
        }
        if self.settle.poll_interval_ms == 0 {
            return Err(Error::config("settle.poll_interval_ms must be non-zero"));
        }
        if self.settle.stable_frames == 0 {
            return Err(Error::config("settle.stable_frames must be non-zero"));
        }
        Ok(())
    }

    pub fn session_ttl(&self) -> Duration {
        Duration::from_secs(self.session_ttl_secs)
    }

    pub fn reap_interval(&self) -> Duration {
        Duration::from_secs(self.reap_interval_secs.max(1))
    }
}
