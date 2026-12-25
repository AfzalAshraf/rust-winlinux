//! Window-manager metadata queries (`_NET_ACTIVE_WINDOW`, `_NET_WM_NAME`).

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

use crate::error::{Error, Result};

/// Best-effort title of the currently focused window.
pub fn active_window_title(conn: &RustConnection, root: xproto::Window) -> Result<String> {
    let net_active = intern_atom(conn, "_NET_ACTIVE_WINDOW")?;
    let net_wm_name = intern_atom(conn, "_NET_WM_NAME")?;
    let utf8_string = intern_atom(conn, "UTF8_STRING")?;

    let reply = conn
        .get_property(false, root, net_active, xproto::AtomEnum::WINDOW, 0, 1)?
        .reply()?;

    if reply.format != 32 || reply.value.len() < 4 {
        return Ok(String::new());
    }
    let window = u32::from_le_bytes([
        reply.value[0],
        reply.value[1],
        reply.value[2],
        reply.value[3],
    ]);
    if window == 0 {
        return Ok(String::new());
    }

    if let Some(title) = read_title(conn, window, net_wm_name, utf8_string, true) {
        return Ok(title);
    }
    if let Some(title) = read_title(conn, window, xproto::AtomEnum::WM_NAME.into(), xproto::AtomEnum::STRING.into(), false) {
        return Ok(title);
    }
    Ok(String::new())
}

fn read_title(
    conn: &RustConnection,
    window: xproto::Window,
    property: u32,
    kind: u32,
    utf8: bool,
) -> Option<String> {
    let reply = conn
        .get_property(false, window, property, kind, 0, 8192)
        .ok()?
        .reply()
        .ok()?;
    if reply.value.is_empty() {
        return None;
    }
    let bytes = reply.value.trim_ascii_end();
    if utf8 {
        String::from_utf8(bytes.to_vec())
            .ok()
            .map(|s| s.trim_end_matches('\0').to_string())
            .filter(|s| !s.is_empty())
    } else {
        Some(String::from_utf8_lossy(bytes).trim_end_matches('\0').to_string())
    }
}

fn intern_atom(conn: &RustConnection, name: &str) -> Result<u32> {
    let reply = conn.intern_atom(false, name.as_bytes())?.reply()?;
    if reply.atom == 0 {
        return Err(Error::internal(format!("could not intern atom {name}")));
    }
    Ok(reply.atom)
}
