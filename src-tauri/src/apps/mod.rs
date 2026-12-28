//! Reads chat and mail apps the way a person does, from what their window shows. No login, no password, and nothing
//! here can send anything.
pub mod files;
pub mod mail;
pub mod marked;
pub mod node;
pub mod reader;
pub mod system;
pub mod times;
pub mod whatsapp;

use crate::messages::{Message, Talk};
use node::{Area, View};

/// How an app is read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    /// Opens one chat after the other while the user is away
    Opens,
    /// Only keeps what the user has on the screen. These apps close accounts that click and scroll by themselves.
    Watches,
}

pub struct App {
    pub name: &'static str,
    pub way: Way,
    /// Words a chat of it can be asked for with
    programs: &'static [&'static str],
    /// How the title of its page in a browser ends or starts
    pages: &'static [&'static str],
    /// Where its website is, if it is read in the browser
    pub site: Option<&'static str>,
    pub is_mail: bool,
    /// Read from its real window, not only from made-up ones
    pub is_tested: bool,
}

pub const APPS: &[App] = &[
    App {
        name: "WhatsApp",
        way: Way::Opens,
        programs: &["whatsapp"],
        pages: &["whatsapp"],
        site: Some("https://web.whatsapp.com"),
        is_mail: false,
        is_tested: true,
    },
    App {
        name: "Gmail",
        way: Way::Opens,
        programs: &[],
        pages: &["gmail"],
        site: Some("https://mail.google.com"),
        is_mail: true,
        is_tested: true,
    },
    App {
        name: "Outlook",
        way: Way::Opens,
        programs: &["olk", "outlook"],
        pages: &["outlook"],
        site: Some("https://outlook.live.com/mail"),
        is_mail: true,
        is_tested: true,
    },
    App {
        name: "Teams",
        way: Way::Opens,
        programs: &["ms-teams", "teams", "microsoft teams"],
        pages: &["microsoft teams"],
        site: Some("https://teams.microsoft.com"),
        is_mail: false,
        is_tested: false,
    },
    App {
        name: "Slack",
        way: Way::Opens,
        programs: &["slack"],
        pages: &["slack"],
        site: Some("https://app.slack.com/client"),
        is_mail: false,
        is_tested: true,
    },
    App {
        name: "Telegram",
        way: Way::Opens,
        programs: &["telegram"],
        pages: &["telegram web", "telegram"],
        site: Some("https://web.telegram.org/a"),
        is_mail: false,
        is_tested: false,
    },
    App {
        name: "Discord",
        way: Way::Watches,
        programs: &["discord", "discordptb", "discordcanary"],
        pages: &["discord"],
        site: Some("https://discord.com/channels/@me"),
        is_mail: false,
        is_tested: true,
    },
    App {
        name: "Instagram",
        way: Way::Watches,
        programs: &["instagram"],
        pages: &["instagram"],
        site: Some("https://www.instagram.com/direct/inbox"),
        is_mail: false,
        is_tested: false,
    },
    // Only on a Mac, where every iPhone message is too
    App {
        name: "Messages",
        way: Way::Opens,
        programs: &["messages"],
        pages: &[],
        site: None,
        is_mail: false,
        is_tested: true,
    },
    App {
        name: "Signal",
        way: Way::Watches,
        programs: &["signal"],
        pages: &[],
        site: None,
        is_mail: false,
        is_tested: false,
    },
];

const BROWSERS: &[&str] =
    &["chrome", "brave", "msedge", "firefox", "opera", "vivaldi", "arc", "google chrome", "brave browser", "microsoft edge", "safari"];

pub fn by_name(name: &str) -> Option<&'static App> {
    APPS.iter().find(|a| a.name.eq_ignore_ascii_case(name))
}

impl App {
    /// If it exists for this system at all.
    pub fn is_here(&self) -> bool {
        self.name != "Messages" || cfg!(target_os = "macos")
    }
}

/// Which app a window belongs to, by its program and its title. Browsers show many apps, one at a time.
pub fn app_of(program: &str, title: &str) -> Option<&'static App> {
    let program = program.to_lowercase();
    let program = program.trim_end_matches(".exe").trim_end_matches(".root");
    if !BROWSERS.contains(&program) {
        return APPS.iter().find(|a| a.programs.contains(&program));
    }
    let title = page_title(title).to_lowercase();
    // "(3) WhatsApp", "Inbox (4) - me@gmail.com - Gmail", "general (Channel) - Falcon - Slack", "Instagram • Chats"
    let mut title = title.as_str();
    if let Some((count, rest)) = title.strip_prefix('(').and_then(|t| t.split_once(')'))
        && count.chars().all(|c| c.is_ascii_digit() || c == '+')
    {
        title = rest;
    }
    let title = title.replace(['|', '\u{2022}', '\u{2013}'], "-");
    let is_part = |page: &str| title.split('-').any(|part| part.trim() == page);
    APPS.iter().find(|a| a.pages.iter().any(|p| is_part(p)))
}

/// The title of a browser window without the name of the browser.
fn page_title(title: &str) -> &str {
    const ENDS: &[&str] = &[
        " - Google Chrome",
        " - Brave",
        " - Microsoft\u{200b} Edge",
        " - Microsoft Edge",
        " \u{2014} Mozilla Firefox",
        " - Opera",
        " - Vivaldi",
    ];
    ENDS.iter().find_map(|end| title.strip_suffix(end)).unwrap_or(title)
}

/// The chat or mail that is open right now.
#[derive(Clone, Debug, Default)]
pub struct Open {
    pub talk: Talk,
    /// Oldest first
    pub messages: Vec<Message>,
    /// Where they can be seen, for scrolling
    pub area: Area,
    /// Where the oldest of them starts, which can be far over the part that is seen
    pub top: i32,
    /// Who is signed in, as far as the window shows it. The name on their messages comes first.
    pub user: Vec<String>,
}

/// A chat in the list of an app.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// What the app itself knows the chat by, or empty
    pub id: String,
    pub title: String,
    /// Opening it would tell the other side that it was read
    pub unread: bool,
    pub quiet: bool,
    /// The newest message as the list shows it
    pub newest: Option<Message>,
    /// When something happened in it, or when that day began if the list only shows the day
    pub last: i64,
    pub is_group: bool,
    pub area: Area,
    /// Scrolled out of sight, so nobody could click it
    pub is_hidden: bool,
    /// Where the picture of the person or group stands
    pub face: Option<Area>,
    /// Its place in the view, to click it
    pub at: usize,
}

#[derive(Clone, Debug, Default)]
pub struct List {
    pub entries: Vec<Entry>,
    pub area: Area,
}

/// The chat that is open in an app, if one is.
pub fn open_chat(app: &App, view: &View, title: &str) -> Option<Open> {
    let mut open = match app.name {
        "WhatsApp" => whatsapp::open_chat(view, times::today())?,
        _ if app.is_mail => mail::open_mail(app.name, view, title)?,
        _ => marked::open_chat(app.name, view, page_title(title))?,
    };
    open.talk.app = app.name.into();
    open.talk.title = open.talk.title.trim().to_string();
    // A chat can be called by an emoji alone
    let is_name = |c: char| !c.is_whitespace() && !c.is_ascii_punctuation();
    open.talk.title.contains(is_name).then_some(open)
}

/// What stands in the chat a window shows, for a reply. Nothing if it is no chat app. Here a place that is not kept,
/// like a channel of a server, counts too, because the user asked for it.
pub fn chat_in(window: isize) -> Option<(bool, Vec<Message>)> {
    let window = system::window(window)?;
    let app = app_of(&window.program, &window.title).filter(|a| !a.is_mail)?;
    let Ok(shot) = system::snapshot(window.id) else { return Some((true, Vec::new())) };
    if let Some(found) = from_files(app, &shot.view) {
        return Some(found);
    }
    let open = open_chat(app, &shot.view, &window.title).or_else(|| marked::any_place(app.name, &shot.view));
    Some(open.map_or((true, Vec::new()), |open| (open.talk.direct, open.messages)))
}

/// The same from the app's own database, which knows exactly who wrote what.
fn from_files(app: &App, view: &View) -> Option<(bool, Vec<Message>)> {
    let source = files::Source::of(app.name).filter(|s| s.may_read())?;
    let scratch = std::env::temp_dir().join(format!("entopia-{}", std::process::id()));
    let reading = source.open(&scratch).ok()?;
    let texts: Vec<&str> = view.0.iter().map(|n| n.name.as_str()).filter(|n| !n.trim().is_empty()).collect();
    let shown = reading.shown(&texts);
    files::Source::close(reading, &scratch);
    shown.ok()?.map(|(chat, messages)| (chat.talk.direct, messages))
}

/// The chats an app lists on the side.
pub fn list(app: &App, view: &View) -> Option<List> {
    let list = match app.name {
        "WhatsApp" => whatsapp::list(view, times::today())?,
        _ if app.is_mail => mail::list(app.name, view)?,
        _ => marked::list(app.name, view)?,
    };
    (!list.entries.is_empty()).then_some(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_recognised() {
        let name = |program: &str, title: &str| app_of(program, title).map(|a| a.name);
        assert_eq!(name("WhatsApp.Root.exe", "WhatsApp"), Some("WhatsApp"));
        assert_eq!(name("ms-teams.exe", "Chat | Riya | Microsoft Teams"), Some("Teams"));
        assert_eq!(name("Discord.exe", "@riya - Discord"), Some("Discord"));
        assert_eq!(name("brave.exe", "(12) WhatsApp - Brave"), Some("WhatsApp"));
        assert_eq!(name("chrome.exe", "Inbox (4) - arvind@falconbooks.example - Gmail - Google Chrome"), Some("Gmail"));
        assert_eq!(name("chrome.exe", "general (Channel) - Falcon - Slack - Google Chrome"), Some("Slack"));
        assert_eq!(name("chrome.exe", "Chat | Riya Sen | Microsoft Teams - Google Chrome"), Some("Teams"));
        assert_eq!(name("chrome.exe", "Instagram \u{2022} Chats - Google Chrome"), Some("Instagram"));
        assert_eq!(name("chrome.exe", "Mail - Arvind - Outlook - Google Chrome"), Some("Outlook"));
        assert_eq!(name("chrome.exe", "How to quit WhatsApp for good - Google Chrome"), None);
        assert_eq!(name("Code.exe", "whatsapp.rs - Visual Studio Code"), None);
    }
}
