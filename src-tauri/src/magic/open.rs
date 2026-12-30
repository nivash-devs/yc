//! Opens what the user names, an app, a website, a folder or a file.
use super::monitors::{self, Monitor};
use crate::search::words;
use anyhow::{Result, bail};
use std::path::{Path, PathBuf};
#[cfg_attr(windows, path = "open_windows.rs")]
#[cfg_attr(target_os = "macos", path = "open_mac.rs")]
mod system;
use system::{BROWSERS, CALLED_HERE, PAGES, start};

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// The name the system has for it, or where it is
    App(String),
    Site(String),
    Folder(PathBuf),
    File(PathBuf),
    /// A program or a link to one, not from the start menu
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Program(PathBuf),
    /// A page of the system settings and the like
    Page(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Thing {
    pub name: String,
    pub place: Place,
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
/// More websites. Their names only count if they are said exactly, "crome" is Chrome and not a shop
const MORE: &[(&str, &str)] = &[
    ("Steam", "store.steampowered.com"),
    ("Roblox", "www.roblox.com"),
    ("The Verge", "www.theverge.com"),
    ("BBC", "www.bbc.com"),
    ("CNN", "edition.cnn.com"),
    ("NDTV", "www.ndtv.com"),
    ("Times of India", "timesofindia.indiatimes.com"),
    ("The Hindu", "www.thehindu.com"),
    ("Indian Express", "indianexpress.com"),
    ("Hindustan Times", "www.hindustantimes.com"),
    ("New York Times", "www.nytimes.com"),
    ("The Guardian", "www.theguardian.com"),
    ("Reuters", "www.reuters.com"),
    ("Bloomberg", "www.bloomberg.com"),
    ("Forbes", "www.forbes.com"),
    ("TechCrunch", "techcrunch.com"),
    ("Ars Technica", "arstechnica.com"),
    ("Wired", "www.wired.com"),
    ("Moneycontrol", "www.moneycontrol.com"),
    ("ESPN", "www.espn.com"),
    ("ESPNcricinfo", "www.espncricinfo.com"),
    ("Cricinfo", "www.espncricinfo.com"),
    ("IMDb", "www.imdb.com"),
    ("Rotten Tomatoes", "www.rottentomatoes.com"),
    ("BookMyShow", "in.bookmyshow.com"),
    ("SoundCloud", "soundcloud.com"),
    ("Vimeo", "vimeo.com"),
    ("Wikihow", "www.wikihow.com"),
    ("WebMD", "www.webmd.com"),
    ("Britannica", "www.britannica.com"),
    ("Coursera", "www.coursera.org"),
    ("Udemy", "www.udemy.com"),
    ("LeetCode", "leetcode.com"),
    ("Kaggle", "www.kaggle.com"),
    ("Hugging Face", "huggingface.co"),
    ("MDN", "developer.mozilla.org"),
    ("W3Schools", "www.w3schools.com"),
    ("GeeksforGeeks", "www.geeksforgeeks.org"),
    ("npm", "www.npmjs.com"),
    ("PyPI", "pypi.org"),
    ("arXiv", "arxiv.org"),
    ("Walmart", "www.walmart.com"),
    ("Best Buy", "www.bestbuy.com"),
    ("Etsy", "www.etsy.com"),
    ("AliExpress", "www.aliexpress.com"),
    ("IKEA", "www.ikea.com"),
    ("Decathlon", "www.decathlon.in"),
    ("Croma", "www.croma.com"),
    ("Meesho", "www.meesho.com"),
    ("Ajio", "www.ajio.com"),
    ("Nykaa", "www.nykaa.com"),
    ("BigBasket", "www.bigbasket.com"),
    ("Blinkit", "blinkit.com"),
    ("Zepto", "www.zepto.com"),
    ("OLX", "www.olx.in"),
    ("IndiaMART", "www.indiamart.com"),
    ("Booking.com", "www.booking.com"),
    ("Airbnb", "www.airbnb.com"),
    ("Agoda", "www.agoda.com"),
    ("Tripadvisor", "www.tripadvisor.com"),
    ("Skyscanner", "www.skyscanner.com"),
    ("Goibibo", "www.goibibo.com"),
    ("Naukri", "www.naukri.com"),
    ("Indeed", "www.indeed.com"),
    ("Glassdoor", "www.glassdoor.com"),
    ("Crunchbase", "www.crunchbase.com"),
    ("Fandom", "www.fandom.com"),
    ("Goodreads", "www.goodreads.com"),
    ("Lichess", "lichess.org"),
    ("Apple", "www.apple.com"),
    ("Samsung", "www.samsung.com"),
    ("Nike", "www.nike.com"),
    ("Adidas", "www.adidas.co.in"),
    ("NASA", "www.nasa.gov"),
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
    ("drive", "google drive"),
    ("docs", "google docs"),
    ("sheets", "google sheets"),
    ("slides", "google slides"),
    ("maps", "google maps"),
    ("meet", "google meet"),
    ("classroom", "google classroom"),
    ("google play", "google play store"),
    ("console", "terminal"),
    ("clock app", "clock"),
    ("wi fi", "wifi settings"),
    ("wi fi settings", "wifi settings"),
    ("night light", "night light settings"),
    ("dark mode", "dark mode settings"),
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
    "app",
    "command",
    "tool",
    "scpt",
    "applescript",
    "workflow",
    "action",
    "pkg",
    "mpkg",
    "dmg",
    "terminal",
    "webloc",
    "inetloc",
    "fileloc",
];

/// Everything that can be opened. `files` are those in the index.
pub fn all(places: Vec<PathBuf>, files: Vec<PathBuf>) -> Vec<Thing> {
    let mut things = system::apps();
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
    // On a Mac an app is a folder
    if path.is_dir() && path.extension().is_none_or(|e| e != "app") {
        return Some(Thing { name, place: Place::Folder(path) });
    }
    let is_program = |e: &std::ffi::OsStr| PROGRAMS.contains(&e.to_string_lossy().to_lowercase().as_str());
    let is_fine = path.extension().is_some_and(|e| !is_program(e));
    (is_fine && path.exists()).then_some(Thing { name, place: Place::File(path) })
}

/// Words the way they stand in an address.
pub fn in_address(what: &str) -> String {
    let safe = |b: u8| match b {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' => (b as char).to_string(),
        _ => format!("%{b:02X}"),
    };
    what.bytes().map(safe).collect()
}

/// The results of a search on a website that is known here.
pub fn search(what: &str, site: &str) -> Option<Thing> {
    let (name, at) = SEARCHES.iter().find(|(name, _)| *name == site)?;
    let asked = in_address(what);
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
    // "The thing I use for spreadsheets"
    let is_told = ["the thing", "the app", "an app", "the program", "something", "whatever"].iter().any(|s| said.starts_with(s));
    if let Some((_, use_of)) = said.rsplit_once(" for ").filter(|_| is_told) {
        return best(use_of, things).into_iter().collect();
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
    if let Some((_, name)) = CALLED_HERE.iter().chain(CALLED).find(|(called, _)| *called == bare.join(" ")) {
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

/// The address of a website by its name, if it is a known one or an address already.
pub fn site(name: &str) -> Option<String> {
    let site = |(name, at): (&str, &str)| Thing { name: name.into(), place: Place::Site(format!("https://{at}")) };
    let all: Vec<Thing> = SITES.iter().chain(MORE).chain(ELSEWHERE).copied().map(site).collect();
    let lower = name.trim().to_lowercase();
    if let Some(found) = address(name.trim()) {
        return match found.place {
            Place::Site(url) => Some(url),
            _ => None,
        };
    }
    let asked = words(CALLED.iter().find(|(called, _)| *called == lower).map_or(lower.as_str(), |(_, name)| name));
    // Close is not enough here, "the shelf" is no website
    let found = all.into_iter().find(|t| words(&t.name).concat() == asked.concat())?;
    match found.place {
        Place::Site(url) => Some(url),
        _ => None,
    }
}

/// A website people name without saying that it is one. "On medium heat" and "in threads" aren't.
pub fn is_known(name: &str) -> bool {
    const WORDS: &[&str] = &["x", "medium", "threads", "browser", "zoom", "tally", "code", "notion", "apple", "samsung", "nike", "adidas", "indeed", "wired", "nasa"];
    let name = words(name);
    !WORDS.contains(&name.concat().as_str()) && SITES.iter().chain(MORE).any(|(site, _)| words(site).concat() == name.concat())
}

/// If its website was found, but the app itself is not on this computer.
pub fn is_missing(thing: &Thing) -> bool {
    let is_it = |(name, at): &(&str, &str)| *name == thing.name && thing.place == Place::Site(format!("https://{at}"));
    ELSEWHERE.iter().any(|known| is_it(known))
}

/// How well a name fits, up to 100. Speech can be off by a letter.
pub fn score(asked: &[String], name: &str, by_sound: bool) -> Option<i32> {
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
pub fn address(said: &str) -> Option<Thing> {
    const ENDS: &[&str] =
        &["com", "org", "net", "in", "io", "ai", "dev", "app", "co", "edu", "gov", "uk", "me", "tv", "so", "info", "xyz", "gg",
          "news", "shop", "store", "us", "ca", "de", "fr", "jp", "au", "eu", "int", "nl", "vn", "sg", "ly", "fm", "cc", "tech", "cloud"];
    let bare = said.strip_prefix("https://").or(said.strip_prefix("http://")).unwrap_or(said);
    // What comes after the name of the site can be written in any way
    let (host, path) = bare.split_at(bare.find('/').unwrap_or(bare.len()));
    let host = &*host.to_lowercase();
    if path.contains(char::is_whitespace) {
        return None;
    }
    let is_name = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let parts: Vec<&str> = host.split('.').collect();
    let is_site = parts.len() > 1 && parts.iter().all(|p| is_name(p)) && ENDS.contains(parts.last()?);
    is_site.then(|| Thing { name: host.into(), place: Place::Site(format!("https://{host}{path}")) })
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
        #[cfg(windows)]
        let was_open = matches!(thing.place, Place::App(_)) && monitor.is_none() && system::window_of(&thing.name).is_some();
        let opened = match &thing.place {
            Place::Site(url) => {
                let program = named.or_else(|| monitor.and_then(|_| system::default_browser()));
                match (program, monitor) {
                    // Its own window, so the other tabs stay where they are
                    (Some(program), Some(_)) => system::browse(program, url, true),
                    (Some(program), None) => system::browse(program, url, false),
                    (None, _) => start(url),
                }
            }
            Place::App(id) => system::start_app(id),
            Place::Page(at) => start(at),
            Place::Program(path) | Place::Folder(path) | Place::File(path) => start(&path.to_string_lossy()),
        };
        if !opened {
            bail!("I couldn't open {}", thing.name);
        }
        #[cfg(windows)]
        if was_open {
            system::bring_back(&thing.name);
        }
        if let (Some(before), Some(monitor)) = (before, monitor) {
            is_there &= monitors::bring(&before, &short_name(thing), monitor);
        }
    }
    Ok(is_there)
}

/// The app with exactly this name among those that are installed. "Microsoft Teams" is Teams.
pub fn installed(name: &str, apps: &[Thing]) -> Option<Thing> {
    let bare = |text: &str| text.to_lowercase().replace("microsoft ", "").replace(" desktop", "");
    apps.iter().find(|t| bare(&t.name) == bare(name)).cloned()
}

pub fn programs() -> Vec<Thing> {
    system::apps()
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
    fn only_the_app_itself_is_installed() {
        let app = |name: &str| Thing { name: name.into(), place: Place::App(name.into()) };
        let apps = [app("Slack Helper"), app("Microsoft Teams"), app("Slack"), app("Telegram Desktop")];
        let found = |name: &str| installed(name, &apps).map(|t| t.name);
        assert_eq!(found("Slack").as_deref(), Some("Slack"));
        assert_eq!(found("Teams").as_deref(), Some("Microsoft Teams"));
        assert_eq!(found("Telegram").as_deref(), Some("Telegram Desktop"));
        assert_eq!(found("Signal"), None);
    }

    #[test]
    #[cfg(windows)]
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
            ("the thing i use for music", "Spotify"),
            ("something for the door", ""),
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
