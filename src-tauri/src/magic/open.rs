//! Opens what the user names, an app, a website, a folder or a file.
use super::monitors::{self, Monitor};
use crate::search::words;
use anyhow::{Result, bail};
use std::path::{Path, PathBuf};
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

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// The name Windows has for it
    App(String),
    Site(String),
    Folder(PathBuf),
    File(PathBuf),
    /// A program or a link to one, not from the start menu
    Program(PathBuf),
    /// A page of the Windows settings and the like
    Page(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Thing {
    pub name: String,
    pub place: Place,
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

/// Other names for them, then where they are
const SITES: &[(&str, &str)] = &[
    ("Gmail", "mail.google.com"),
    ("email", "mail.google.com"),
    ("emails", "mail.google.com"),
    ("mail", "mail.google.com"),
    ("inbox", "mail.google.com"),
    ("Google", "www.google.com"),
    ("browser", "www.google.com"),
    ("YouTube", "www.youtube.com"),
    ("YouTube Music", "music.youtube.com"),
    ("Instagram", "www.instagram.com"),
    ("Insta", "www.instagram.com"),
    ("Facebook", "www.facebook.com"),
    ("Twitter", "x.com"),
    ("X", "x.com"),
    ("Reddit", "www.reddit.com"),
    ("LinkedIn", "www.linkedin.com"),
    ("Pinterest", "www.pinterest.com"),
    ("Snapchat", "web.snapchat.com"),
    ("TikTok", "www.tiktok.com"),
    ("Twitch", "www.twitch.tv"),
    ("Spotify", "open.spotify.com"),
    ("Netflix", "www.netflix.com"),
    ("Prime Video", "www.primevideo.com"),
    ("Hotstar", "www.hotstar.com"),
    ("Amazon", "www.amazon.in"),
    ("Flipkart", "www.flipkart.com"),
    ("GitHub", "github.com"),
    ("ChatGPT", "chatgpt.com"),
    ("Gemini", "gemini.google.com"),
    ("Google Drive", "drive.google.com"),
    ("Google Docs", "docs.google.com"),
    ("Google Sheets", "sheets.google.com"),
    ("Google Slides", "slides.google.com"),
    ("Google Calendar", "calendar.google.com"),
    ("Google Maps", "maps.google.com"),
    ("Google Photos", "photos.google.com"),
    ("Google Classroom", "classroom.google.com"),
    ("Google Meet", "meet.google.com"),
    ("Google Translate", "translate.google.com"),
    ("Wikipedia", "www.wikipedia.org"),
    ("Notion", "www.notion.so"),
    ("Canva", "www.canva.com"),
    ("Figma", "www.figma.com"),
    ("Telegram", "web.telegram.org"),
    ("Outlook", "outlook.live.com"),
    ("Yahoo Mail", "mail.yahoo.com"),
    ("Perplexity", "www.perplexity.ai"),
    ("Claude", "claude.ai"),
    ("Google Keep", "keep.google.com"),
    ("Google Forms", "forms.google.com"),
    ("Google Contacts", "contacts.google.com"),
    ("Google News", "news.google.com"),
    ("Google Play Store", "play.google.com"),
    ("Google Colab", "colab.research.google.com"),
    ("Stack Overflow", "stackoverflow.com"),
    ("Hacker News", "news.ycombinator.com"),
    ("Y Combinator", "www.ycombinator.com"),
    ("Product Hunt", "www.producthunt.com"),
    ("Vercel", "vercel.com"),
    ("Quora", "www.quora.com"),
    ("Medium", "medium.com"),
    ("Threads", "www.threads.com"),
    ("Discord", "discord.com/app"),
    ("WhatsApp Web", "web.whatsapp.com"),
    ("Slack", "app.slack.com"),
    ("Zoom", "zoom.us"),
    ("Microsoft Teams", "teams.microsoft.com"),
    ("OneDrive", "onedrive.live.com"),
    ("Dropbox", "www.dropbox.com"),
    ("Trello", "trello.com"),
    ("Zoho", "www.zoho.com"),
    ("Tally", "tallysolutions.com"),
    ("GST portal", "www.gst.gov.in"),
    ("Income tax portal", "www.incometax.gov.in"),
    ("DigiLocker", "www.digilocker.gov.in"),
    ("IRCTC", "www.irctc.co.in"),
    ("MakeMyTrip", "www.makemytrip.com"),
    ("Zomato", "www.zomato.com"),
    ("Swiggy", "www.swiggy.com"),
    ("Myntra", "www.myntra.com"),
    ("Khan Academy", "www.khanacademy.org"),
    ("Duolingo", "www.duolingo.com"),
    ("JioSaavn", "www.jiosaavn.com"),
    ("Cricbuzz", "www.cricbuzz.com"),
    ("Chess.com", "www.chess.com"),
    ("eBay", "www.ebay.com"),
];
/// Known apps, for computers that don't have them. Then their website helps
const ELSEWHERE: &[(&str, &str)] = &[
    ("Google Chrome", "www.google.com/chrome"),
    ("Brave", "brave.com"),
    ("Firefox", "www.firefox.com"),
    ("Opera", "www.opera.com"),
    ("Arc", "arc.net"),
    ("Visual Studio Code", "code.visualstudio.com"),
    ("Cursor", "cursor.com"),
    ("Windsurf", "windsurf.com"),
    ("Android Studio", "developer.android.com/studio"),
    ("IntelliJ IDEA", "www.jetbrains.com/idea"),
    ("PyCharm", "www.jetbrains.com/pycharm"),
    ("Docker Desktop", "www.docker.com"),
    ("Postman", "www.postman.com"),
    ("Python", "www.python.org"),
    ("Word", "word.cloud.microsoft"),
    ("Excel", "excel.cloud.microsoft"),
    ("PowerPoint", "powerpoint.cloud.microsoft"),
    ("OneNote", "www.onenote.com"),
    ("Adobe Photoshop", "www.adobe.com/products/photoshop.html"),
    ("Adobe Illustrator", "www.adobe.com/products/illustrator.html"),
    ("Adobe Premiere Pro", "www.adobe.com/products/premiere.html"),
    ("Adobe After Effects", "www.adobe.com/products/aftereffects.html"),
    ("Adobe Lightroom", "www.adobe.com/products/photoshop-lightroom.html"),
    ("Adobe Acrobat Reader", "get.adobe.com/reader"),
    ("DaVinci Resolve", "www.blackmagicdesign.com/products/davinciresolve"),
    ("CapCut", "www.capcut.com"),
    ("Blender", "www.blender.org"),
    ("GIMP", "www.gimp.org"),
    ("Audacity", "www.audacityteam.org"),
    ("OBS Studio", "obsproject.com"),
    ("VLC media player", "www.videolan.org"),
    ("AutoCAD", "www.autodesk.com/products/autocad"),
    ("SketchUp", "www.sketchup.com"),
    ("TallyPrime", "tallysolutions.com"),
    ("QuickBooks", "quickbooks.intuit.com"),
    ("AnyDesk", "anydesk.com"),
    ("TeamViewer", "www.teamviewer.com"),
    ("7-Zip", "www.7-zip.org"),
    ("WinRAR", "www.win-rar.com"),
    ("qBittorrent", "www.qbittorrent.org"),
    ("Obsidian", "obsidian.md"),
    ("Steam", "store.steampowered.com"),
    ("Epic Games Launcher", "store.epicgames.com"),
    ("Roblox", "www.roblox.com"),
    ("Minecraft", "www.minecraft.net"),
    ("Valorant", "playvalorant.com"),
    ("Signal", "signal.org"),
    ("Skype", "www.skype.com"),
    ("iTunes", "www.apple.com/itunes"),
];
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
/// What people say when they don't name the app. The first one that is there is taken
const KINDS: &[(&[&str], &[&str])] = &[
    (
        &["code editor", "coding app", "ide", "editor"],
        &[
            "Visual Studio Code",
            "Cursor",
            "Windsurf",
            "PyCharm",
            "IntelliJ IDEA",
            "Visual Studio",
            "Sublime Text",
            "Notepad++",
            "Notepad",
        ],
    ),
    (&["music", "music player", "songs"], &["Spotify", "YouTube Music", "Apple Music", "Media Player"]),
    (&["video player", "movie player"], &["VLC media player", "Media Player", "Movies & TV"]),
    (&["photo editor", "image editor"], &["Adobe Photoshop", "GIMP", "Canva", "Photos", "Paint"]),
    (
        &["video editor", "video editing app"],
        &["Adobe Premiere Pro", "DaVinci Resolve", "CapCut", "Clipchamp", "Microsoft Clipchamp"],
    ),
    (&["notes", "notes app", "note app"], &["Obsidian", "Notion", "OneNote", "Sticky Notes", "Notepad"]),
    (&["text editor"], &["Notepad", "Notepad++"]),
    (&["spreadsheet", "spreadsheets"], &["Excel", "LibreOffice Calc", "Google Sheets"]),
    (&["word processor"], &["Word", "LibreOffice Writer", "Google Docs"]),
    (&["calendar"], &["Google Calendar"]),
    (&["ai", "ai chat"], &["ChatGPT", "Claude", "Gemini"]),
    (&["command line"], &["Terminal", "Windows PowerShell", "Command Prompt"]),
];
/// Parts of Windows that are not in the start menu
const PAGES: &[(&str, &str)] = &[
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
/// Where a search goes on each site
const SEARCHES: &[(&str, &str)] = &[
    ("google", "https://www.google.com/search?q="),
    ("web", "https://www.google.com/search?q="),
    ("internet", "https://www.google.com/search?q="),
    ("youtube", "https://www.youtube.com/results?search_query="),
    ("spotify", "https://open.spotify.com/search/"),
    ("amazon", "https://www.amazon.in/s?k="),
    ("flipkart", "https://www.flipkart.com/search?q="),
    ("wikipedia", "https://en.wikipedia.org/w/index.php?search="),
    ("reddit", "https://www.reddit.com/search/?q="),
    ("github", "https://github.com/search?q="),
    ("google maps", "https://www.google.com/maps/search/"),
    ("maps", "https://www.google.com/maps/search/"),
    ("google images", "https://www.google.com/search?udm=2&q="),
    ("linkedin", "https://www.linkedin.com/search/results/all/?keywords="),
    ("gmail", "https://mail.google.com/mail/#search/"),
    ("google drive", "https://drive.google.com/drive/search?q="),
];
/// What people call an app that has another name
const CALLED: &[(&str, &str)] = &[
    ("vs code", "visual studio code"),
    ("vscode", "visual studio code"),
    ("files", "file explorer"),
    ("cmd", "command prompt"),
    ("calc", "calculator"),
    ("ppt", "powerpoint"),
    ("code", "visual studio code"),
    ("vis code", "visual studio code"),
    ("v s code", "visual studio code"),
    ("vscode editor", "visual studio code"),
    ("edge", "microsoft edge"),
    ("ms edge", "microsoft edge"),
    ("teams", "microsoft teams"),
    ("ms word", "word"),
    ("microsoft word", "word"),
    ("ms excel", "excel"),
    ("microsoft excel", "excel"),
    ("microsoft powerpoint", "powerpoint"),
    ("insta", "instagram"),
    ("yt", "youtube"),
    ("fb", "facebook"),
    ("gpt", "chatgpt"),
    ("wp", "whatsapp"),
    ("explorer", "file explorer"),
    ("windows explorer", "file explorer"),
    ("file manager", "file explorer"),
    ("finder", "file explorer"),
    ("trash", "recycle bin"),
    ("bin", "recycle bin"),
    ("my computer", "this pc"),
    ("computer", "this pc"),
    ("drive", "google drive"),
    ("docs", "google docs"),
    ("sheets", "google sheets"),
    ("slides", "google slides"),
    ("maps", "google maps"),
    ("meet", "google meet"),
    ("classroom", "google classroom"),
    ("google play", "google play store"),
    ("taskmanager", "task manager"),
    ("shell", "windows powershell"),
    ("powershell", "windows powershell"),
    ("console", "terminal"),
    ("snip", "snipping tool"),
    ("clock app", "clock"),
    ("app store", "microsoft store"),
    ("windows store", "microsoft store"),
    ("wi fi", "wifi settings"),
    ("wi fi settings", "wifi settings"),
    ("night light", "night light settings"),
    ("dark mode", "dark mode settings"),
    ("updates", "windows update"),
    ("screenshot tool", "snipping tool"),
];
const BROWSERS: [(&str, &str); 4] = [
    ("Google Chrome", "chrome.exe"),
    ("Brave", "brave.exe"),
    ("Microsoft Edge", "msedge.exe"),
    ("Firefox", "firefox.exe"),
];
const FILLER: &[&str] = &[
    "the",
    "my",
    "a",
    "an",
    "up",
    "app",
    "application",
    "website",
    "site",
    "please",
    "now",
    "me",
    "for",
    "from",
    "of",
];
const FOLDER: &[&str] = &["folder", "directory"];
const FILE: &[&str] = &["file", "document", "pdf", "photo", "picture", "image", "video", "sheet", "presentation"];
/// Files that do something when they are opened are left alone
const PROGRAMS: &[&str] = &[
    "exe",
    "msi",
    "bat",
    "cmd",
    "ps1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "hta",
    "scr",
    "com",
    "pif",
    "reg",
    "jar",
    "msix",
    "appx",
    "appinstaller",
    "scf",
    "cpl",
    "msc",
    "py",
    "pyw",
    "sh",
    "dll",
    "inf",
    "iso",
    "lnk",
    "url",
];

/// Everything that can be opened. `files` are those in the index.
pub fn all(places: Vec<PathBuf>, files: Vec<PathBuf>) -> Vec<Thing> {
    let mut things = apps().unwrap_or_default();
    things.extend(more_apps());
    let site = |(name, at): (&str, &str)| Thing { name: name.into(), place: Place::Site(format!("https://{at}")) };
    things.extend(SITES.iter().copied().map(site));
    things.extend(PAGES.iter().map(|(name, at)| Thing { name: (*name).into(), place: Place::Page((*at).into()) }));
    let mut found = Vec::new();
    for place in places {
        // One step into Downloads and the like, what is deeper comes from the index
        let inside = std::fs::read_dir(&place).into_iter().flatten().flatten().take(3000).map(|e| e.path());
        found.extend(inside);
        found.push(place);
    }
    found.extend(files);
    found.sort();
    found.dedup();
    things.extend(found.into_iter().filter_map(thing));
    things
}

fn thing(path: PathBuf) -> Option<Thing> {
    let name = path.file_name()?.to_string_lossy().to_string();
    if name.starts_with(['.', '~', '$']) {
        return None;
    }
    if path.is_dir() {
        return Some(Thing { name, place: Place::Folder(path) });
    }
    let is_program = |e: &std::ffi::OsStr| PROGRAMS.contains(&e.to_string_lossy().to_lowercase().as_str());
    let is_fine = path.extension().is_some_and(|e| !is_program(e));
    (is_fine && path.exists()).then_some(Thing { name, place: Place::File(path) })
}

/// The apps in the start menu.
fn apps() -> Result<Vec<Thing>> {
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

/// The results of a search on a website that is known here.
pub fn search(what: &str, site: &str) -> Option<Thing> {
    let (name, at) = SEARCHES.iter().find(|(name, _)| *name == site)?;
    let safe = |b: u8| match b {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' => (b as char).to_string(),
        _ => format!("%{b:02X}"),
    };
    let asked: String = what.bytes().map(safe).collect();
    let name = SITES.iter().find(|(n, _)| n.to_lowercase() == *name).map_or("Google", |(n, _)| *n);
    Some(Thing { name: format!("{what} on {name}"), place: Place::Site(format!("{at}{asked}")) })
}

/// Each thing in "chrome, word and paint" on its own.
pub fn parts(said: &str) -> Vec<&str> {
    said.split(" and ").flat_map(|p| p.split(',')).map(str::trim).filter(|p| !p.is_empty()).collect()
}

/// What the user means, one or more things. Nothing if there is no such thing.
pub fn meant(said: &str, things: &[Thing]) -> Vec<Thing> {
    if let Some(one) = best(said, things) {
        return vec![one];
    }
    // "youtube in chrome"
    for beside in [" in ", " on ", " with ", " using "] {
        if let Some((what, browser)) = said.rsplit_once(beside)
            && let (Some(what), Some(browser)) = (best(what, things), best(browser, things))
            && is_browser(&browser)
        {
            return vec![browser, what];
        }
    }
    let parts = parts(said);
    if parts.len() < 2 {
        return Vec::new();
    }
    let bare = |p: &str| {
        let starts = ["then ", "open ", "launch ", "start ", "go to "];
        starts.iter().fold(p.to_string(), |p, s| p.strip_prefix(s).map(String::from).unwrap_or(p))
    };
    parts.iter().map(|p| best(&bare(p), things)).collect::<Option<Vec<_>>>().unwrap_or_default()
}

fn best(said: &str, things: &[Thing]) -> Option<Thing> {
    let said = said.to_lowercase().replace(" dot ", ".");
    let said = said.trim_matches(|c: char| !c.is_alphanumeric());
    let asked: Vec<String> = words(said);
    // "File Explorer" is an app, not a file
    let whole: String = asked.iter().filter(|w| !FILLER.contains(&w.as_str())).cloned().collect();
    let is_whole = |t: &&Thing| matches!(t.place, Place::App(_)) && words(&t.name).concat() == whole;
    if let Some(app) = things.iter().find(is_whole) {
        return Some(app.clone());
    }
    let wants = |kinds: &[&str]| asked.iter().any(|w| kinds.contains(&w.as_str()));
    let (folder, file) = (wants(FOLDER), wants(FILE));
    let is_extra = |w: &str| FILLER.contains(&w) || FOLDER.contains(&w) || FILE.contains(&w);
    let mut bare: Vec<String> = asked.iter().filter(|w| !is_extra(w)).cloned().collect();
    if bare.is_empty() {
        bare = asked;
    }
    let kind = bare.join(" ");
    if let Some((_, names)) = KINDS.iter().find(|(kinds, _)| kinds.contains(&kind.as_str())) {
        // A site only if no app is there
        let there = |t: &&Thing, name: &str, app: bool| t.name == name && matches!(t.place, Place::App(_)) == app;
        let find = |app| names.iter().find_map(|name| things.iter().find(|t| there(t, name, app)));
        if let Some(found) = find(true).or_else(|| find(false)) {
            return Some(found.clone());
        }
    }
    if let Some((_, name)) = CALLED.iter().find(|(called, _)| *called == bare.join(" ")) {
        bare = words(name);
    }
    let rated = things.iter().filter_map(|thing| {
        let likes = match thing.place {
            Place::App(_) if !folder && !file => 6,
            // A bare "chrome.exe" only counts if there is no app or site for it
            Place::Program(ref path) if !folder && !file => {
                if path.is_absolute() {
                    5
                } else {
                    -12
                }
            }
            Place::Site(_) if !folder && !file => 4,
            Place::Page(_) if !folder && !file => 3,
            Place::Folder(_) if !file => 2,
            Place::File(_) if !folder => 0,
            _ => return None,
        };
        let score = score(&bare, &thing.name, !matches!(thing.place, Place::Folder(_) | Place::File(_)))?;
        Some((score + likes, std::cmp::Reverse(thing.name.chars().count()), thing))
    });
    let best = rated.max_by_key(|(score, length, _)| (*score, *length)).map(|(_, _, thing)| thing.clone());
    best.or_else(|| address(said)).or_else(|| elsewhere(&bare))
}

/// The website of a known app that this computer doesn't have.
fn elsewhere(asked: &[String]) -> Option<Thing> {
    let rated = ELSEWHERE.iter().filter_map(|known| Some((score(asked, known.0, true)?, known)));
    let (_, (name, at)) = rated.max_by_key(|(score, _)| *score)?;
    Some(Thing { name: (*name).into(), place: Place::Site(format!("https://{at}")) })
}

/// If its website was found, but the app itself is not on this computer.
pub fn is_missing(thing: &Thing) -> bool {
    let is_it = |(name, at): &(&str, &str)| *name == thing.name && thing.place == Place::Site(format!("https://{at}"));
    ELSEWHERE.iter().any(|known| is_it(known))
}

/// How well a name fits, up to 100. Speech can be off by a letter.
fn score(asked: &[String], name: &str, by_sound: bool) -> Option<i32> {
    let there = words(name);
    if asked.is_empty() || there.is_empty() {
        return None;
    }
    let (whole, full) = (asked.concat(), there.concat());
    if whole == full {
        return Some(100);
    }
    let extra = (there.len().saturating_sub(asked.len()) as i32 * 3).min(30);
    if asked.iter().all(|a| there.iter().any(|t| t == a || a.chars().count() > 3 && t.starts_with(a.as_str()))) {
        return Some(90 - extra);
    }
    if !by_sound {
        return None;
    }
    if is_close(&whole, &full) {
        return Some(82);
    }
    asked.iter().all(|a| there.iter().any(|t| is_close(a, t))).then_some(75 - extra)
}

fn is_close(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let allowed = match a.len().min(b.len()) {
        0..5 => 0,
        5..9 => 1,
        _ => 2,
    };
    if a.len().abs_diff(b.len()) > allowed {
        return false;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let change = corner + usize::from(x != y);
            corner = row[j + 1];
            row[j + 1] = change.min(row[j] + 1).min(corner + 1);
        }
    }
    row[b.len()] <= allowed
}

/// "github.com" the way it is written or said.
fn address(said: &str) -> Option<Thing> {
    const ENDS: &[&str] =
        &["com", "org", "net", "in", "io", "ai", "dev", "app", "co", "edu", "gov", "uk", "me", "tv", "so"];
    let host = said.strip_prefix("https://").unwrap_or(said);
    let is_name = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let parts: Vec<&str> = host.split('.').collect();
    let is_site = parts.len() > 1 && parts.iter().all(|p| is_name(p)) && ENDS.contains(parts.last()?);
    is_site.then(|| Thing { name: host.into(), place: Place::Site(format!("https://{host}")) })
}

fn browser(thing: &Thing) -> Option<&'static str> {
    BROWSERS.iter().find(|(name, _)| *name == thing.name).map(|(_, program)| *program)
}

fn is_browser(thing: &Thing) -> bool {
    browser(thing).is_some()
}

/// Opens them, on a certain monitor if there is one. False if they had to stay somewhere else.
pub fn open(things: &[Thing], monitor: Option<&Monitor>) -> Result<bool> {
    // A website goes into the browser that was named with it
    let named = things.iter().find_map(browser).filter(|_| things.iter().any(|t| matches!(t.place, Place::Site(_))));
    let mut is_there = true;
    for thing in things {
        if named.is_some() && is_browser(thing) {
            continue;
        }
        let before = monitor.map(|_| monitors::before());
        let opened = match &thing.place {
            Place::Site(url) => {
                let program = named.or_else(|| monitor.and_then(|_| default_browser()));
                match (program, monitor) {
                    // Its own window, so the other tabs stay where they are
                    (Some(program), Some(_)) => run(program, Some(&format!("--new-window {url}"))),
                    (Some(program), None) => run(program, Some(url)),
                    (None, _) => run(url, None),
                }
            }
            Place::App(id) => run(&format!("shell:AppsFolder\\{id}"), None),
            Place::Page(at) => run(at, None),
            Place::Program(path) | Place::Folder(path) | Place::File(path) => run(&path.to_string_lossy(), None),
        };
        if !opened {
            bail!("Windows couldn't open {}", thing.name);
        }
        if let (Some(before), Some(monitor)) = (before, monitor) {
            is_there &= monitors::bring(&before, &short_name(thing), monitor);
        }
    }
    Ok(is_there)
}

fn default_browser() -> Option<&'static str> {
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
    super::windows::let_others_to_front();
    unsafe { ShellExecuteW(None, w!("open"), &what, with, None, SW_SHOWNORMAL).0 as isize > 32 }
}

/// The name without its ending.
pub fn short_name(thing: &Thing) -> String {
    match &thing.place {
        Place::File(path) => {
            Path::new(path).file_stem().map_or(thing.name.clone(), |n| n.to_string_lossy().to_string())
        }
        _ => thing.name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_found() {
        let app = |name: &str| Thing { name: name.into(), place: Place::App(name.into()) };
        let file = |name: &str| Thing { name: name.into(), place: Place::File(name.into()) };
        let folder = |name: &str| Thing { name: name.into(), place: Place::Folder(name.into()) };
        let mut things = all(Vec::new(), Vec::new());
        things.retain(|t| matches!(t.place, Place::Site(_) | Place::Page(_)));
        things
            .extend(["Google Chrome", "Brave", "WhatsApp", "Discord", "File Explorer", "Visual Studio Code"].map(app));
        things.extend(
            ["Visual Studio Installer", "Word", "Settings", "ChatGPT", "Paint", "Outlook (classic)", "Outlook"]
                .map(app),
        );
        things.extend([file("Rent_Agreement_Indiranagar.pdf"), file("Chrome settings.txt"), file("Word list.docx")]);
        things.extend([folder("Downloads"), folder("Invoices 2026")]);
        for (said, wanted) in [
            ("chrome", "Google Chrome"),
            ("Chrome.", "Google Chrome"),
            ("google chrome", "Google Chrome"),
            ("crome", "Google Chrome"),
            ("whats app", "WhatsApp"),
            ("what's app", "WhatsApp"),
            ("discord app", "Discord"),
            ("vs code", "Visual Studio Code"),
            ("word", "Word"),
            ("my explorer", "File Explorer"),
            ("file explorer", "File Explorer"),
            ("my files", "File Explorer"),
            ("outlook", "Outlook"),
            ("settings", "Settings"),
            ("youtube", "YouTube"),
            ("you tube", "YouTube"),
            ("chat gpt", "ChatGPT"),
            ("my emails", "emails"),
            ("google", "Google"),
            ("github dot com", "github.com"),
            ("my downloads", "Downloads"),
            ("the downloads folder", "Downloads"),
            ("the rent agreement", "Rent_Agreement_Indiranagar.pdf"),
            ("the invoices folder", "Invoices 2026"),
            ("youtube in chrome", "Google Chrome, YouTube"),
            ("whatsapp and discord", "WhatsApp, Discord"),
            ("chrome and go to youtube", "Google Chrome, YouTube"),
            ("bluetooth settings", "Bluetooth settings"),
            ("the wi-fi", "Wifi settings"),
            ("recycle bin", "Recycle Bin"),
            ("trash", "Recycle Bin"),
            ("explorer", "File Explorer"),
            ("google drive", "Google Drive"),
            ("chrome, paint and youtube", "Google Chrome, Paint, YouTube"),
            ("the door", ""),
            ("photoshop", "Adobe Photoshop"),
            ("adobe photoshop", "Adobe Photoshop"),
            ("my code editor", "Visual Studio Code"),
            ("some music", ""),
            ("music", "Spotify"),
        ] {
            let found: Vec<String> = meant(said, &things).into_iter().map(|t| t.name).collect();
            assert_eq!(found.join(", "), wanted, "{said}");
        }
        assert!(matches!(meant("chatgpt", &things)[0].place, Place::App(_)));
        things.extend(
            ["chrome", "oddtool"].map(|n| Thing { name: n.into(), place: Place::Program(format!("{n}.exe").into()) }),
        );
        assert_eq!(meant("chrome", &things)[0].name, "Google Chrome");
        assert_eq!(meant("oddtool", &things)[0].name, "oddtool");
        let found = search("lo-fi & rain", "youtube").unwrap();
        assert_eq!(found.name, "lo-fi & rain on YouTube");
        assert_eq!(found.place, Place::Site("https://www.youtube.com/results?search_query=lo-fi%20%26%20rain".into()));
        assert!(search("the invoice", "my folder").is_none());
    }

    /// Finds things on this computer, but opens nothing. MAGIC_OPEN has what to look for with | between.
    #[test]
    #[ignore = "looks at the apps of this computer"]
    fn apps_of_this_computer_are_found() {
        let start = std::time::Instant::now();
        let things = all(Vec::new(), Vec::new());
        println!("{} in {:.0?}", things.len(), start.elapsed());
        for said in std::env::var("MAGIC_OPEN").unwrap().split('|') {
            println!("{said} -> {:?}", meant(said, &things));
        }
    }
}
