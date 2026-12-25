//! Finds and opens things on a Mac.
use super::{Place, Thing};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Parts of the system that are no apps
pub const PAGES: &[(&str, &str)] = &[
    ("Wifi settings", "x-apple.systempreferences:com.apple.wifi-settings-extension"),
    ("Internet settings", "x-apple.systempreferences:com.apple.Network-Settings.extension"),
    ("Bluetooth settings", "x-apple.systempreferences:com.apple.BluetoothSettings"),
    ("Display settings", "x-apple.systempreferences:com.apple.Displays-Settings.extension"),
    ("Night light settings", "x-apple.systempreferences:com.apple.Displays-Settings.extension"),
    ("Sound settings", "x-apple.systempreferences:com.apple.Sound-Settings.extension"),
    ("Volume settings", "x-apple.systempreferences:com.apple.Sound-Settings.extension"),
    ("Battery settings", "x-apple.systempreferences:com.apple.Battery-Settings.extension"),
    ("Power settings", "x-apple.systempreferences:com.apple.Battery-Settings.extension"),
    ("Storage settings", "x-apple.systempreferences:com.apple.settings.Storage"),
    ("Notification settings", "x-apple.systempreferences:com.apple.Notifications-Settings.extension"),
    ("Wallpaper settings", "x-apple.systempreferences:com.apple.Wallpaper-Settings.extension"),
    ("Dark mode settings", "x-apple.systempreferences:com.apple.Appearance-Settings.extension"),
    ("Mouse settings", "x-apple.systempreferences:com.apple.Mouse-Settings.extension"),
    ("Trackpad settings", "x-apple.systempreferences:com.apple.Trackpad-Settings.extension"),
    ("Keyboard settings", "x-apple.systempreferences:com.apple.Keyboard-Settings.extension"),
    ("Printer settings", "x-apple.systempreferences:com.apple.Print-Scan-Settings.extension"),
    ("Privacy settings", "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension"),
    ("Camera settings", "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Camera"),
    (
        "Microphone settings",
        "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Microphone",
    ),
    ("Software update", "x-apple.systempreferences:com.apple.Software-Update-Settings.extension"),
    ("Startup apps settings", "x-apple.systempreferences:com.apple.LoginItems-Settings.extension"),
    ("Date and time settings", "x-apple.systempreferences:com.apple.Date-Time-Settings.extension"),
    ("Language settings", "x-apple.systempreferences:com.apple.Localization-Settings.extension"),
];

/// How they are called and what starts them
pub const BROWSERS: &[(&str, &str)] = &[
    ("Google Chrome", "Google Chrome"),
    ("Brave Browser", "Brave Browser"),
    ("Safari", "Safari"),
    ("Microsoft Edge", "Microsoft Edge"),
    ("Firefox", "Firefox"),
    ("Arc", "Arc"),
];

/// What people call things that only a Mac has, or that have another name on it
pub const CALLED_HERE: &[(&str, &str)] = &[
    ("files", "finder"),
    ("file explorer", "finder"),
    ("explorer", "finder"),
    ("file manager", "finder"),
    ("recycle bin", "trash"),
    ("bin", "trash"),
    ("settings", "system settings"),
    ("system preferences", "system settings"),
    ("preferences", "system settings"),
    ("task manager", "activity monitor"),
    ("command prompt", "terminal"),
    ("command line", "terminal"),
    ("console", "terminal"),
    ("shell", "terminal"),
    ("imessage", "messages"),
    ("i message", "messages"),
    ("text messages", "messages"),
    ("brave", "brave browser"),
    ("notepad", "textedit"),
    ("word", "microsoft word"),
    ("excel", "microsoft excel"),
    ("powerpoint", "microsoft powerpoint"),
    ("outlook", "microsoft outlook"),
    ("microsoft outlook", "microsoft outlook"),
    ("updates", "software update"),
    ("mac update", "software update"),
    ("snipping tool", "screenshot"),
    ("snip", "screenshot"),
    ("screenshot tool", "screenshot"),
    ("clock app", "clock"),
    ("wi fi", "wifi settings"),
    ("wi fi settings", "wifi settings"),
    ("dark mode", "dark mode settings"),
    ("night light", "night light settings"),
];

/// Everything in the folders for apps. Their names are English there in every language.
pub fn apps() -> Vec<Thing> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let folders = [
        "/Applications".into(),
        home.join("Applications"),
        "/System/Applications".into(),
        "/System/Cryptexes/App/System/Applications".into(),
    ];
    let mut apps = Vec::new();
    for folder in folders {
        // Some companies put their apps into a folder of their own, and so does Apple with Utilities
        apps_in(&folder, 1, &mut apps);
    }
    let finder = Path::new("/System/Library/CoreServices/Finder.app");
    apps.push(Thing { name: "Finder".into(), place: Place::App(finder.to_string_lossy().into()) });
    apps.push(Thing { name: "Trash".into(), place: Place::Folder(home.join(".Trash")) });
    apps
}

fn apps_in(folder: &Path, deeper: usize, apps: &mut Vec<Thing>) {
    for path in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()) {
        if path.extension().is_some_and(|e| e == "app") {
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            // "zoom.us" is not what anyone says
            let name = name.trim_end_matches(".us").to_string();
            if !name.starts_with('.') && !name.to_lowercase().contains("uninstall") {
                apps.push(Thing { name, place: Place::App(path.to_string_lossy().into()) });
            }
        } else if deeper > 0 && path.is_dir() {
            apps_in(&path, deeper - 1, apps);
        }
    }
}

fn open(with: &[&str]) -> bool {
    let mut command = Command::new("/usr/bin/open");
    command.args(with).stdout(Stdio::null()).stderr(Stdio::null());
    command.status().is_ok_and(|s| s.success())
}

/// A website, a folder, a file or a page of the settings.
pub fn start(what: &str) -> bool {
    open(&[what])
}

pub fn start_app(path: &str) -> bool {
    open(&["-a", path])
}

pub fn browse(program: &str, url: &str, new_window: bool) -> bool {
    // Safari and Firefox have no such switch
    if new_window && !["Safari", "Firefox", "Arc"].contains(&program) {
        return open(&["-na", program, "--args", "--new-window", url]);
    }
    open(&["-a", program, url])
}

/// The system knows it by itself.
pub fn default_browser() -> Option<&'static str> {
    None
}
