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
    /// Who wrote to the user, in one app if it is named, and if only the last hour counts
    Who(Option<&'static str>, bool),
    /// Something certain in the mails, like a bill
    AskMails,
    /// Something certain in the chats, like a meeting
    AskChats(Option<&'static str>),
    /// Something to look up in the files
    Question,
    /// Something to write or to change
    Write,
    /// Anything else gets an answer. Nothing is written unless the user asks for it.
    Talk,
}

/// How something starts, to tell where the next order begins
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Open,
    Look,
    Ask,
    Write,
    /// Something for the mouse
    Act,
}

const APPS: [(&str, &str); 10] = [
    ("whatsapp", "WhatsApp"),
    ("discord", "Discord"),
    ("instagram", "Instagram"),
    ("telegram", "Telegram"),
    ("signal", "Signal"),
    ("slack", "Slack"),
    ("messenger", "Messenger"),
    ("linkedin", "LinkedIn"),
    ("teams", "Teams"),
    ("imessage", "Messages"),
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
/// "What's going on" means the chats, wherever the user is
const WHATS_NEW: &[&str] = &[
    "what's going on",
    "whats going on",
    "what is going on",
    "what's new",
    "whats new",
    "what is new",
    "what's happening",
    "whats happening",
    "what did i miss",
    "what have i missed",
    "did i miss",
    "anything new",
    "any news",
    "catch me up",
    "bring me up to speed",
    "what happened",
];
/// What people do with a message
const SAYING: &[&str] = &[
    "say", "says", "said", "saying", "ask", "asked", "asking", "text", "texts", "texted", "texting", "write", "wrote",
    "writing", "message", "messages", "messaged", "messaging", "mention", "mentioned", "send", "sent", "ping", "pinged",
    "dm", "dms", "dmed", "dm'd", "talk", "talked", "talking", "reply", "replied",
];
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
    "lately",
    "last",
    "list",
    "look",
    "me",
    "miss",
    "missed",
    "most",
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
const EVERYBODY: &[&str] = &[
    "anyone", "someone", "anybody", "somebody", "everyone", "people", "person", "be", "guys", "bro", "da", "man", "while", "away", "gone",
    "with", "by", "here", "catch", "bring", "speed", "at", "world", "life",
];
/// Said out of politeness or habit
const POLITE: &[&str] = &["now", "then", 
    "hey",
    "hi",
    "yo",
    "bro",
    "dude",
    "ok",
    "okay",
    "so",
    "um",
    "uh",
    "idk",
    "i dont know",
    "i don't know",
    "like",
    "maybe",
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
    "entopia",
    "ardent",
    "quickly",
    "now",
];

/// "Click the second tab" and "scroll down", for the page in front.
pub fn to_press(said: &str) -> bool {
    let lower = said.to_lowercase().replace('’', "'");
    let bare = without_politeness(lower.trim());
    if starts_with(bare, "scroll") {
        return true;
    }
    let verbs = ["click on", "click", "press on", "press", "tap on", "tap"];
    let Some(verb) = verbs.iter().find(|v| starts_with(bare, v)) else { return false };
    // "Press ahead with the plan" is no button
    let next = bare[verb.len()..].split_whitespace().next().unwrap_or("");
    !["", "ahead", "for", "release", "me", "conference"].contains(&next)
}

/// Opening something needs nothing but the usual way.
pub fn is_only_open(said: &str) -> bool {
    to_open(said).is_some_and(|(what, is_sure)| is_sure && super::open::site(&what).is_none())
}

pub fn is_chat(name: &str) -> bool {
    let name = name.to_lowercase();
    CHATS.contains(&name.as_str()) || is_app(&name)
}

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
    // "Bro just open Spotify" can sound like "opens Potify"
    let maybe = || after(&["opens", "start", "run", "go to", "take me to", "bring up", "pull up", "show me", "show"]);
    // "Open my emails" is about the inbox, "open my newest emails" and "show me my emails" about what is in it
    let has_new = bare.split_whitespace().any(|w| w != "my" && NEW.contains(&w));
    if (sure.is_none() || has_new) && matches!(order(said), Order::Mails | Order::Chats(_)) {
        return None;
    }
    sure.map(|what| (what, true)).or_else(|| maybe().map(|what| (what, false)))
}

/// The chat app that is named.
pub fn app_named(said: &[String]) -> Option<&'static str> {
    APPS.iter().find(|(word, _)| said.iter().any(|w| w == word)).map(|(_, name)| *name)
}

pub fn order(said: &str) -> Order {
    let lower = said.to_lowercase().replace('’', "'");
    let bare = without_politeness(lower.trim().trim_end_matches(['.', '!']));
    let words: Vec<&str> = bare.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect();
    let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
    let starts = |list: &[&str]| list.iter().any(|s| starts_with(bare, s));
    let is_short = words.len() <= 5;
    // "This week" is a time, not something on the screen
    let is_time = |w: &str| ["week", "month", "year", "morning", "evening", "afternoon", "weekend"].contains(&w);
    let is_here = has(&["that", "here", "screen", "page"])
        || words.iter().enumerate().any(|(i, w)| *w == "this" && !words.get(i + 1).is_some_and(|w| is_time(w)));

    // "Reply yes" and "reply that I'm in" already say what to write
    let is_bare = words.iter().all(|w| {
        ["reply", "respond", "answer", "write", "a", "an", "this", "that", "it", "here", "now", "back", "please", "for", "me", "the",
            "message", "mail", "email", "one", "him", "her", "them", "something"]
        .contains(w)
    });
    if is_short && is_bare && starts(&["reply", "answer this", "answer that", "write a reply", "respond"])
        || ["reply to this", "reply to that", "reply to it"].contains(&bare)
    {
        return Order::Reply;
    }
    let is_correcting = starts(&["fix", "correct", "check"]) && has(&["text", "this", "it", "grammar", "spelling"]);
    if is_short && is_correcting && !has(&["changes"]) {
        return Order::Correct;
    }
    // "Thank Dev for the pictures" is a text, "thank you" is not
    let is_thanks = starts(&["thank you", "thanks"]);
    // "Tell Meera to open the gate" is a message, "tell me" and "tell us" ask for something
    let tells_someone = words.len() > 3
        && words[0] == "tell"
        && !["me", "us", "a", "the", "if", "what", "who", "when", "where", "why", "how"].contains(&words[1]);
    if (starts(WRITING) || tells_someone) && !is_thanks {
        return Order::Write;
    }
    if !is_here && bare.split_whitespace().count() <= 12 {
        let app = APPS.iter().find(|(word, _)| words.contains(word)).map(|(_, name)| *name);
        let is_plain = |w: &&str| PLAIN.contains(w) || SAYING.contains(w) || CHATS.contains(w) || is_app(w);
        let asks_who = starts(&["who", "who's", "did anyone", "did someone", "has anyone", "anyone", "tell me who"]);
        let to_me = has(&["me", "my"]) || has(CHATS);
        if asks_who && to_me && has(SAYING) && words.iter().all(|w| is_plain(&w) || EVERYBODY.contains(w)) && !has(MAILS) {
            return Order::Who(app, has(&["just", "now"]));
        }
        let is_new = WHATS_NEW.iter().any(|s| starts_with(bare, s));
        if is_new && words.iter().all(|w| is_plain(&w) || EVERYBODY.contains(w)) && !has(MAILS) {
            return Order::Chats(app);
        }
    }
    let sums_up = starts(SUMS_UP);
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
    // "Do I have any meetings this week" is about the calendar and the chats. Files are only meant if they are named.
    let is_mine = has(&["i", "my", "we", "our", "any"]);
    let in_files = has(&["file", "files", "document", "documents", "pdf", "folder", "notes", "agreement", "contract"]);
    let of_people = has(&["meeting", "meetings", "call", "calls", "plans", "appointment", "appointments"]);
    let is_asked = is_asking
        || is_question(bare)
        || starts(&["do i", "do we", "have i got", "am i", "are there", "is there", "any"]);
    if of_people && is_mine && is_asked && !is_here && !in_files && !has(MAILS) {
        return Order::AskChats(app);
    }
    let asks_here = is_here && starts(&["what's", "what is", "what does", "explain", "read", "tell me"]);
    if sums_up || asks_here {
        return Order::Summary;
    }
    if is_question(bare) || starts(LOOK_UP) { Order::Question } else { Order::Talk }
}

/// "Nah, shorter" and "no make it more formal", without the first word that only says that something was not right.
pub fn change_of_mind(said: &str) -> String {
    let lower = said.to_lowercase();
    let mut bare = without_politeness(lower.trim());
    for no in ["nah", "no", "nope", "hmm", "hm", "actually", "wait", "but", "na"] {
        if starts_with(bare, no) {
            bare = without_politeness(bare[no.len()..].trim_start_matches(|c: char| !c.is_alphanumeric()));
        }
    }
    bare.to_string()
}

/// What to do with the text that was just written, if that is what the user talks about.
pub fn change_of_text(said: &str) -> Option<String> {
    const LONGEST: usize = 24;
    let order = change_of_mind(said);
    let count = order.split_whitespace().count();
    let is_change = crate::chat::changes_text(&order)
        || ["make", "add", "remove", "leave out", "drop", "without", "change", "replace", "put in", "more", "less", "too",
            "say it", "start with", "end with", "use", "mention", "also mention", "also say", "take out", "in hindi",
            "in english", "translate"]
        .iter()
        .any(|s| starts_with(&order, s));
    // "Any more messages" and "use chrome" are about something else
    (is_change && count > 0 && count <= LONGEST && !is_question(&order) && !names_a_place(&order)).then(|| match () {
        _ if starts_with(&order, "too long") || starts_with(&order, "shorter") => {
            "make it shorter, with only the words it needs".into()
        }
        _ if starts_with(&order, "too short") => "make it a bit longer".into(),
        _ if starts_with(&order, "too formal") => "make it more casual".into(),
        _ if starts_with(&order, "too casual") => "make it more formal".into(),
        _ => order,
    })
}

const SUMS_UP: &[&str] = &["summarize", "summarise", "sum up", "sum it up", "recap", "summary"];

pub fn wants_summary(said: &str) -> bool {
    let lower = said.to_lowercase();
    let bare = without_politeness(lower.trim());
    SUMS_UP.iter().any(|s| starts_with(bare, s))
}

/// If someone wants to see what others wrote.
pub fn asks_for_messages(said: &str) -> bool {
    let lower = said.to_lowercase().replace('’', "'");
    let bare = without_politeness(lower.trim());
    let starts = |list: &[&str]| list.iter().any(|s| starts_with(bare, s));
    let mut words = bare.split(|c: char| !c.is_alphanumeric() && c != '\'');
    (starts(QUESTIONS) || starts(LOOK_UP) || starts(SUMS_UP) || starts(&["read", "show", "open", "last", "latest", "messages"]))
        && words.any(|w| SAYING.contains(&w) || CHATS.contains(&w))
}

/// "Who is waiting for my answer" or "who do I still need to reply to".
pub fn asks_who_waits(said: &str) -> bool {
    const ANSWER: &[&str] = &["answer", "answered", "reply", "replied", "respond", "responded", "response"];
    const OPEN: &[&str] = &["need", "should", "have", "must", "haven't", "havent", "still", "yet", "didn't", "didnt", "not"];
    let lower = said.to_lowercase().replace('\u{2019}', "'");
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect();
    let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
    let asks = words.first().is_some_and(|w| ["who", "whom", "who's", "whos", "is", "anyone", "which"].contains(w));
    asks && words.len() <= 12
        && !has(MAILS)
        && (has(&["waiting", "waits"]) && has(&["my", "me"]) || has(ANSWER) && has(&["i"]) && has(OPEN))
}

/// A word that says nothing about what is looked for in the messages.
pub fn is_plain(word: &str) -> bool {
    const MORE: &[&str] = 
        &["summarize", "summarise", "sum", "up", "recap", "summary", "with", "between", "her", "him", "them", "they", "he", "she", "his", "their", "s", "chat", "chats", "conversation", "exactly"];
    PLAIN.contains(&word) || SAYING.contains(&word) || CHATS.contains(&word) || MORE.contains(&word) || is_app(word)
}

/// "Did anyone say something about a hackathon" only asks for the messages where it stands.
pub fn asks_who_mentioned(said: &str) -> Option<Vec<String>> {
    let lower = said.to_lowercase().replace('’', "'");
    let bare = without_politeness(lower.trim().trim_end_matches(['.', '!', '?']));
    let by = ["did anyone", "did someone", "did anybody", "did somebody", "has anyone", "has someone", "has anybody", "who"];
    let start = by.iter().find(|b| starts_with(bare, b))?;
    let rest = &bare[start.len()..];
    // What stands behind these is what it is about
    let after = [" about ", " mentioned ", " mention "].iter().filter_map(|m| rest.find(m).map(|at| at + m.len())).max()?;
    let before: Vec<&str> = rest[..after].split_whitespace().collect();
    let is_only_that = before.iter().all(|w| is_plain(w) || EVERYBODY.contains(w) || ["something", "anything", "else"].contains(w));
    if !is_only_that || !before.iter().any(|w| SAYING.contains(w)) && !before.contains(&"talking") {
        return None;
    }
    let topics: Vec<String> = topics(&rest[after..]).into_iter().filter(|w| !EVERYBODY.contains(&w.as_str())).collect();
    (!topics.is_empty() && topics.len() <= 3).then_some(topics)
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
    } else if to_press(bare) {
        Some(Kind::Act)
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
    let verbs = ["search for", "search up", "search", "look up", "look for", "find me", "find", "get me", "show me", "play"];
    let what = verbs.iter().find_map(|v| after(v))?;
    if let Some((site, what)) = what.split_once(" for ")
        && site.split_whitespace().count() <= 2
    {
        return Some((what.trim().into(), site.to_lowercase()));
    }
    let (what, site) = [" on ", " in "].iter().find_map(|b| what.rsplit_once(b))?;
    Some((what.trim().into(), site.trim_start_matches("the ").to_lowercase()))
}

pub fn starts_with(text: &str, start: &str) -> bool {
    text.strip_prefix(start).is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '\''))
}

pub fn without_politeness(mut text: &str) -> &str {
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
            ("Bro just opens Potify.", Some(("potify", false))),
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
    fn the_last_text_can_be_changed() {
        for (said, order) in [
            ("Nah, shorter.", Some("make it shorter, with only the words it needs")),
            ("no make it more formal", Some("make it more formal")),
            ("too long", Some("make it shorter, with only the words it needs")),
            ("ok add that I'm bringing the bat", Some("add that i'm bringing the bat")),
            ("It's good.", None),
            ("yes", None),
            ("what's more important", None),
            ("open chrome", None),
        ] {
            assert_eq!(change_of_text(said).as_deref(), order, "{said}");
        }
    }

    #[test]
    fn a_button_is_no_figure_of_speech() {
        for said in ["click on settings", "Please scroll down", "press the blue button"] {
            assert!(to_press(said), "{said}");
        }
        for said in ["tell Tara to click the link", "press ahead with the plan", "click"] {
            assert!(!to_press(said), "{said}");
        }
        assert_eq!(kind("click on settings"), Some(Kind::Act));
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
            ("Do I have any meetings this week?", Order::AskChats(None)),
            ("what are my plans tomorrow", Order::AskChats(None)),
            ("what did people say on slack this week", Order::AskChats(Some("Slack"))),
            ("which meetings are in my notes folder", Order::Question),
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
            ("reply yes", Order::Write),
            ("reply that I'm in", Order::Write),
            ("fix my text", Order::Correct),
            ("Fix the grammar.", Order::Correct),
            ("Rephrase the email and make it a bit more formal.", Order::Write),
            ("reply to the email that I can't come", Order::Write),
            ("Tell her yes, but I can only come after 8:30 on Monday.", Order::Write),
            ("Write a mail to Dev about my new address", Order::Write),
            ("tell Meera to open the gate and find the keys", Order::Write),
            ("tell me about the lease", Order::Question),
            ("yes but at 8", Order::Talk),
            ("It's good.", Order::Talk),
            ("thank you", Order::Talk),
            ("Thank Dev for the pictures", Order::Write),
            ("nah, too long", Order::Talk),
            ("Who just messaged me?", Order::Who(None, true)),
            ("who texted me on whatsapp", Order::Who(Some("WhatsApp"), false)),
            ("did anyone message me", Order::Who(None, false)),
            ("What's going on?", Order::Chats(None)),
            ("whats going on on discord", Order::Chats(Some("Discord"))),
            ("what did i miss while i was gone", Order::Chats(None)),
            ("what's going on here", Order::Summary),
            ("what happened with the lease", Order::Question),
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
