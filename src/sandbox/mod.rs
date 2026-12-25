//! Session sandboxing: virtual displays, Wine prefixes, process supervision.

pub mod display;
pub mod session;
pub mod wine;

pub use display::DisplayGuard;
pub use session::{CreateSessionRequest, Session, SessionManager, SessionSummary};
pub use wine::{WinePrefix, WineProcess};
