//! What a Mac has to be told before an app may read windows, chats or the screen. Windows never asks for any of it.
use serde::Serialize;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Permission {
    pub id: &'static str,
    pub name: &'static str,
    /// What stops working without it
    pub about: &'static str,
    pub given: bool,
}

#[cfg(not(target_os = "macos"))]
mod system {
    use super::Permission;

    pub fn all() -> Vec<Permission> {
        Vec::new()
    }

    pub fn ask(_: &str) -> Option<String> {
        None
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::Permission;
    use crate::{mac, magic};

    /// Only an app that may read everything can open this file, so it tells if the user agreed.
    fn may_read_disk() -> bool {
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
        std::fs::File::open(home.join("Library/Application Support/com.apple.TCC/TCC.db")).is_ok()
    }

    pub fn all() -> Vec<Permission> {
        let permission = |id, name, about, given| Permission { id, name, about, given };
        vec![
            permission(
                "windows",
                "Accessibility",
                "To read the chat in front of you, write the reply into its box and notice the right Option key",
                mac::may_read_windows(),
            ),
            permission(
                "disk",
                "Full Disk Access",
                "To read your WhatsApp and Messages chats without opening them",
                may_read_disk(),
            ),
            permission("voice", "Microphone", "To listen while you hold right Option", magic::may_listen()),
            permission(
                "screen",
                "Screen Recording",
                "Only for apps that show their text as a picture, everything else works without it",
                mac::may_see_screen(),
            ),
        ]
    }

    /// Asks the way the system wants it, and names the settings page if the user has to go there.
    pub fn ask(id: &str) -> Option<String> {
        let page = match id {
            "windows" => {
                mac::ask_to_read_windows();
                "Accessibility"
            }
            "disk" => {
                // Trying once puts this app on the list there
                may_read_disk();
                "AllFiles"
            }
            "screen" => {
                mac::ask_to_see_screen();
                "ScreenCapture"
            }
            "voice" if !magic::ask_to_listen() => "Microphone",
            _ => return None,
        };
        Some(format!("x-apple.systempreferences:com.apple.preference.security?Privacy_{page}"))
    }
}

pub use system::{all, ask};
