//! What the user wants when they say or type something. The usual ways to ask are known here, so nothing has to be
//! thought about before the work starts.
use crate::replies::is_question;

#[derive(Debug, PartialEq)]
pub enum Order {
    Reply,
    /// What is on the screen
    Summary,
    Correct,
    /// The newest mails
    Mails,
    /// The newest chats, of one app if it is named
    Chats(Option<&'static str>),
    /// Something certain in the mails, like a bill
    AskMails,
    /// Something certain in the chats, like a meeting
    AskChats(Option<&'static str>),
    /// Something to look up in the files
    Question,
    /// Something to write or to change
    Write,
}

/// How something starts, to tell where the next order begins
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Open,
    Look,
    Ask,
    Write,
}

const APPS: [(&str, &str); 8] = [
    ("whatsapp", "WhatsApp"),
    ("discord", "Discord"),
    ("instagram", "Instagram"),
    ("telegram", "Telegram"),
    ("signal", "Signal"),
    ("slack", "Slack"),
    ("messenger", "Messenger"),
    ("linkedin", "LinkedIn"),
];
const MAILS: &[&str] = &["email", "emails", "mail", "mails", "inbox", "gmail"];
const CHATS: &[&str] = &["message", "messages", "chats", "texts", "dms"];
const NEW: &[&str] =
    &["recent", "latest", "new", "newest", "last", "unread", "today", "today's", "missed", "my", "any"];
/// Someone who starts like this wants a text, not news
const WRITING: &[&str] = &[
    "write",
    "reply",
    "answer",
    "draft",
    "send",
    "rephrase",
    "rewrite",
    "make",
    "fix",
    "correct",
    "change",
    "tell her",
    "tell him",
    "tell them",
    "ask",
    "say",
    "translate",
    "shorten",
    "thank",
    "invite",
];
const LOOK_UP: &[&str] =
    &["tell me", "show me", "find", "search", "look up", "remind me", "explain", "give me", "check", "list"];
/// Words that say nothing about what is looked for
const PLAIN: &[&str] = &[
    "a",
    "about",
    "all",
    "and",
    "any",
    "anything",
    "app",
    "are",
    "chat",
    "check",
    "could",
    "did",
    "do",
    "everything",
    "for",
    "from",
    "get",
    "give",
    "go",
    "going",
    "got",
    "had",
    "happened",
    "happening",
    "has",
    "have",
    "i",
    "important",
    "in",
    "is",
    "it",
    "latest",
    "last",
    "list",
    "look",
    "me",
    "miss",
    "missed",
    "my",
    "new",
    "news",
    "newest",
    "of",
    "on",
    "or",
    "please",
    "quick",
    "read",
    "recap",
    "recent",
    "recently",
    "say",
    "show",
    "sum",
    "summarise",
    "summarize",
    "summary",
    "tell",
    "that",
    "the",
    "there",
    "there's",
    "these",
    "this",
    "through",
    "to",
    "today",
    "today's",
    "unread",
    "up",
    "was",
    "were",
    "what",
    "what's",
    "whats",
    "which",
    "who",
    "yesterday",
    "you",
    "your",
    "some",
    "just",
    "now",
    "right",
    "wrote",
    "written",
    "come",
    "came",
    "received",
    "waiting",
    "answer",
    "reply",
    "needs",
    "need",
    "wants",
    "still",
    "group",
    "groups",
    "one",
    "ones",
    "been",
    "out",
    "whatever",
];
const QUESTIONS: &[&str] = &[
    "what",
    "what's",
    "whats",
    "when",
    "when's",
    "where",
    "where's",
    "who",
    "who's",
    "which",
    "why",
    "how",
    "is there",
    "are there",
    "do i have",
    "did i",
    "did anyone",
    "did someone",
    "any",
    "is anyone",
    "has anyone",
];
/// Said out of politeness or habit
const POLITE: &[&str] = &[
    "hey",
    "hi",
    "ok",
    "okay",
    "so",
    "um",
    "uh",
    "please",
    "just",
    "can you",
    "could you",
    "would you",
    "will you",
    "i want you to",
    "i need you to",
    "jarvis",
    "local search",
    "ardent",
    "quickly",
    "now",
];

/// What to open, and if that is surely what the user wants. "Start the mail with hello" is not about opening.
pub fn to_open(said: &str) -> Option<(String, bool)> {
    let lower = said.to_lowercase().replace('’', "'");
    let bare = without_politeness(lower.trim().trim_end_matches(['.', '!', '?']));
    let after = |verbs: &[&str]| {
        let verb = verbs.iter().find(|v| starts_with(bare, v))?;
        let what = bare[verb.len()..].trim_matches(|c: char| c.is_whitespace() || c == ',');
        (!what.is_empty()).then(|| what.to_string())
    };
    let sure = after(&["open up", "open", "launch"]).filter(|w| !["it", "this", "that"].contains(&w.as_str()));
    let maybe = || after(&["start", "run", "go to", "take me to", "bring up", "pull up", "show me", "show"]);
    // "Open my emails" is about the inbox, "open my newest emails" and "show me my emails" about what is in it
    let has_new = bare.split_whitespace().any(|w| w != "my" && NEW.contains(&w));
    if (sure.is_none() || has_new) && matches!(order(said), Order::Mails | Order::Chats(_)) {
        return None;
    }
    sure.map(|what| (what, true)).or_else(|| maybe().map(|what| (what, false)))
}

pub fn order(said: &str) -> Order {
    let lower = said.to_lowercase().replace('’', "'");
    let bare = without_politeness(lower.trim().trim_end_matches(['.', '!']));
    let words: Vec<&str> = bare.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect();
    let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
    let starts = |list: &[&str]| list.iter().any(|s| starts_with(bare, s));
    let is_short = words.len() <= 5;
    let is_here = has(&["this", "that", "here", "screen", "page"]);

    if is_short && !has(&["to"]) && starts(&["reply", "answer this", "answer that", "write a reply", "respond"])
        || ["reply to this", "reply to that", "reply to it"].contains(&bare)
    {
        return Order::Reply;
    }
    let is_correcting = starts(&["fix", "correct", "check"]) && has(&["text", "this", "it", "grammar", "spelling"]);
    if is_short && is_correcting && !has(&["changes"]) {
        return Order::Correct;
    }
    if starts(WRITING) {
        return Order::Write;
    }
    let sums_up = starts(&["summarize", "summarise", "sum up", "sum it up", "recap", "summary"]);
    let app = APPS.iter().find(|(word, _)| words.contains(word)).map(|(_, name)| *name);
    let is_asking = starts(QUESTIONS) || starts(LOOK_UP);
    if !is_here && (has(NEW) || sums_up || is_short || is_asking) {
        let is_plain = |w: &&str| PLAIN.contains(w) || MAILS.contains(w) || CHATS.contains(w) || is_app(w);
        let is_news = sums_up || words.iter().all(|w| is_plain(&w));
        let looks = has(NEW) || sums_up || is_asking;
        if has(MAILS) && looks {
            return if is_news { Order::Mails } else { Order::AskMails };
        }
        if (app.is_some() || has(CHATS)) && !names_someone(said) && looks {
            return if is_news { Order::Chats(app) } else { Order::AskChats(app) };
        }
    }
    // "Did anyone say something about a meeting" is about people, so it is in the chats
    let by_people = has(&["anyone", "someone", "anybody", "somebody", "people"])
        && has(&[
            "say",
            "said",
            "saying",
            "ask",
            "asked",
            "asking",
            "text",
            "texted",
            "write",
            "wrote",
            "message",
            "messaged",
            "mention",
            "mentioned",
            "send",
            "sent",
        ]);
    if by_people && is_asking && !is_here && !has(MAILS) {
        return Order::AskChats(app);
    }
    let asks_here = is_here && starts(&["what's", "what is", "what does", "explain", "read", "tell me"]);
    if sums_up || asks_here {
        return Order::Summary;
    }
    if is_question(bare) || starts(LOOK_UP) { Order::Question } else { Order::Write }
}

/// The words of a question that say what it is about.
pub fn topics(question: &str) -> Vec<String> {
    let lower = question.to_lowercase();
    let words = lower.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| w.chars().count() > 2);
    let words = words.filter(|w| !PLAIN.contains(w) && !MAILS.contains(w) && !CHATS.contains(w) && !is_app(w));
    // "Meetings" also finds "meeting"
    words.map(|w| w.strip_suffix('s').filter(|w| w.len() > 3).unwrap_or(w).to_string()).collect()
}

fn is_app(word: &str) -> bool {
    APPS.iter().any(|(app, _)| *app == word)
}

/// The chat app of that name.
pub fn app(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    APPS.iter().find(|(app, _)| name.split_whitespace().any(|w| w == *app)).map(|(_, name)| *name)
}

pub fn is_mail(name: &str) -> bool {
    name.to_lowercase().split_whitespace().any(|w| MAILS.contains(&w))
}

/// If the words could mean something on this computer, and are not just a message that is dictated.
pub fn names_a_place(said: &str) -> bool {
    const PLACES: &[&str] =
        &["chrome", "browser", "youtube", "spotify", "folder", "files", "downloads", "screen", "open"];
    let lower = said.to_lowercase();
    let mut words = lower.split(|c: char| !c.is_alphanumeric());
    words.any(|w| PLACES.contains(&w) || MAILS.contains(&w) || CHATS.contains(&w) || is_app(w))
}

/// None if it starts like no order.
pub fn kind(said: &str) -> Option<Kind> {
    let lower = said.to_lowercase().replace('’', "'");
    let bare = without_politeness(lower.trim());
    let starts = |list: &[&str]| list.iter().any(|s| starts_with(bare, s));
    if starts(&["open", "launch", "start", "go to", "take me to", "bring up", "pull up", "play", "google"]) {
        Some(Kind::Open)
    } else if starts(LOOK_UP) || starts(&["summarize", "summarise", "sum up", "sum it up", "recap", "read", "show"]) {
        Some(Kind::Look)
    } else if starts(WRITING) {
        Some(Kind::Write)
    } else if starts(QUESTIONS) {
        Some(Kind::Ask)
    } else {
        None
    }
}

/// "Search YouTube for lo-fi", "google the weather" and "play Perfect on Spotify", as what to look for and where.
pub fn to_search(said: &str) -> Option<(String, String)> {
    let kept = said.trim().trim_end_matches(['.', '!', '?']);
    let lower = kept.to_lowercase();
    // The search keeps the capitals of the user. Some letters get longer in lower case, then it does without them
    let kept = if lower.len() == kept.len() { kept } else { lower.as_str() };
    let from = lower.len() - without_politeness(&lower).len();
    let (bare, kept) = (&lower[from..], &kept[from..]);
    let after =
        |verb: &str| starts_with(bare, verb).then(|| kept[verb.len()..].trim().to_string()).filter(|w| !w.is_empty());
    if let Some(what) = after("google") {
        return Some((what, "google".into()));
    }
    let what = ["search for", "search up", "search", "look up", "find", "play"].iter().find_map(|v| after(v))?;
    if let Some((site, what)) = what.split_once(" for ")
        && site.split_whitespace().count() <= 2
    {
        return Some((what.trim().into(), site.to_lowercase()));
    }
    let (what, site) = [" on ", " in "].iter().find_map(|b| what.rsplit_once(b))?;
    Some((what.trim().into(), site.trim_start_matches("the ").to_lowercase()))
}

fn starts_with(text: &str, start: &str) -> bool {
    text.strip_prefix(start).is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '\''))
}

fn without_politeness(mut text: &str) -> &str {
    while let Some(start) = POLITE.iter().find(|p| starts_with(text, p)) {
        text = text[start.len()..].trim_start_matches(|c: char| !c.is_alphanumeric());
    }
    text
}

/// "What did Meera write on WhatsApp" is about one chat, and those are found by their name.
fn names_someone(said: &str) -> bool {
    let is_known = |word: &str| {
        let word = word.to_lowercase();
        is_app(&word) || ["i", "i'm", "jarvis", "local", "search", "gmail"].contains(&&*word)
    };
    let mut words = said.split_whitespace().skip(1).map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()));
    words.any(|w| w.starts_with(char::is_uppercase) && !is_known(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_is_understood() {
        for (said, wanted) in [
            ("Open Chrome.", Some(("chrome", true))),
            ("can you please open up whatsapp", Some(("whatsapp", true))),
            ("Launch VS Code", Some(("vs code", true))),
            ("go to youtube", Some(("youtube", false))),
            ("open", None),
            ("open my emails", Some(("my emails", true))),
            ("show me my recent emails", None),
            ("show me my new whatsapp messages", None),
            ("tell her the office opens at 9", None),
        ] {
            assert_eq!(to_open(said), wanted.map(|(what, sure): (&str, bool)| (what.to_string(), sure)), "{said}");
        }
    }

    #[test]
    fn searches_are_understood() {
        for (said, wanted) in [
            ("Search YouTube for lo-fi beats.", Some(("lo-fi beats", "youtube"))),
            ("google the weather in Bangalore", Some(("the weather in Bangalore", "google"))),
            ("Play Perfect by Ed Sheeran on Spotify", Some(("Perfect by Ed Sheeran", "spotify"))),
            ("please search for a laptop stand on amazon", Some(("a laptop stand", "amazon"))),
            ("open chrome", None),
            ("play at 5?", None),
        ] {
            assert_eq!(to_search(said), wanted.map(|(what, site)| (what.to_string(), site.to_string())), "{said}");
        }
    }

    #[test]
    fn orders_are_understood() {
        let all = [
            ("Just tell me my recent emails.", Order::Mails),
            ("any new mails?", Order::Mails),
            ("What's in my inbox?", Order::Mails),
            ("Summarize my recent WhatsApp messages.", Order::Chats(Some("WhatsApp"))),
            ("Hey, can you summarise my latest messages", Order::Chats(None)),
            ("what did I miss on discord, any new messages?", Order::Chats(Some("Discord"))),
            ("What did Meera write in her last message on WhatsApp?", Order::Question),
            ("Any speculated meetings on WhatsApp today?", Order::AskChats(Some("WhatsApp"))),
            ("did anyone ask for money in my messages", Order::AskChats(None)),
            ("Tell me if anyone said anything about a meeting", Order::AskChats(None)),
            ("tell them if someone asked, I'm out", Order::Write),
            ("Is there a mail about the school fees?", Order::AskMails),
            ("what's going on in whatsapp", Order::Chats(Some("WhatsApp"))),
            ("who is still waiting for a reply on whatsapp", Order::Chats(Some("WhatsApp"))),
            ("Summarize this.", Order::Summary),
            ("summarize this chat", Order::Summary),
            ("What's on my screen?", Order::Summary),
            ("What does this mean?", Order::Summary),
            ("Reply.", Order::Reply),
            ("Reply to this", Order::Reply),
            ("Please reply.", Order::Reply),
            ("fix my text", Order::Correct),
            ("Fix the grammar.", Order::Correct),
            ("Rephrase the email and make it a bit more formal.", Order::Write),
            ("reply to the email that I can't come", Order::Write),
            ("Tell her yes, but I can only come after 8:30 on Monday.", Order::Write),
            ("Write a mail to Dev about my new address", Order::Write),
            ("yes but at 8", Order::Write),
            ("make it shorter", Order::Write),
            ("What is the rent in the Indiranagar agreement?", Order::Question),
            ("Tell me the rent in the Indiranagar agreement", Order::Question),
            ("find the invoice from Kaveri Textiles", Order::Question),
        ];
        for (said, wanted) in all {
            assert_eq!(order(said), wanted, "{said}");
        }
    }
}
