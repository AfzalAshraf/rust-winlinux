//! Structured JSON logging built on `tracing`.

use tracing_subscriber::fmt;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

use crate::config::LogConfig;
use crate::error::{Error, Result};

/// Initialize the global tracing subscriber.
///
/// The filter is taken from the configuration, but `RUST_LOG` always wins when
/// it is set because operators routinely use it to temporarily raise verbosity.
pub fn init(cfg: &LogConfig) -> Result<()> {
    let filter = EnvFilter::try_from_default_env()
        .or_else(|_| EnvFilter::try_new(&cfg.level))
        .unwrap_or_else(|_| EnvFilter::new("info"));

    let registry = tracing_subscriber::registry().with(filter);

    if cfg.json {
        registry
            .with(
                fmt::layer()
                    .json()
                    .with_writer(std::io::stderr)
                    .with_ansi(cfg.ansi),
            )
            .try_init()
            .map_err(|e| Error::internal(format!("failed to initialize logging: {e}")))?;
    } else {
        registry
            .with(
                fmt::layer()
                    .with_writer(std::io::stderr)
                    .with_ansi(cfg.ansi),
            )
            .try_init()
            .map_err(|e| Error::internal(format!("failed to initialize logging: {e}")))?;
    }

    Ok(())
}
