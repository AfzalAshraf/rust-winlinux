//! Binary entry point for `win-agent-sandbox`.

use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use tracing::info;

use win_agent_sandbox::config::Config;
use win_agent_sandbox::logging;
use win_agent_sandbox::mcp::{server::McpServer, transport};
use win_agent_sandbox::sandbox::session::SessionManager;

#[derive(Debug, Parser)]
#[command(
    name = "win-agent-sandbox",
    version,
    about = "Run Windows applications in isolated X11/Wine sandboxes and control them over MCP."
)]
struct Cli {
    /// Path to a TOML configuration file.
    #[arg(short, long, env = "WIN_AGENT_CONFIG")]
    config: Option<PathBuf>,

    /// Override the configured log level (e.g. `debug`, `win_agent_sandbox=trace`).
    #[arg(long, env = "WIN_AGENT_LOG_LEVEL")]
    log_level: Option<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    let mut config = Config::load(cli.config.as_deref())?;
    if let Some(level) = cli.log_level {
        config.log.level = level;
    }
    logging::init(&config.log)?;

    info!(
        version = env!("CARGO_PKG_VERSION"),
        "win-agent-sandbox starting"
    );

    let config = Arc::new(config);
    let manager = Arc::new(SessionManager::new(Arc::clone(&config)));
    manager.spawn_reaper();

    let server = Arc::new(McpServer::new(Arc::clone(&manager), Arc::clone(&config)));

    if config.mcp.stdio {
        tokio::select! {
            result = transport::serve_stdio(Arc::clone(&server)) => {
                result?;
            }
            () = shutdown_signal() => {
                info!("shutdown signal received");
            }
        }
    } else {
        let bind = config
            .mcp
            .http_bind
            .clone()
            .unwrap_or_else(|| "0.0.0.0:8080".to_string());
        tokio::select! {
            result = transport::serve_http(Arc::clone(&server), &bind) => {
                result?;
            }
            () = shutdown_signal() => {
                info!("shutdown signal received");
            }
        }
    }

    manager.shutdown();
    info!("shutdown complete");
    Ok(())
}

/// Resolve on SIGINT or SIGTERM.
async fn shutdown_signal() {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("failed to install SIGTERM handler");
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
        .expect("failed to install SIGINT handler");

    tokio::select! {
        _ = terminate.recv() => {}
        _ = interrupt.recv() => {}
    }
}
