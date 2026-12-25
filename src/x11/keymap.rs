//! Keysym-to-keycode translation for XTEST input injection.

use std::collections::HashMap;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::error::{Error, Result};

pub const XK_SHIFT_L: u32 = 0xFFE1;
pub const XK_SHIFT_R: u32 = 0xFFE2;
pub const XK_CONTROL_L: u32 = 0xFFE3;
pub const XK_ALT_L: u32 = 0xFFE9;
pub const XK_SUPER_L: u32 = 0xFFEB;

/// Keysym -> (keycode, requires shift).
#[derive(Debug, Default)]
pub struct Keymap {
    map: HashMap<u32, (u8, bool)>,
    shift_keycode: Option<u8>,
    ctrl_keycode: Option<u8>,
    alt_keycode: Option<u8>,
    super_keycode: Option<u8>,
}

impl Keymap {
    pub fn load(conn: &RustConnection) -> Result<Self> {
        let setup = conn.setup();
        let min = setup.min_keycode;
        let max = setup.max_keycode;
        if max < min {
            return Err(Error::internal("server reported an invalid keycode range"));
        }
        let count = (max - min + 1).min(255) as u8;
        let reply = conn.get_keyboard_mapping(min, count)?.reply()?;
        let keysyms_per_keycode = reply.keysyms_per_keycode as usize;
        if keysyms_per_keycode == 0 {
            return Err(Error::internal("server returned an empty keyboard mapping"));
        }

        let mut keymap = Self::default();
        let mut map: HashMap<u32, (u8, bool)> = HashMap::with_capacity(reply.keysyms.len());

        for (index, keycode) in (min..=min.saturating_add(count.saturating_sub(1))).enumerate() {
            for level in 0..keysyms_per_keycode {
                let slot = index * keysyms_per_keycode + level;
                let Some(&keysym) = reply.keysyms.get(slot) else {
                    break;
                };
                if keysym == 0 {
                    continue;
                }
                match keysym {
                    XK_SHIFT_L | XK_SHIFT_R => keymap.shift_keycode = Some(keycode),
                    XK_CONTROL_L => keymap.ctrl_keycode = Some(keycode),
                    XK_ALT_L => keymap.alt_keycode = Some(keycode),
                    XK_SUPER_L => keymap.super_keycode = Some(keycode),
                    _ => {}
                }
                let shift = level % 2 == 1;
                map.entry(keysym).or_insert((keycode, shift));
            }
        }

        keymap.map = map;
        Ok(keymap)
    }

    pub fn lookup(&self, keysym: u32) -> Result<(u8, bool)> {
        self.map.get(&keysym).copied().ok_or_else(|| {
            Error::internal(format!(
                "keysym 0x{keysym:06x} cannot be produced by the current keyboard layout"
            ))
        })
    }

    pub fn shift_keycode(&self) -> Option<u8> {
        self.shift_keycode
    }

    pub fn ctrl_keycode(&self) -> Option<u8> {
        self.ctrl_keycode
    }

    pub fn alt_keycode(&self) -> Option<u8> {
        self.alt_keycode
    }

    pub fn super_keycode(&self) -> Option<u8> {
        self.super_keycode
    }
}
