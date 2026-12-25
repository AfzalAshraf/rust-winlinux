//! Deterministic XTEST input injection bound to one virtual display.
//!
//! All requests go to the connection owned by the session, never to the host's
//! primary display and never through global `uinput`.

use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::protocol::xproto;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::error::{Error, Result};
use crate::x11::conn::X11Handle;
use crate::x11::keymap::{
    Keymap, XK_ALT_L, XK_CONTROL_L, XK_SHIFT_L, XK_SUPER_L,
};

const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION_NOTIFY: u8 = 6;

const BUTTON_LEFT: u8 = 1;
const BUTTON_MIDDLE: u8 = 2;
const BUTTON_RIGHT: u8 = 3;

/// Modifier state for a synthetic key event.
#[derive(Debug, Clone, Copy, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

/// Injects mouse and keyboard events into the session's X server.
pub struct InputInjector<'a> {
    conn: &'a RustConnection,
    root: xproto::Window,
    keymap: Keymap,
}

impl<'a> InputInjector<'a> {
    pub fn new(handle: &'a X11Handle) -> Result<Self> {
        let conn = handle.connection();
        // Negotiate XTEST 2.2; Xvfb always supports it.
        let reply = conn.xtest_get_version(2, 2)?.reply()?;
        if reply.major_version < 2 {
            return Err(Error::internal(format!(
                "XTEST {} is not supported (need 2.2)",
                reply.major_version
            )));
        }
        let keymap = Keymap::load(conn)?;
        Ok(Self {
            conn,
            root: handle.root,
            keymap,
        })
    }

    pub fn mouse_move(&self, x: i16, y: i16) -> Result<()> {
        self.conn
            .xtest_fake_input(MOTION_NOTIFY, 0, 0, self.root, x, y, 0)?
            .check()?;
        self.conn.flush()?;
        Ok(())
    }

    pub fn mouse_click(&self, x: i16, y: i16, button: u8, double: bool) -> Result<()> {
        let button = normalise_button(button);
        self.mouse_move(x, y)?;
        let clicks = if double { 2 } else { 1 };
        for _ in 0..clicks {
            self.button_press(button)?;
            self.button_release(button)?;
            if double {
                std::thread::sleep(Duration::from_millis(40));
            }
        }
        Ok(())
    }

    pub fn mouse_drag(
        &self,
        x1: i16,
        y1: i16,
        x2: i16,
        y2: i16,
        button: u8,
        steps: u32,
    ) -> Result<()> {
        let button = normalise_button(button);
        let steps = steps.clamp(1, 200);
        self.mouse_move(x1, y1)?;
        self.button_press(button)?;
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let x = (x1 as f32 + (x2 as f32 - x1 as f32) * t).round() as i16;
            let y = (y1 as f32 + (y2 as f32 - y1 as f32) * t).round() as i16;
            self.mouse_move(x, y)?;
            std::thread::sleep(Duration::from_millis(4));
        }
        self.mouse_move(x2, y2)?;
        self.button_release(button)?;
        Ok(())
    }

    /// Press and release a single keysym.
    pub fn key_press(&self, keysym: u32) -> Result<()> {
        self.key_press_with_modifiers(keysym, Modifiers::default())
    }

    pub fn key_press_with_modifiers(&self, keysym: u32, mods: Modifiers) -> Result<()> {
        let (keycode, needs_shift) = self.keymap.lookup(keysym)?;

        let shift = mods.shift || needs_shift;
        if shift {
            self.press_modifier(self.keymap.shift_keycode())?;
        }
        if mods.ctrl {
            self.press_modifier(self.keymap.ctrl_keycode())?;
        }
        if mods.alt {
            self.press_modifier(self.keymap.alt_keycode())?;
        }
        if mods.meta {
            self.press_modifier(self.keymap.super_keycode())?;
        }

        self.send_key(keycode, true)?;
        self.send_key(keycode, false)?;

        if mods.meta {
            self.release_modifier(self.keymap.super_keycode())?;
        }
        if mods.alt {
            self.release_modifier(self.keymap.alt_keycode())?;
        }
        if mods.ctrl {
            self.release_modifier(self.keymap.ctrl_keycode())?;
        }
        if shift {
            self.release_modifier(self.keymap.shift_keycode())?;
        }

        self.conn.flush()?;
        Ok(())
    }

    /// Type a Unicode string one character at a time.
    pub fn type_text(&self, text: &str) -> Result<()> {
        for ch in text.chars() {
            match char_to_keysym(ch) {
                Some(keysym) => self.key_press(keysym)?,
                None => {
                    tracing::warn!(character = %ch, "skipping unrepresentable character");
                }
            }
        }
        self.conn.flush()?;
        Ok(())
    }

    /// Type a string using the platform's familiar `ctrl+shift+s` syntax.
    pub fn type_key_spec(&self, spec: &str) -> Result<()> {
        let (keysym, mods) = parse_key_spec(spec)?;
        self.key_press_with_modifiers(keysym, mods)
    }

    fn button_press(&self, button: u8) -> Result<()> {
        self.conn
            .xtest_fake_input(BUTTON_PRESS, button, 0, self.root, 0, 0, 0)?
            .check()?;
        Ok(())
    }

    fn button_release(&self, button: u8) -> Result<()> {
        self.conn
            .xtest_fake_input(BUTTON_RELEASE, button, 0, self.root, 0, 0, 0)?
            .check()?;
        Ok(())
    }

    fn send_key(&self, keycode: u8, press: bool) -> Result<()> {
        let event_type = if press { KEY_PRESS } else { KEY_RELEASE };
        self.conn
            .xtest_fake_input(event_type, keycode, 0, self.root, 0, 0, 0)?
            .check()?;
        Ok(())
    }

    fn press_modifier(&self, keycode: Option<u8>) -> Result<()> {
        match keycode {
            Some(keycode) => self.send_key(keycode, true),
            None => Err(Error::internal(
                "modifier keycode is missing from the keymap",
            )),
        }
    }

    fn release_modifier(&self, keycode: Option<u8>) -> Result<()> {
        match keycode {
            Some(keycode) => self.send_key(keycode, false),
            None => Err(Error::internal(
                "modifier keycode is missing from the keymap",
            )),
        }
    }
}

fn normalise_button(button: u8) -> u8 {
    match button {
        0 | BUTTON_LEFT => BUTTON_LEFT,
        BUTTON_MIDDLE => BUTTON_MIDDLE,
        BUTTON_RIGHT => BUTTON_RIGHT,
        other => other.min(5),
    }
}

/// Map a Unicode scalar to an X11 keysym, using the 0x0100_0000 Unicode block.
pub fn char_to_keysym(ch: char) -> Option<u32> {
    match ch {
        '\n' | '\r' => Some(0xFF0D),
        '\t' => Some(0xFF09),
        '\u{8}' => Some(0xFF08),
        '\u{1b}' => Some(0xFF1B),
        _ => {
            let cp = ch as u32;
            if cp < 0x100 {
                Some(cp)
            } else if (0x100..=0x10_FFFF).contains(&cp) {
                Some(0x0100_0000 | cp)
            } else {
                None
            }
        }
    }
}

/// Resolve a human-readable key name to a keysym.
pub fn key_name_to_keysym(name: &str) -> Option<u32> {
    let lowered = name.to_ascii_lowercase();
    let keysym = match lowered.as_str() {
        "enter" | "return" => 0xFF0D,
        "tab" => 0xFF09,
        "esc" | "escape" => 0xFF1B,
        "backspace" => 0xFF08,
        "delete" | "del" => 0xFFFF,
        "insert" | "ins" => 0xFF63,
        "home" => 0xFF50,
        "end" => 0xFF57,
        "pageup" | "page_up" | "pgup" => 0xFF55,
        "pagedown" | "page_down" | "pgdn" => 0xFF56,
        "left" => 0xFF51,
        "right" => 0xFF53,
        "up" => 0xFF52,
        "down" => 0xFF54,
        "space" => 0x0020,
        "shift" => XK_SHIFT_L,
        "ctrl" | "control" => XK_CONTROL_L,
        "alt" | "option" => XK_ALT_L,
        "meta" | "super" | "win" | "cmd" | "command" => XK_SUPER_L,
        "capslock" | "caps" => 0xFFE5,
        _ => {
            if let Some(number) = lowered.strip_prefix('f') {
                if let Ok(n) = number.parse::<u32>() {
                    if (1..=24).contains(&n) {
                        return Some(0xFFBE + (n - 1));
                    }
                }
            }
            let mut chars = name.chars();
            if let (Some(first), None) = (chars.next(), chars.next()) {
                return char_to_keysym(first);
            }
            return None;
        }
    };
    Some(keysym)
}

/// Parse `ctrl+alt+shift+s` into a keysym plus modifiers.
pub fn parse_key_spec(spec: &str) -> Result<(u32, Modifiers)> {
    let mut mods = Modifiers::default();
    let mut key: Option<String> = None;

    for part in spec.split('+') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods.ctrl = true,
            "alt" | "option" => mods.alt = true,
            "shift" => mods.shift = true,
            "meta" | "super" | "win" | "cmd" | "command" => mods.meta = true,
            other => {
                if key.is_some() {
                    return Err(Error::internal(format!("ambiguous key specification: {spec}")));
                }
                key = Some(other.to_string());
            }
        }
    }

    let key = key.ok_or_else(|| Error::internal(format!("missing key in specification: {spec}")))?;
    let keysym = key_name_to_keysym(&key)
        .ok_or_else(|| Error::internal(format!("unknown key name: {key}")))?;
    Ok((keysym, mods))
}

/// Clamp a coordinate to the session geometry.
pub fn clamp_x(x: i32, width: u16) -> i16 {
    x.clamp(0, i32::from(width.saturating_sub(1))) as i16
}

pub fn clamp_y(y: i32, height: u16) -> i16 {
    y.clamp(0, i32::from(height.saturating_sub(1))) as i16
}
