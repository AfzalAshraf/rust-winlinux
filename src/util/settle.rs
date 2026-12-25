//! "Settle detection": wait until the framebuffer stops changing.
//!
//! AI agents that screenshot immediately after a click routinely capture a
//! half-rendered frame. Polling the framebuffer and requiring N consecutive
//! identical hashes removes that race in practice.

use std::time::{Duration, Instant};

use crate::config::SettleConfig;
use crate::error::{Error, Result};
use crate::x11::capture::{capture, CapturedFrame};
use crate::x11::conn::X11Handle;

/// Capture frames until the UI is stable, the timeout expires, or the display
/// disappears. The last captured frame is always returned, so callers can make
/// progress even when an animation never settles.
pub fn wait_until_settled(handle: &X11Handle, cfg: &SettleConfig) -> Result<CapturedFrame> {
    let poll = Duration::from_millis(cfg.poll_interval_ms);
    let timeout = Duration::from_millis(cfg.timeout_ms);
    let start = Instant::now();
    let mut last_hash: Option<String> = None;
    let mut stable: u32 = 0;

    loop {
        let frame = capture(handle)?;
        match last_hash.as_deref() {
            Some(hash) if hash == frame.hash => stable += 1,
            _ => stable = 1,
        }
        last_hash = Some(frame.hash.clone());

        if stable >= cfg.stable_frames {
            return Ok(frame);
        }
        if start.elapsed() >= timeout {
            tracing::debug!(
                elapsed_ms = start.elapsed().as_millis() as u64,
                "settle detection timed out; returning last frame"
            );
            return Ok(frame);
        }
        std::thread::sleep(poll);
    }
}

/// Convenience wrapper that settles with the default config and returns an error
/// if the display is gone.
pub fn settle(handle: &X11Handle, cfg: &SettleConfig) -> Result<CapturedFrame> {
    if cfg.timeout_ms == 0 {
        return Err(Error::config("settle timeout must be non-zero"));
    }
    wait_until_settled(handle, cfg)
}
