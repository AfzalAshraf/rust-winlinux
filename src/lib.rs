//! # win-agent-sandbox
//!
//! A headless Rust daemon that runs Windows `.exe` applications inside isolated
//! Xvfb + Wine sandboxes and exposes deterministic observation (MIT-SHM
//! screenshots, active-window titles) and action (XTEST mouse/keyboard) tools
//! over the Model Context Protocol.
//!
//! ```text
//! MCP client ──stdio/HTTP──▶ McpServer ──▶ SessionManager ──▶ Session
//!                                                       ├── Xvfb + openbox (DisplayGuard)
//!                                                       ├── CoW WINEPREFIX (WinePrefix)
//!                                                       ├── wine process      (WineProcess)
//!                                                       └── X11Handle (SHM capture + XTEST)
//! ```

pub mod config;
pub mod error;
pub mod logging;
pub mod mcp;
pub mod sandbox;
pub mod util;
pub mod x11;
