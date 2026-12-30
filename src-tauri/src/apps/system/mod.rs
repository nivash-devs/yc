//! What the readers need from the system: the open windows, what is in them, and a mouse for when the user is away.
//! There is no way to type here, so nothing can be written or sent.
#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
pub use mac::*;
#[cfg(windows)]
pub use windows::*;

/// Stands for what is in a password box, which is never read.
pub const SECRET: &str = "a password";

/// An open window of another app.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub id: isize,
    pub title: String,
    /// The file name of the program, or the name of the app on a Mac
    pub program: String,
    pub is_minimized: bool,
}
