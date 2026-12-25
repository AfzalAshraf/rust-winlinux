//! Unified error types for the whole daemon.
//!
//! Every fallible operation in the daemon returns [`Result<T>`]. The enum is
//! intentionally small: it only carries the context that is useful for a log
//! line or an MCP error response.

use std::time::Duration;

use thiserror::Error;

/// Top-level daemon error.
#[derive(Debug, Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("X11 connection error: {0}")]
    X11Connection(#[from] x11rb::errors::ConnectionError),

    #[error("X11 reply error: {0}")]
    X11Reply(#[from] x11rb::errors::ReplyError),

    #[error("X11 resource id error: {0}")]
    X11Id(#[from] x11rb::errors::ReplyOrIdError),

    #[error("X11 connect error: {0}")]
    X11Connect(#[from] x11rb::errors::ConnectError),

    #[error("nix error: {0}")]
    Nix(#[from] nix::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("UTF-8 error: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),

    #[error("image error: {0}")]
    Image(#[from] image::ImageError),

    #[error("configuration error: {0}")]
    Config(String),

    #[error("session error: {0}")]
    Session(String),

    #[error("display error: {0}")]
    Display(String),

    #[error("wine error: {0}")]
    Wine(String),

    #[error("timed out after {0:?}")]
    Timeout(Duration),

    #[error("internal error: {0}")]
    Internal(String),
}

impl Error {
    pub fn config(msg: impl Into<String>) -> Self {
        Self::Config(msg.into())
    }

    pub fn session(msg: impl Into<String>) -> Self {
        Self::Session(msg.into())
    }

    pub fn display(msg: impl Into<String>) -> Self {
        Self::Display(msg.into())
    }

    pub fn wine(msg: impl Into<String>) -> Self {
        Self::Wine(msg.into())
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::Internal(msg.into())
    }

    /// Build a timeout error from a duration.
    pub fn timeout(duration: Duration) -> Self {
        Self::Timeout(duration)
    }
}

/// Convenient result alias.
pub type Result<T> = std::result::Result<T, Error>;
