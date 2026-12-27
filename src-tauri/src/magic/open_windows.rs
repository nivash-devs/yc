//! Finds and opens things on Windows.
use super::{Place, Thing};
use anyhow::Result;
use std::path::PathBuf;
use windows::Win32::System::Com::{CoIncrementMTAUsage, CoTaskMemFree};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT, SHGetKnownFolderItem,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

/// The apps that come with Windows have another name in each language, but the same id everywhere
const BUILT_IN: &[(&str, &str)] = &[
    ("Microsoft.WindowsCalculator", "Calculator"),
    ("Microsoft.WindowsNotepad", "Notepad"),
    ("Microsoft.Paint", "Paint"),
    ("Microsoft.Windows.Explorer", "File Explorer"),
    ("windows.immersivecontrolpanel", "Settings"),
    ("Microsoft.Windows.Photos", "Photos"),
    ("Microsoft.WindowsCamera", "Camera"),
    ("Microsoft.WindowsAlarms", "Clock"),
    ("Microsoft.WindowsStore", "Microsoft Store"),
    ("Microsoft.ScreenSketch", "Snipping Tool"),
    ("Microsoft.WindowsTerminal", "Terminal"),
    ("Microsoft.WindowsSoundRecorder", "Sound Recorder"),
    ("Microsoft.ZuneMusic", "Media Player"),
    ("Microsoft.MicrosoftStickyNotes", "Sticky Notes"),
    ("Microsoft.BingWeather", "Weather"),
    ("Microsoft.Windows.ControlPanel", "Control Panel"),
    ("Microsoft.OutlookForWindows", "Outlook"),
    ("MSEdge", "Microsoft Edge"),
    ("cmd.exe", "Command Prompt"),
    ("powershell.exe", "Windows PowerShell"),
    ("Taskmgr.exe", "Task Manager"),
];
/// Parts of Windows that are not in the start menu
pub const PAGES: &[(&str, &str)] = &[
    ("Wifi settings", "ms-settings:network-wifi"),
    ("Internet settings", "ms-settings:network"),
    ("Bluetooth settings", "ms-settings:bluetooth"),
    ("Display settings", "ms-settings:display"),
    ("Night light settings", "ms-settings:nightlight"),
    ("Sound settings", "ms-settings:sound"),
    ("Volume settings", "ms-settings:apps-volume"),
    ("Battery settings", "ms-settings:batterysaver"),
    ("Power settings", "ms-settings:powersleep"),
    ("Storage settings", "ms-settings:storagesense"),
    ("Notification settings", "ms-settings:notifications"),
    ("Wallpaper settings", "ms-settings:personalization-background"),
    ("Dark mode settings", "ms-settings:colors"),
    ("Mouse settings", "ms-settings:mousetouchpad"),
    ("Keyboard settings", "ms-settings:keyboard"),
    ("Printer settings", "ms-settings:printers"),
    ("Camera settings", "ms-settings:privacy-webcam"),
    ("Microphone settings", "ms-settings:privacy-microphone"),
    ("Windows Update", "ms-settings:windowsupdate"),
    ("Installed apps settings", "ms-settings:appsfeatures"),
    ("Default apps settings", "ms-settings:defaultapps"),
    ("Startup apps settings", "ms-settings:startupapps"),
    ("Date and time settings", "ms-settings:dateandtime"),
    ("Language settings", "ms-settings:regionlanguage"),
    ("Recycle Bin", "shell:RecycleBinFolder"),
    ("This PC", "shell:MyComputerFolder"),
];
/// How they are called and what starts them
pub const BROWSERS: [(&str, &str); 4] = [
    ("Google Chrome", "chrome.exe"),
    ("Brave", "brave.exe"),
    ("Microsoft Edge", "msedge.exe"),
    ("Firefox", "firefox.exe"),
];
/// What people call things that only Windows has
pub const CALLED_HERE: &[(&str, &str)] = &[
    ("files", "file explorer"),
    ("cmd", "command prompt"),
    ("explorer", "file explorer"),
    ("windows explorer", "file explorer"),
    ("file manager", "file explorer"),
    ("finder", "file explorer"),
    ("trash", "recycle bin"),
    ("bin", "recycle bin"),
    ("my computer", "this pc"),
    ("computer", "this pc"),
    ("taskmanager", "task manager"),
    ("shell", "windows powershell"),
    ("powershell", "windows powershell"),
    ("snip", "snipping tool"),
    ("app store", "microsoft store"),
    ("windows store", "microsoft store"),
    ("updates", "windows update"),
    ("screenshot tool", "snipping tool"),
];

pub fn apps() -> Vec<Thing> {
    let mut apps = start_menu().unwrap_or_default();
    apps.extend(more_apps());
    apps
}

/// The apps in the start menu.
fn start_menu() -> Result<Vec<Thing>> {
    let mut apps = Vec::new();
    unsafe {
        let _ = CoIncrementMTAUsage();
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut item = [None];
            if items.Next(&mut item, None).is_err() {
                break;
            }
            let [Some(item)] = item else { break };
            let text = |kind| {
                let text = item.GetDisplayName(kind).ok()?;
                let owned = text.to_string().ok();
                CoTaskMemFree(Some(text.0 as _));
                owned
            };
            let (Some(name), Some(id)) = (text(SIGDN_NORMALDISPLAY), text(SIGDN_PARENTRELATIVEPARSING)) else {
                continue;
            };
            if name.to_lowercase().contains("uninstall") {
                continue;
            }
            let english = BUILT_IN.iter().find(|(part, _)| id.to_lowercase().contains(&part.to_lowercase()));
            if let Some((_, english)) = english.filter(|(_, english)| *english != name) {
                apps.push(Thing { name: (*english).into(), place: Place::App(id.clone()) });
            }
            apps.push(Thing { name, place: Place::App(id) });
        }
    }
    Ok(apps)
}

/// Programs that are not in the start menu. They have a link on the desktop or told Windows where they are.
fn more_apps() -> Vec<Thing> {
    let mut apps = Vec::new();
    let desktops = [("USERPROFILE", "Desktop"), ("OneDrive", "Desktop"), ("PUBLIC", "Desktop")];
    for desktop in desktops.iter().filter_map(|(var, folder)| Some(PathBuf::from(std::env::var_os(var)?).join(folder)))
    {
        for path in std::fs::read_dir(desktop).into_iter().flatten().flatten().map(|e| e.path()) {
            let is_link =
                path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url"));
            if let (true, Some(name)) = (is_link, path.file_stem()) {
                apps.push(Thing { name: name.to_string_lossy().into(), place: Place::Program(path) });
            }
        }
    }
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut key = HKEY::default();
        let at = w!("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths");
        unsafe {
            if RegOpenKeyExW(root, at, None, KEY_READ, &mut key).is_err() {
                continue;
            }
            for i in 0.. {
                let mut name = [0u16; 256];
                let mut length = name.len() as u32;
                let text = Some(PWSTR(name.as_mut_ptr()));
                if RegEnumKeyExW(key, i, text, &mut length, None, None, None, None).is_err() {
                    break;
                }
                let program = String::from_utf16_lossy(&name[..length as usize]);
                if let Some(short) = program.to_lowercase().strip_suffix(".exe") {
                    apps.push(Thing { name: short.into(), place: Place::Program(program.clone().into()) });
                }
            }
            let _ = RegCloseKey(key);
        }
    }
    apps
}

pub fn default_browser() -> Option<&'static str> {
    let key = w!("Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https\\UserChoice");
    let mut text = [0u16; 128];
    let mut size = size_of_val(&text) as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            w!("ProgId"),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr() as _),
            Some(&mut size),
        )
    };
    let id = read.is_ok().then(|| String::from_utf16_lossy(&text))?;
    let known =
        [("Chrome", "chrome.exe"), ("Brave", "brave.exe"), ("MSEdge", "msedge.exe"), ("Firefox", "firefox.exe")];
    known.iter().find(|(start, _)| id.starts_with(start)).map(|(_, program)| *program)
}

fn run(what: &str, with: Option<&str>) -> bool {
    let (what, with) = (HSTRING::from(what), with.map(HSTRING::from));
    let with = with.as_ref().map_or(PCWSTR::null(), |w| PCWSTR(w.as_ptr()));
    crate::magic::desktop::let_others_to_front();
    unsafe { ShellExecuteW(None, w!("open"), &what, with, None, SW_SHOWNORMAL).0 as isize > 32 }
}

pub fn start(what: &str) -> bool {
    run(what, None)
}

pub fn start_app(id: &str) -> bool {
    run(&format!("shell:AppsFolder\\{id}"), None)
}

/// The window of an app that is already open, the one that was used last.
pub fn window_of(name: &str) -> Option<crate::apps::system::Window> {
    let real = super::monitors::open_windows();
    crate::apps::system::windows().into_iter().find(|w| real.contains(&w.id) && is_window_of(name, &w.program, &w.title))
}

fn is_window_of(name: &str, program: &str, title: &str) -> bool {
    let bare = |text: &str| text.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let program = program.to_lowercase();
    let last = title.rsplit(" - ").next().unwrap_or(title);
    !bare(name).is_empty() && (bare(program.trim_end_matches(".exe")) == bare(name) || bare(last) == bare(name))
}

/// Some apps, like Discord, only blink in the taskbar if they are open already.
pub fn bring_back(name: &str) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, SW_RESTORE, ShowWindow};
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let front = crate::apps::system::window(crate::magic::desktop::front());
        if front.is_some_and(|w| is_window_of(name, &w.program, &w.title)) {
            return;
        }
    }
    let Some(window) = window_of(name) else { return };
    let handle = HWND(window.id as _);
    unsafe {
        if IsIconic(handle).as_bool() {
            let _ = ShowWindow(handle, SW_RESTORE);
        }
    }
    crate::magic::desktop::to_front(window.id);
}

/// With a window of its own the other tabs stay where they are.
pub fn browse(program: &str, url: &str, new_window: bool) -> bool {
    if new_window { run(program, Some(&format!("--new-window {url}"))) } else { run(program, Some(url)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_belong_to_their_app() {
        assert!(is_window_of("Discord", "Discord.exe", "Friends - Discord"));
        assert!(is_window_of("Google Chrome", "chrome.exe", "Mails - Google Chrome"));
        assert!(is_window_of("Visual Studio Code", "Code.exe", "main.rs - shop - Visual Studio Code"));
        assert!(is_window_of("WhatsApp", "WhatsApp.Root.exe", "WhatsApp"));
        assert!(!is_window_of("Discord", "brave.exe", "Discord help - Brave"));
        assert!(!is_window_of("", "a.exe", ""));
    }
}
