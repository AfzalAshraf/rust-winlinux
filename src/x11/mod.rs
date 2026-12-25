//! Direct X11 access: connection management, MIT-SHM capture, XTEST input.

pub mod capture;
pub mod conn;
pub mod input;
pub mod keymap;
pub mod window;

pub use capture::{capture, encode, CapturedFrame};
pub use conn::{PixelLayout, X11Handle};
pub use input::{InputInjector, Modifiers};
