//! What is new in the chats, straight from the stored messages. Who wrote what and when is looked up here and never left
//! to the model, it only sums up what is too long to show.
use crate::apps;
use crate::db::{Db, Hit};
use crate::library;
use crate::magic::orders::{self, Order};
use crate::messages::{PREFIX, Recent, SOMEONE, Said};
use crate::pictures::{self, FromChats, Period};
use crate::search::words;
use anyhow::Result;
use chrono::{DateTime, Local, NaiveDate, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};

const MINUTE: i64 = 60 * 1000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// The apps people talk to each other in come first
const APPS: [&str; 8] = ["WhatsApp", "Discord", "Instagram", "Messages", "Telegram", "Signal", "Slack", "Teams"];

/// A chat in an answer.
#[derive(Serialize, Clone, Default, Debug, PartialEq)]
pub struct Card {
    /// Empty for a mail
    pub id: String,
    pub title: String,
    /// The app a chat is in, empty for a mail
    pub network: String,
    pub direct: bool,
    /// When the newest message came, 0 if that is not known
    pub time: i64,
    /// Someone wrote to the user alone and got no answer yet
    pub waiting: bool,
    /// The last message, or one sentence about the last ones
    pub text: String,
    pub is_written: bool,
    pub lines: Vec<Line>,
    /// Where the picture of the person or group is
    pub face: Option<String>,
}

#[derive(Serialize, Clone, Default, Debug, PartialEq)]
pub struct Line {
    pub who: String,
    pub text: String,
    /// The message it answers, like "Tara: are you coming", or empty
    pub reply: String,
    pub time: i64,
    /// Where its pictures are
    pub pictures: Vec<String>,
}

/// Chats that are shown with an answer.
#[derive(Serialize, Clone, Default, Debug, PartialEq)]
pub struct Shown {
    /// `news` is one line for each chat, `messages` the messages themselves
    pub view: &'static str,
    pub cards: Vec<Card>,
}

/// How that is stored with an answer. The messages themselves are not, so they are gone when their chat is forgotten.
#[derive(Serialize, Deserialize, Default)]
struct Kept {
    view: String,
    chats: Vec<KeptChat>,
}

#[derive(Serialize, Deserialize)]
struct KeptChat {
    id: String,
    /// The times of the messages
    times: Vec<i64>,
    written: Option<String>,
    waiting: bool,
}

/// Something about the chats that needs no thinking.
#[derive(Debug, PartialEq)]
pub enum Wish {
    /// What is new, in one app if it is named
    News(Option<&'static str>),
    /// Who wrote, and if only the last hour counts
    Who(Option<&'static str>, bool),
    /// The last messages of one chat, or of one person in it
    Chat(String, Option<String>),
    /// The messages where something is mentioned
    About(Option<&'static str>, Vec<String>),
    /// Pictures that came in the chats
    Photos(FromChats),
    /// People who wrote last and got no answer
    Waiting(Option<&'static str>),
    /// The newest mails
    Mails(Mails),
}

/// Which mails someone wants to see.
#[derive(Debug, PartialEq)]
pub struct Mails {
    /// Words from the name or the address of who wrote them
    from: Vec<String>,
    period: Option<Period>,
    most: usize,
    /// Which ones are unread is not stored
    unread: bool,
    sums_up: bool,
}

pub struct Answer {
    /// One line over the chats
    pub text: String,
    pub shown: Shown,
    /// The same chats as the cards, for the model
    pub recent: Vec<Recent>,
}

fn is_user(line: &Said) -> bool {
    line.who == "You"
}

/// "today 14:05", "yesterday 21:10" or "Friday 09:00".
pub fn when(time: i64, now: DateTime<Local>) -> String {
    let Some(at) = Local.timestamp_millis_opt(time).single() else { return String::new() };
    match (now.date_naive() - at.date_naive()).num_days() {
        0 => at.format("today %H:%M").to_string(),
        1 => at.format("yesterday %H:%M").to_string(),
        2..=6 => at.format("%A %H:%M").to_string(),
        _ => at.format("%A %-d %B %H:%M").to_string(),
    }
}

/// The same inside a sentence.
fn spoken(time: i64, now: DateTime<Local>) -> String {
    let minutes = (now.timestamp_millis() - time) / MINUTE;
    match minutes {
        ..2 => "just now".into(),
        2..60 => format!("{minutes} minutes ago"),
        _ => {
            let when = when(time, now);
            let (day, clock) = when.rsplit_once(' ').unwrap_or(("", &when));
            let on = if ["today", "yesterday"].contains(&day) { "" } else { "on " };
            format!("{on}{day} at {clock}")
        }
    }
}

/// The start of yesterday.
fn yesterday() -> i64 {
    let day = Local::now().date_naive() - chrono::Days::new(1);
    let start = Local.from_local_datetime(&day.and_time(NaiveTime::MIN)).earliest();
    start.map_or_else(|| Local::now().timestamp_millis() - 2 * DAY, |t| t.timestamp_millis())
}

fn is_mail(app: &str) -> bool {
    apps::by_name(app).is_some_and(|a| a.is_mail)
}

fn place(app: &str) -> usize {
    APPS.iter().position(|a| *a == app).unwrap_or(APPS.len())
}

/// If the user asks about their chats in a way that the stored messages answer by themselves.
pub fn wish(db: &Db, said: &str, before: Option<&Shown>) -> Result<Option<Wish>> {
    const LONGEST: usize = 16;
    if said.split_whitespace().count() > LONGEST || said.contains('\n') || db.app_counts()?.is_empty() {
        return Ok(None);
    }
    if let Some(photos) = photos_wish(db, said)? {
        return Ok(Some(Wish::Photos(photos)));
    }
    if let Some(wish) = before.and_then(|b| about_them(said, b)) {
        return Ok(Some(wish));
    }
    if let Some(mails) = mails_wish(said, Local::now().date_naive())
        && db.networks()?.iter().any(|app| is_mail(app))
        // Someone without a mail may be meant in other words, which the search finds
        && (mails.from.is_empty() || !db.mails_from(&mails.from)?.is_empty())
    {
        return Ok(Some(Wish::Mails(mails)));
    }
    if let Some(topics) = orders::asks_who_mentioned(said) {
        let app = orders::app_named(&words(said));
        // Nothing with that word can still be there in other words, which the model finds
        if db.chats_about(app, &topics)?.iter().any(|c| !is_mail(&c.network)) {
            return Ok(Some(Wish::About(app, topics)));
        }
    }
    if orders::asks_who_waits(said) {
        return Ok(Some(Wish::Waiting(orders::app_named(&words(said)))));
    }
    Ok(match orders::order(said) {
        // "Summarize the last messages from Tara" names one chat
        Order::Chats(app) => Some(one_chat(db, said)?.unwrap_or(Wish::News(app))),
        Order::Who(app, just) => Some(Wish::Who(app, just)),
        Order::Write | Order::Reply | Order::Correct | Order::Mails => None,
        _ => one_chat(db, said)?,
    })
}

/// "What did they say" after an answer about someone. The first one shown is who it was about.
fn about_them(said: &str, before: &Shown) -> Option<Wish> {
    const THEM: &[&str] = &["they", "them", "he", "him", "she", "her", "that"];
    let said_words = words(said);
    let is_about = said_words.iter().any(|w| THEM.contains(&w.as_str())) && said_words.iter().all(|w| orders::is_plain(w));
    if !is_about || !orders::asks_for_messages(said) || orders::app_named(&said_words).is_some() {
        return None;
    }
    let card = before.cards.iter().find(|c| !c.id.is_empty())?;
    // In a group it is about the one who wrote
    let writer = card.lines.last().map(|l| l.who.clone()).filter(|w| !card.direct && !["You", SOMEONE].contains(&w.as_str()));
    Some(Wish::Chat(card.id.clone(), writer.filter(|_| before.view == "messages")))
}

/// "What are my latest emails", "any mails from Kiran today" or "the last 3 mails", with nothing else to look for.
fn mails_wish(said: &str, today: NaiveDate) -> Option<Mails> {
    const MAILS: &[&str] = &["email", "emails", "mail", "mails", "inbox", "gmail"];
    const FILLER: &[&str] = &[
        "a", "all", "and", "any", "are", "at", "bro", "can", "check", "da", "did", "do", "for", "get", "give", "got", "hey", "i", "in",
        "is", "just", "list", "me", "most", "my", "new", "now", "of", "ok", "on", "please", "pls", "plz", "received", "recently", "see",
        "show", "tell", "the", "there", "to", "up", "was", "were", "what", "whats", "which", "you", "have", "has", "came", "come",
        "summarize", "summarise", "sum", "recap", "summary", "unread", "missed", "from",
    ];
    const MOST: usize = 10;
    if !matches!(orders::order(said), Order::Mails | Order::AskMails) {
        return None;
    }
    let (period, mut left) = pictures::period(&words(said), today);
    let count = left.iter().position(|w| w.parse::<usize>().is_ok_and(|n| (1..=20).contains(&n)));
    let count: Option<usize> = count.and_then(|place| left.remove(place).parse().ok());
    let has = |w: &str| left.iter().any(|l| l == w);
    let is_one = (has("email") || has("mail")) && left.iter().any(|w| pictures::NEWEST.contains(&w.as_str()));
    let is_known = |w: &String| [MAILS, FILLER, pictures::NEWEST].iter().any(|list| list.contains(&w.as_str()));
    // Only a name behind "from" can be looked up
    let from: Vec<String> = match left.iter().rposition(|w| w == "from") {
        Some(at) => left[at + 1..].iter().filter(|w| !is_known(w)).cloned().collect(),
        None => Vec::new(),
    };
    let unknown = left.iter().filter(|w| !is_known(w)).count();
    if unknown != from.len() || from.len() > 3 {
        return None;
    }
    let most = count.unwrap_or(if is_one { 1 } else { MOST });
    Some(Mails { from, period, most, unread: has("unread"), sums_up: orders::wants_summary(said) })
}

/// Pictures from chats, unless the ones in the folders are meant.
fn photos_wish(db: &Db, said: &str) -> Result<Option<FromChats>> {
    let Some(ask) = pictures::from_chats(said, Local::now().date_naive()) else { return Ok(None) };
    let is_there = !with_photos(db, &ask)?.is_empty();
    let is_wished = if ask.is_sure {
        // Folders can be called "WhatsApp Images" too
        let named: Vec<String> = ask.app.map(str::to_lowercase).into_iter().chain(ask.terms.clone()).collect();
        is_there || !pictures::is_in_files(db, &named)?
    } else {
        is_there && !pictures::is_in_files(db, &ask.terms)?
    };
    Ok(is_wished.then_some(ask))
}

/// The chats that fit, each with only the messages that have a picture. The newest chat comes first.
fn with_photos(db: &Db, ask: &FromChats) -> Result<Vec<Recent>> {
    let mut found = Vec::new();
    for id in db.chats_with_pictures(ask.app)? {
        let Some(mut chat) = db.one_chat(&id, 0, i64::MAX, 5000)?.filter(|c| !is_mail(&c.network)) else { continue };
        let title = words(&chat.title);
        chat.lines.retain(|l| {
            let who = words(&l.who);
            let is_in_time = ask.period.as_ref().is_none_or(|p| {
                Local.timestamp_millis_opt(l.time).single().is_some_and(|t| p.contains(&t.date_naive()))
            });
            !l.pictures.is_empty() && is_in_time && ask.terms.iter().all(|t| title.contains(t) || who.contains(t))
        });
        if !chat.lines.is_empty() {
            found.push(chat);
        }
    }
    found.sort_by_key(|c| std::cmp::Reverse(c.lines.last().map(|l| l.time)));
    Ok(found)
}

/// Keeps the newest pictures of all chats together.
fn newest_photos(chats: &mut Vec<Recent>, most: usize) {
    let mut times: Vec<i64> = chats.iter().flat_map(|c| c.lines.iter().map(|l| l.time)).collect();
    times.sort_by_key(|t| std::cmp::Reverse(*t));
    let from = times.get(most.saturating_sub(1)).copied().unwrap_or(0);
    let mut left = most;
    for chat in chats.iter_mut() {
        chat.lines.retain(|l| l.time >= from);
        let old = chat.lines.len().saturating_sub(left);
        chat.lines.drain(..old);
        left -= chat.lines.len();
    }
    chats.retain(|c| !c.lines.is_empty());
}

fn photos(db: &Db, ask: &FromChats) -> Result<Answer> {
    if known_apps(db, ask.app)?.is_empty() {
        return Ok(not_read_yet(ask.app));
    }
    let mut chats = with_photos(db, ask)?;
    let all: usize = chats.iter().map(|c| c.lines.len()).sum();
    if all == 0 {
        let place = ask.app.unwrap_or("your chats");
        let who = if ask.terms.is_empty() { String::new() } else { format!(" for {}", ask.terms.join(" ")) };
        let text = format!(
            "I have no pictures{who} from {place}{} yet. I keep them when they are on the screen while a chat is read.",
            if ask.period.is_some() { " at that time" } else { "" }
        );
        return Ok(Answer { text, shown: Shown::default(), recent: Vec::new() });
    }
    newest_photos(&mut chats, ask.limit);
    let shown: usize = chats.iter().map(|c| c.lines.len()).sum();
    let text = match shown {
        1 => "Here it is.".into(),
        n if n < all => format!("Here are the newest {n} of {all} pictures."),
        n => format!("Here are {n} pictures."),
    };
    let cards = chats.iter().map(|c| Card { waiting: false, ..card(c) }).collect();
    Ok(Answer { text, shown: Shown { view: "messages", cards }, recent: chats })
}

/// For an answer that says there are pictures. Shows them, or says that there are none.
pub fn keep_promise(mut chats: Vec<Recent>) -> (String, Vec<Card>) {
    const MOST: usize = 12;
    for chat in &mut chats {
        chat.lines.retain(|l| !l.pictures.is_empty());
    }
    chats.retain(|c| !c.lines.is_empty());
    newest_photos(&mut chats, MOST);
    let text = match chats.iter().map(|c| c.lines.len()).sum::<usize>() {
        0 => "Someone sent pictures there, but I don't have them on this computer yet.".into(),
        1 => "Here it is.".into(),
        n => format!("Here are the newest {n} pictures from your chats."),
    };
    (text, chats.iter().map(|c| Card { waiting: false, ..card(c) }).collect())
}

/// "What did Meera say" or "show me the last messages in Mun group", with nothing else to look for.
fn one_chat(db: &Db, said: &str) -> Result<Option<Wish>> {
    if !orders::asks_for_messages(said) {
        return Ok(None);
    }
    let said = words(said);
    let left = |title: &[String]| -> Vec<String> {
        said.iter().filter(|w| !title.contains(w) && !orders::is_plain(w)).cloned().collect()
    };
    let mut best: Option<(usize, Wish)> = None;
    let mut offer = |score: usize, wish: Wish| {
        // The newest chat wins a tie, and they come newest first
        if best.as_ref().is_none_or(|(top, _)| score > *top) {
            best = Some((score, wish));
        }
    };
    for (id, title) in db.chat_titles()? {
        let names: Vec<String> = words(&title);
        let known = names.iter().filter(|n| said.contains(n)).count();
        // "Meera" is enough for "Meera Pillai"
        // A title can be nothing but emojis
        let is_first = names.first().is_some_and(|n| said.contains(n) && n.chars().count() > 2 && !orders::is_plain(n));
        let is_named = known > 0 && (known == names.len() || is_first);
        if !is_named || names.iter().all(|n| orders::is_plain(n)) {
            continue;
        }
        let score = known * 4 + usize::from(known == names.len()) * 2;
        let rest = left(&names);
        if rest.is_empty() {
            offer(score + 1, Wish::Chat(id, None));
            continue;
        }
        let chat = db.one_chat(&id, 0, i64::MAX, 200)?.unwrap_or_default();
        let writer = chat.lines.iter().rev().find(|l| {
            let name = words(&l.who);
            !is_user(l) && rest.iter().all(|w| name.contains(w))
        });
        if let Some(writer) = writer {
            offer(score + rest.len() * 4, Wish::Chat(id, Some(writer.who.clone())));
        }
    }
    Ok(best.map(|(_, wish)| wish))
}

pub fn answer(db: &Db, wish: Wish) -> Result<Answer> {
    match wish {
        Wish::News(app) => news(db, app),
        Wish::Who(app, just) => who(db, app, just),
        Wish::Chat(id, writer) => chat(db, &id, writer.as_deref()),
        Wish::About(app, topics) => about(db, app, &topics),
        Wish::Photos(ask) => photos(db, &ask),
        Wish::Waiting(app) => waiting(db, app),
        Wish::Mails(ask) => mails(db, &ask),
    }
}

/// The newest mails that others wrote, each with the ones before it in its conversation.
fn mails(db: &Db, ask: &Mails) -> Result<Answer> {
    const BEFORE: usize = 5;
    let now = Local::now();
    let day = |time: i64| Local.timestamp_millis_opt(time).single().map(|t| t.date_naive());
    let mut found = db.mails_from(&ask.from)?;
    found.retain(|(_, time)| ask.period.as_ref().is_none_or(|p| day(*time).is_some_and(|d| p.contains(&d))));
    let total = found.len();
    found.truncate(ask.most);
    let mut recent = Vec::new();
    for (id, time) in found {
        recent.extend(db.one_chat(&id, 0, time, BEFORE)?.filter(|c| !c.lines.is_empty()));
    }
    let today = now.date_naive();
    let is_day = |date: NaiveDate| ask.period.as_ref().is_some_and(|p| *p.start() == date && *p.end() == date);
    let when = match &ask.period {
        None => "",
        Some(_) if is_day(today) => " today",
        Some(_) if is_day(today - chrono::Days::new(1)) => " yesterday",
        Some(_) => " in that time",
    };
    let writer = recent.first().and_then(|c| c.lines.last()).map(|l| l.who.clone()).unwrap_or_default();
    let from = if ask.from.is_empty() { String::new() } else { format!(" from {writer}") };
    let mut text = match recent.as_slice() {
        [] if ask.from.is_empty() => format!("You got no emails{when}."),
        [] => format!("You got no emails from {}{when}.", ask.from.join(" ")),
        [one] if ask.most == 1 => {
            let time = one.lines.last().map_or(0, |l| l.time);
            format!("Your newest email{} is from {writer}, {}.", when, spoken(time, now))
        }
        [_] => format!("You got one email{from}{when}."),
        all if !when.is_empty() && all.len() == total => format!("You got {total} emails{from}{when}."),
        all if !when.is_empty() => format!("You got {total} emails{from}{when}. Here are the newest {}.", all.len()),
        all => format!("Here are your {} newest emails{from}.", all.len()),
    };
    if ask.unread && !recent.is_empty() {
        text = format!("I can't see which ones you have read. {text}");
    }
    let cards = recent.iter().map(card).collect();
    // The start of a mail says enough, unless the user wants a summary
    let recent = if ask.sums_up { recent } else { Vec::new() };
    Ok(Answer { text, shown: Shown { view: "news", cards }, recent })
}

fn known_apps(db: &Db, app: Option<&str>) -> Result<Vec<String>> {
    let mut known: Vec<String> = db.networks()?.into_iter().filter(|a| !is_mail(a)).collect();
    known.sort_by_key(|a| place(a));
    if let Some(app) = app {
        known.retain(|a| a == app);
    }
    Ok(known)
}

fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

fn not_read_yet(app: Option<&str>) -> Answer {
    let name = app.unwrap_or("WhatsApp");
    let which = app.unwrap_or("your chats");
    let text = format!("I don't know {which} yet. Open Entopia, go to Your chats and mail and press Read my {name}.");
    Answer { text, shown: Shown::default(), recent: Vec::new() }
}

/// Every chat with something new since yesterday, by app, and those who wait for an answer first.
fn news(db: &Db, app: Option<&'static str>) -> Result<Answer> {
    let known = known_apps(db, app)?;
    if known.is_empty() {
        return Ok(not_read_yet(app));
    }
    let mut recent: Vec<Recent> = db.chats_since(app, yesterday(), 60, 12)?;
    recent.retain(|c| !is_mail(&c.network) && c.lines.iter().any(|l| !is_user(l)));
    recent.sort_by_key(|c| (place(&c.network), !c.is_waiting(), std::cmp::Reverse(c.lines.last().map(|l| l.time))));
    let quiet: Vec<String> =
        known.iter().filter(|a| !recent.iter().any(|c| c.network == **a)).cloned().collect();
    let waiting = recent.iter().filter(|c| c.is_waiting()).count();
    let mut text = match waiting {
        0 => String::new(),
        1 => "One person is waiting for your answer.".into(),
        n => format!("{n} people are waiting for your answer."),
    };
    if !quiet.is_empty() {
        text = format!("{text} Nothing new in {} since yesterday.", listed(&quiet)).trim().to_string();
    }
    let cards = recent.iter().map(card).collect();
    Ok(Answer { text, shown: Shown { view: "news", cards }, recent })
}

/// Who wrote to the user last, from the times that are stored.
fn who(db: &Db, app: Option<&'static str>, just: bool) -> Result<Answer> {
    const MOST: usize = 4;
    if known_apps(db, app)?.is_empty() {
        return Ok(not_read_yet(app));
    }
    let now = Local::now();
    let hour_ago = now.timestamp_millis() - HOUR;
    let mut chats = db.chats_since(app, now.timestamp_millis() - 14 * DAY, 40, 30)?;
    chats.retain(|c| !is_mail(&c.network));
    let newest = |c: &Recent| c.lines.iter().rev().find(|l| !is_user(l)).map(|l| l.time);
    chats.retain(|c| newest(c).is_some());
    // A stranger in a public channel didn't write to the user
    let to_user = |c: &Recent| c.direct || !["Slack", "Discord"].contains(&c.network.as_str());
    if chats.iter().any(to_user) {
        chats.retain(to_user);
    }
    chats.sort_by_key(|c| std::cmp::Reverse(newest(c)));
    let Some(last) = chats.first().and_then(newest) else {
        let text = "Nobody wrote to you in the last two weeks.".into();
        return Ok(Answer { text, shown: Shown::default(), recent: Vec::new() });
    };
    // Everything of the last hour, or else of the day the last one came
    let is_fresh = last >= hour_ago;
    let from = if is_fresh { hour_ago } else { last - 12 * HOUR };
    chats.retain(|c| newest(c) >= Some(from));
    chats.truncate(if is_fresh { MOST } else { 3 });
    for chat in &mut chats {
        chat.lines.retain(|l| !is_user(l) && l.time >= from);
        let old = chat.lines.len().saturating_sub(MOST);
        chat.lines.drain(..old);
    }
    let first = &chats[0];
    let text = if !is_fresh && just {
        let place = if first.direct { "from" } else { "in" };
        format!("Nobody in the last hour. The last one was {} {place} {}.", spoken(last, now), first.title)
    } else {
        let told = |c: &Recent| {
            let line = c.lines.last().expect("only those with lines are left");
            let place = if c.direct { String::new() } else { format!(" in {}", c.title) };
            format!("{}{place}, {}", bare(&line.who, c), spoken(line.time, now))
        };
        format!("{}.", chats.iter().map(told).collect::<Vec<_>>().join(". "))
    };
    let cards = chats.iter().map(card).collect();
    Ok(Answer { text, shown: Shown { view: "messages", cards }, recent: chats })
}

/// Everyone who wrote to the user alone and waits for an answer, with what they wrote since.
fn waiting(db: &Db, app: Option<&'static str>) -> Result<Answer> {
    const MOST: usize = 6;
    if known_apps(db, app)?.is_empty() {
        return Ok(not_read_yet(app));
    }
    let mut chats = db.chats_since(app, Local::now().timestamp_millis() - 14 * DAY, 80, 30)?;
    chats.retain(|c| !is_mail(&c.network) && c.is_waiting());
    let count = chats.len();
    chats.truncate(MOST);
    for chat in &mut chats {
        let start = chat.lines.iter().rposition(is_user).map_or(0, |at| at + 1);
        chat.lines.drain(..start.max(chat.lines.len().saturating_sub(4)));
    }
    let names: Vec<&str> = chats.iter().map(|c| c.title.as_str()).collect();
    let text = match (count, names.as_slice()) {
        (0, _) => "Nobody. You wrote last with everyone in the last two weeks.".into(),
        (1, [one]) => format!("{one} wrote last and got no answer yet."),
        (n, [first, rest @ ..]) if n <= MOST => {
            let (last, middle) = rest.split_last().expect("more than one");
            let middle: String = middle.iter().map(|m| format!(", {m}")).collect();
            format!("{n} people wrote last and got no answer yet. {first}{middle} and {last}.")
        }
        (n, _) => format!("{n} people wrote last and got no answer yet. The newest are {}.", names.join(", ")),
    };
    let cards = chats.iter().map(card).collect();
    Ok(Answer { text, shown: Shown { view: "messages", cards }, recent: chats })
}

/// Everyone who mentioned something, with their own words.
fn about(db: &Db, app: Option<&'static str>, topics: &[String]) -> Result<Answer> {
    const CHATS: usize = 4;
    const LINES: usize = 3;
    let mut chats = db.chats_about(app, topics)?;
    chats.retain(|c| !is_mail(&c.network));
    let all: usize = chats.iter().map(|c| c.lines.len()).sum();
    let Some((first, line)) = chats.first().and_then(|c| Some((c, c.lines.last()?))) else {
        return Ok(Answer { text: "Nobody wrote about that.".into(), shown: Shown::default(), recent: Vec::new() });
    };
    let who = if is_user(line) { "you" } else { line.who.as_str() };
    let who = if who == SOMEONE { "someone" } else { who };
    let place = if first.direct { String::new() } else { format!(" in {}", first.title) };
    let newest = format!("{who}{place}, {}", spoken(line.time, Local::now()));
    let text = match all {
        1 => format!("Yes, once. It was {newest}."),
        n => format!("Yes, in {n} messages. The newest is from {newest}."),
    };
    chats.truncate(CHATS);
    for chat in &mut chats {
        let old = chat.lines.len().saturating_sub(LINES);
        chat.lines.drain(..old);
    }
    let cards = chats.iter().map(|c| Card { waiting: false, ..card(c) }).collect();
    Ok(Answer { text, shown: Shown { view: "messages", cards }, recent: chats })
}

/// "Tell Tara I'll be there at 5" is a message for Tara. Gives the chat and what to say.
pub fn to_tell(db: &Db, said: &str) -> Result<Option<(String, String)>> {
    const NOBODY: &[&str] = &["me", "us", "them", "him", "her", "my", "your", "the", "a", "an", "it", "everyone", "someone"];
    const NO_ORDER: &[&str] = &["sent", "wrote", "said", "from", "about", "messages", "in", "on", "me", "is", "was", "did"];
    let said: Vec<&str> = said.split_whitespace().collect();
    let low: Vec<String> = said.iter().map(|w| w.to_lowercase()).collect();
    let low: Vec<&str> = low.iter().map(|w| w.trim_end_matches([',', ':'])).collect();
    let (start, asks) = match low.as_slice() {
        ["tell" | "text" | "message" | "dm" | "ping", ..] => (1, false),
        ["ask", ..] => (1, true),
        ["reply" | "write" | "say", "to", ..] => (2, false),
        ["let", _, "know", ..] => (1, false),
        _ => return Ok(None),
    };
    let Some(name) = low.get(start).filter(|w| !NOBODY.contains(w)) else { return Ok(None) };
    let Some(path) = crate::messages::named_chat(db, &low[start..low.len().min(start + 3)].join(" "))? else {
        return Ok(None);
    };
    let id = path.strip_prefix(PREFIX).unwrap_or(&path);
    let Some(chat) = db.one_chat(id, 0, i64::MAX, 1)?.filter(|c| !is_mail(&c.network)) else { return Ok(None) };
    let title = words(&chat.title);
    if !title.iter().any(|w| w == name) {
        return Ok(None);
    }
    let mut from = start + low[start..].iter().take_while(|w| title.iter().any(|t| t == *w)).count();
    from += usize::from(low.first() == Some(&"let") && low.get(from) == Some(&"know"));
    from += usize::from(low.get(from) == Some(&"that"));
    if low.get(from).is_none_or(|w| NO_ORDER.contains(w)) {
        return Ok(None);
    }
    let what = said[from..].join(" ");
    Ok(Some((id.to_string(), if asks { format!("ask {what}") } else { what })))
}

/// If the user wants to reply to someone but wrote last there. A model would answer some old message then.
pub fn nothing_to_answer(db: &Db, said: &str) -> Result<Option<Answer>> {
    let Some(path) = crate::messages::named_chat(db, said)? else { return Ok(None) };
    let id = path.strip_prefix(PREFIX).unwrap_or(&path);
    let Some(last) = db.one_chat(id, 0, i64::MAX, 1)? else { return Ok(None) };
    if crate::messages::unanswered(db, said)?.is_some() || !last.lines.last().is_some_and(is_user) {
        return Ok(None);
    }
    let mut found = chat(db, id, None)?;
    let time = spoken(last.lines[0].time, Local::now());
    let place = if last.direct { format!("to {}", last.title) } else { format!("in {}", last.title) };
    found.text = format!(
        "You wrote last {place}, {time}, so nothing is waiting for a reply. If you want to write anyway, tell me what to say, \
         like \"tell {} I'll be there at 5\".",
        last.title.split_whitespace().next().unwrap_or("them")
    );
    Ok(Some(found))
}

fn chat(db: &Db, id: &str, writer: Option<&str>) -> Result<Answer> {
    const MOST: usize = 8;
    let longest = if writer.is_some() { 200 } else { MOST };
    let Some(mut chat) = db.one_chat(id, 0, i64::MAX, longest)? else { return Ok(not_read_yet(None)) };
    if let Some(writer) = writer {
        chat.lines.retain(|l| l.who == writer);
        let old = chat.lines.len().saturating_sub(5);
        chat.lines.drain(..old);
    }
    let last = chat.lines.last().map_or(0, |l| l.time);
    let whose = match writer {
        Some(writer) => format!("The last from {writer} in {}", chat.title),
        None if chat.direct => format!("Your last messages with {}", chat.title),
        None => format!("The last messages in {}", chat.title),
    };
    let text = format!("{whose}. The newest is from {}.", spoken(last, Local::now()).replace("on ", ""));
    let text = text.replace("from just now", "just in");
    let cards = vec![Card { waiting: false, ..card(&chat) }];
    Ok(Answer { text, shown: Shown { view: "messages", cards }, recent: vec![chat] })
}

/// "Tara (Cricket)" is only Tara next to the name of the chat.
fn bare<'a>(who: &'a str, chat: &Recent) -> &'a str {
    who.strip_suffix(&format!(" ({})", chat.title)).unwrap_or(who)
}

pub fn card(chat: &Recent) -> Card {
    let lines: Vec<Line> = chat
        .lines
        .iter()
        .map(|l| Line {
            // "Rahul (Mun group)" is only needed outside of that group
            who: bare(&l.who, chat).to_string(),
            text: l.text.clone(),
            reply: l.reply.clone(),
            time: l.time,
            pictures: l.pictures.clone(),
        })
        .collect();
    let last = lines.last().cloned().unwrap_or_default();
    Card {
        id: chat.id.clone(),
        title: chat.title.clone(),
        network: chat.network.clone(),
        direct: chat.direct,
        time: last.time,
        waiting: chat.is_waiting(),
        text: if chat.direct && last.who != "You" { last.text } else { format!("{}: {}", last.who, last.text) },
        is_written: false,
        lines,
        face: chat.face.clone(),
    }
}

/// Messages of the same person in a row, with the time of the first one.
#[derive(Debug, PartialEq)]
pub struct Block<'a> {
    pub who: &'a str,
    pub time: i64,
    pub texts: Vec<&'a str>,
}

/// Two messages hours apart are still from one person, and nobody answered in between.
pub fn blocks(lines: &[Said]) -> Vec<Block<'_>> {
    const TOGETHER: i64 = 30 * MINUTE;
    let mut blocks: Vec<Block> = Vec::new();
    let mut last = 0;
    for line in lines {
        match blocks.last_mut() {
            Some(block) if block.who == line.who && line.who != SOMEONE && line.time - last < TOGETHER => {
                block.texts.push(&line.text)
            }
            _ => blocks.push(Block { who: &line.who, time: line.time, texts: vec![&line.text] }),
        }
        last = line.time;
    }
    blocks
}

/// If there is too much to just show the last message.
pub fn needs_words(chat: &Recent) -> bool {
    let new = chat.lines.iter().rposition(is_user).map_or(0, |i| i + 1);
    let new = &chat.lines[new..];
    let length: usize = new.iter().map(|l| l.text.chars().count()).sum();
    new.len() > 2 || length > 160
}

/// The model skips a chat now and then, and then every sentence stands one chat too low. Someone who only wrote in another
/// chat gives that away, and so does a number that nobody wrote here.
pub fn is_about_another(chat: &Recent, all: &[&Recent], sentence: &str) -> bool {
    let said = words(sentence);
    let here: Vec<String> = chat
        .lines
        .iter()
        .flat_map(|l| words(&l.who).into_iter().chain(words(&l.text)).chain(words(&l.reply)))
        .chain(words(&chat.title))
        .collect();
    let is_missing = |w: &String| said.contains(w) && !here.contains(w);
    let others = all.iter().filter(|c| c.id != chat.id).flat_map(|c| c.lines.iter()).filter(|l| !is_user(l));
    let mut names = others.filter_map(|l| words(&l.who).into_iter().next()).filter(|n| n.chars().count() > 2);
    names.any(|n| is_missing(&n))
        || said.iter().any(|w| w.len() > 2 && w.bytes().all(|b| b.is_ascii_digit()) && !here.iter().any(|h| h.contains(w.as_str())))
}

/// Whether a sentence only says things of people who really said them. Small models like to mix that up in short chats.
pub fn is_true(chat: &Recent, sentence: &str) -> bool {
    const SAYS: &[&str] = &[
        "said", "say", "says", "saying", "asked", "ask", "asks", "asking", "replied", "reply", "replies", "answered",
        "answer", "answers", "wrote", "write", "writes", "told", "tell", "tells", "responded", "respond", "responds",
        "confirmed", "confirm", "confirms", "agreed", "agree", "agrees", "mentioned", "mentions", "sent", "send", "sends",
        "suggested", "suggests", "offered", "offers", "want", "wants", "wanted",
    ];
    /// "What you said" and "wants you to answer" say nothing about what the user did
    const NOT_DONE: &[&str] = &["to", "if", "should", "can", "could", "please", "haven't", "havent", "not", "will"];
    let said: Vec<String> =
        sentence.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    let writers: Vec<(&str, String)> = {
        let mut all: Vec<&str> = chat.lines.iter().map(|l| l.who.as_str()).collect();
        all.sort();
        all.dedup();
        if !all.contains(&"You") {
            all.push("You");
        }
        all.into_iter().filter_map(|who| Some((who, words(who).into_iter().next()?))).collect()
    };
    let of = |who: &str| -> Vec<String> {
        chat.lines.iter().filter(|l| l.who == who).flat_map(|l| words(&l.text)).collect()
    };
    // The model only repeats what it was told
    if sentence.contains("not answered since") {
        return false;
    }
    // "Falcon asked" when Falcon is the name of the chat, and nobody in it is called like that
    let title = words(&chat.title);
    let is_writer = |w: &String| writers.iter().any(|(who, _)| words(who).contains(w));
    if let Some(last) = title.last().filter(|t| !chat.direct && !is_writer(t)) {
        let names_chat = |at: usize| said[..=at].ends_with(&title) || title.len() > 1 && said[at] == title[0] && !is_writer(&title[0]);
        let is_doing = |at: usize| said.get(at + 1).is_some_and(|w| SAYS.contains(&w.as_str()) || ["has", "had"].contains(&w.as_str()));
        if (0..said.len()).any(|at| (said[at] == *last || said[at] == title[0]) && names_chat(at) && is_doing(at)) {
            return false;
        }
    }
    for (i, word) in said.iter().enumerate() {
        let Some((who, _)) = writers.iter().find(|(_, first)| first == word) else { continue };
        let Some(verb) = said.get(i + 1).filter(|w| SAYS.contains(&w.as_str())) else { continue };
        let is_you = *who == "You";
        let before = i.checked_sub(1).map(|b| said[b].as_str()).unwrap_or("");
        // "Asks if you want tea" and "wants you to send it" are not about what the user wrote
        if is_you && (!verb.ends_with('d') && !["told", "wrote", "sent"].contains(&verb.as_str()) || NOT_DONE.contains(&before)) {
            continue;
        }
        let own = of(who);
        if own.is_empty() {
            return false;
        }
        // The words behind it have to be theirs, up to the next one who says something
        let end = (i + 2..said.len()).find(|n| writers.iter().any(|(_, first)| *first == said[*n]) && *n > i + 3);
        let claimed = said[(i + 2).min(said.len())..end.unwrap_or(said.len())].iter().filter(|w| w.len() > 1);
        let claimed: Vec<&String> = claimed.collect();
        let hits = |words: &[String]| claimed.iter().filter(|w| words.contains(w)).count();
        let others = writers.iter().filter(|(other, _)| other != who).map(|(other, _)| hits(&of(other))).max();
        if hits(&own) == 0 && others.unwrap_or(0) > 0 {
            return false;
        }
    }
    true
}

fn without_links(text: &str) -> String {
    let is_link = |w: &&str| w.contains("://") || w.starts_with("www.") || w.contains('/') && w.contains('.');
    text.split_whitespace().filter(|w| !is_link(w)).collect::<Vec<_>>().join(" ")
}

/// The messages that say what an answer says, `most` at the most. Photos count if the answer talks about them.
fn keep_fitting(lines: &mut Vec<Line>, answer: &str, most: usize, least: usize) {
    const PHOTOS: [&str; 7] = ["photo", "photos", "picture", "pictures", "image", "video", "forwarded"];
    let all = words(&without_links(answer));
    let told: Vec<&String> = all.iter().filter(|w| w.chars().count() > 3).collect();
    let is_about_photos = told.iter().any(|w| PHOTOS.contains(&w.as_str()));
    let score = |l: &Line| {
        // The parts of an address are no words, they fit to anything that is called alike
        let mut said = words(&without_links(&l.text));
        said.sort();
        said.dedup();
        let shared = said.iter().filter(|w| told.contains(w)).count();
        // The name alone says nothing, but with a word of theirs it does
        let is_named = shared > 0 && words(&l.who).first().is_some_and(|name| all.contains(name));
        shared + usize::from(is_named) + if is_about_photos && !l.pictures.is_empty() { 3 } else { 0 }
    };
    let mut scores: Vec<usize> = lines.iter().map(score).collect();
    scores.sort_by_key(|s| std::cmp::Reverse(*s));
    let least = scores.get(most - 1).copied().unwrap_or(0).max(least);
    lines.retain(|l| score(l) >= least);
    lines.truncate(most);
}

/// The model gets the number of a chat wrong now and then, but not the people. So if the people of an answer wrote in one of
/// the chats, that is the one to show, whatever number stands there.
pub fn with_its_people(all: &[Card], named: Vec<Card>, answer: &str) -> Vec<Card> {
    let told = words(&without_links(answer));
    let fits = |card: &Card| {
        card.lines.iter().any(|l| {
            let is_named = words(&l.who).first().is_some_and(|name| name.chars().count() > 2 && told.contains(name));
            is_named && l.who != "You" && words(&without_links(&l.text)).iter().any(|w| w.chars().count() > 2 && told.contains(w))
        })
    };
    if named.is_empty() || named.iter().any(fits) {
        return named.iter().filter(|c| fits(c) || !named.iter().any(fits)).cloned().collect();
    }
    let others: Vec<Card> = all.iter().filter(|c| fits(c)).take(2).cloned().collect();
    if others.is_empty() { named } else { others }
}

/// The chats of an answer with only the messages it is about, or the last ones if none stands out.
pub fn only_fitting(mut cards: Vec<Card>, answer: &str) -> Vec<Card> {
    for card in &mut cards {
        let last = card.lines.split_off(card.lines.len().saturating_sub(2));
        let mut all = std::mem::take(&mut card.lines);
        all.extend(last.iter().cloned());
        keep_fitting(&mut all, answer, 4, 2);
        card.lines = if all.is_empty() { last } else { all };
    }
    cards
}

/// The messages an answer is about, to show them with it. The model can name the wrong chat, so if nothing in the ones
/// it names fits, the others it read are searched, and there more has to fit.
/// A question about files or pictures has nothing to do with chats, whatever the model names.
pub fn proof(db: &Db, asked: &str, answer: &str, named: &[&Hit], read: &[Hit]) -> Result<Vec<Card>> {
    if pictures::from_chats(asked, Local::now().date_naive()).is_some() {
        // The picture itself is what was asked for, not the words around it
        let mut cards = fitting(db, answer, named, 1)?;
        cards.iter_mut().for_each(|c| c.lines.retain(|l| !l.pictures.is_empty()));
        cards.retain(|c| !c.lines.is_empty());
        return Ok(cards);
    }
    if library::is_about_files(asked) || pictures::names_a_picture(asked) {
        return Ok(Vec::new());
    }
    // Next to a file a chat has to fit well, or the file is what the answer is about
    let is_file = |h: &&Hit| !h.path.starts_with(PREFIX);
    let cards = fitting(db, answer, named, if named.iter().any(is_file) { 4 } else { 2 })?;
    if !cards.is_empty() || named.iter().all(is_file) {
        return Ok(cards);
    }
    fitting(db, answer, &read.iter().collect::<Vec<_>>(), 4)
}

fn fitting(db: &Db, answer: &str, sources: &[&Hit], least: usize) -> Result<Vec<Card>> {
    let mut cards: Vec<Card> = Vec::new();
    for hit in sources {
        let Some(id) = hit.path.strip_prefix(PREFIX) else { continue };
        let Some(chat) = db.one_chat(id, 0, i64::MAX, 2000)?.filter(|c| !is_mail(&c.network)) else { continue };
        let mut found = card(&chat);
        found.waiting = false;
        found.lines.retain(|l| hit.text.contains(&l.text));
        keep_fitting(&mut found.lines, answer, 4, least);
        if found.lines.is_empty() {
            continue;
        }
        match cards.iter_mut().find(|c| c.id == id) {
            Some(known) => {
                known.lines.extend(found.lines);
                known.lines.sort_by_key(|l| l.time);
                known.lines.dedup();
            }
            None => cards.push(found),
        }
    }
    cards.truncate(3);
    Ok(cards)
}

impl Shown {
    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    /// What the cards say, for the Copy button and for the model when the user asks on.
    pub fn as_text(&self) -> String {
        let mut text = String::new();
        let now = Local::now();
        for card in &self.cards {
            if self.view == "news" {
                text.push_str(&format!("{}, {}: {}\n", card.title, card.network, card.text));
                continue;
            }
            text.push_str(&format!("{}, {}\n", card.title, card.network));
            card.lines.iter().for_each(|l| text.push_str(&format!("{} {}: {}\n", when(l.time, now), l.who, l.text)));
        }
        text.trim().to_string()
    }

    pub fn keep(&self) -> Result<String> {
        if self.is_empty() {
            return Ok(String::new());
        }
        let chats = self.cards.iter().map(|c| KeptChat {
            id: c.id.clone(),
            times: c.lines.iter().map(|l| l.time).collect(),
            written: c.is_written.then(|| c.text.clone()),
            waiting: c.waiting,
        });
        Ok(serde_json::to_string(&Kept { view: self.view.into(), chats: chats.collect() })?)
    }

    pub fn restore(db: &Db, kept: &str) -> Result<Self> {
        let Ok(kept) = serde_json::from_str::<Kept>(kept) else { return Ok(Self::default()) };
        let mut cards = Vec::new();
        for old in kept.chats {
            let (Some(from), Some(to)) = (old.times.iter().min(), old.times.iter().max()) else { continue };
            let Some(mut chat) = db.one_chat(&old.id, *from, *to, 2000)? else { continue };
            chat.lines.retain(|l| old.times.contains(&l.time));
            if chat.lines.is_empty() {
                continue;
            }
            let card = Card { waiting: old.waiting, is_written: old.written.is_some(), ..card(&chat) };
            cards.push(Card { text: old.written.unwrap_or_else(|| card.text.clone()), ..card });
        }
        Ok(Self { view: if kept.view == "news" { "news" } else { "messages" }, cards })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::Key;
    use crate::messages::{ME, Message, Talk};
    use std::path::Path;

    fn said(minutes_ago: i64, sender: &str, text: &str) -> Message {
        let time = Local::now().timestamp_millis() - minutes_ago * MINUTE;
        Message { time, sender: sender.into(), text: text.into(), ..Default::default() }
    }

    fn made_up() -> Db {
        let db = Db::open(Path::new(":memory:"), &Key::for_tests()).unwrap();
        let talk =
            |title: &str, app: &str, direct| Talk { title: title.into(), app: app.into(), direct, ..Default::default() };
        let old = 9 * 24 * 60;
        db.keep(&talk("Dev", "Discord", true), &[said(9, "Dev", "join call"), said(3, "Dev", "yo u on?")]).unwrap();
        db.keep(&talk("Tara", "WhatsApp", true), &[said(8, "Tara", "free at 5?"), said(2, ME, "yes")]).unwrap();
        db.keep(&talk("Mun group", "WhatsApp", false), &[said(7, "Kiran", "hi all"), said(4, "Rahul", "who is in")]).unwrap();
        db.keep(&talk("Meera Pillai", "WhatsApp", true), &[said(5, "Meera Pillai", "call me")]).unwrap();
        db.keep(&talk("Falcon", "Slack", false), &[said(old, "Sana", "slides are done")]).unwrap();
        db.keep(&Talk { quiet: true, ..talk("Lift", "Gmail", false) }, &[said(6, "Shop", "Sale")]).unwrap();
        db
    }

    #[test]
    fn news_come_by_app_and_who_waits_is_first() {
        let db = made_up();
        let answer = answer(&db, wish(&db, "whats going on", None).unwrap().unwrap()).unwrap();
        let told: Vec<(&str, &str, bool)> =
            answer.shown.cards.iter().map(|c| (c.title.as_str(), c.text.as_str(), c.waiting)).collect();
        assert_eq!(
            told,
            [
                ("Meera Pillai", "call me", true),
                ("Tara", "You: yes", false),
                ("Mun group", "Rahul: who is in", false),
                ("Dev", "yo u on?", true)
            ]
        );
        assert_eq!(answer.text, "2 people are waiting for your answer. Nothing new in Slack since yesterday.");
        // It comes back from what is stored, but not after the chat is forgotten
        let kept = answer.shown.keep().unwrap();
        assert!(!kept.contains("call me") && !kept.contains("Meera"));
        assert_eq!(Shown::restore(&db, &kept).unwrap(), answer.shown);
        db.forget_chat(&answer.shown.cards[0].id, false).unwrap();
        assert_eq!(Shown::restore(&db, &kept).unwrap().cards.len(), 3);
    }

    #[test]
    fn mails_are_looked_up() {
        let db = made_up();
        let mail = |subject: &str, lines: &[Message]| {
            let talk = Talk { title: subject.into(), app: "Gmail".into(), quiet: true, ..Default::default() };
            db.keep(&talk, lines).unwrap();
        };
        let day = 24 * 60;
        mail("Lease", &[said(20 * day, "Kiran Rao", "The lease is attached"), said(19 * day, ME, "Thanks")]);
        mail("Lunch", &[said(3 * day, "Kiran Rao", "Lunch on Friday?"), said(1, ME, "Sure")]);
        mail("Statement", &[said(40 * day, "Metro Bank", "Your statement is ready")]);
        let ask = |text: &str| wish(&db, text, None).unwrap().map(|w| answer(&db, w).unwrap());
        let titles = |text: &str| -> Vec<String> {
            ask(text).unwrap_or_else(|| panic!("{text}")).shown.cards.into_iter().map(|c| c.title).collect()
        };
        for all in ["what are my latest emails?", "show me my emails", "Just tell me my recent emails.", "whats in my inbox", "summarize my mails"] {
            assert_eq!(titles(all), ["Lift", "Lunch", "Lease", "Statement"], "{all}");
        }
        assert_eq!(titles("what's my latest email?"), ["Lift"]);
        assert_eq!(titles("show me the last 2 emails"), ["Lift", "Lunch"]);
        assert_eq!(titles("any emails from kiran?"), ["Lunch", "Lease"]);
        assert_eq!(titles("the last mail from Metro Bank"), ["Statement"]);
        // The user answered later, but the mail came three days ago
        let one = ask("latest mail from kiran").unwrap();
        assert!(one.text.starts_with("Your newest email is from Kiran Rao, on "), "{}", one.text);
        assert_eq!(one.shown.cards[0].text, "Kiran Rao: Lunch on Friday?");
        assert!(ask("any unread emails?").unwrap().text.starts_with("I can't see which ones you have read. Here are your 4"));
        // The model still has to read for these
        for other in ["is there a mail about the lease?", "did the bank email me", "draft an email to Kiran", "emails from Meghana", "how many emails did I get"] {
            assert!(!matches!(wish(&db, other, None).unwrap(), Some(Wish::Mails(_))), "{other}");
        }
        assert!(ask("whats going on").unwrap().shown.cards.iter().all(|c| c.network != "Gmail"));
        let kept = one.shown.keep().unwrap();
        assert_eq!(Shown::restore(&db, &kept).unwrap(), one.shown);
    }

    #[test]
    fn who_wrote_is_looked_up() {
        let db = made_up();
        let ask = |text: &str| answer(&db, wish(&db, text, None).unwrap().unwrap()).unwrap();
        let now = ask("Who just messaged me?");
        assert!(now.text.starts_with("Dev, 3 minutes ago. Rahul in Mun group, 4 minutes ago. Meera"), "{}", now.text);
        assert_eq!(now.shown.cards[1].lines.iter().map(|l| l.who.as_str()).collect::<Vec<_>>(), ["Kiran", "Rahul"]);
        let slack = ask("who just messaged me on slack");
        assert!(slack.text.starts_with("Nobody in the last hour. The last one was on "), "{}", slack.text);
        assert!(slack.text.ends_with(" in Falcon."), "{}", slack.text);
        assert!(ask("who texted me on telegram").text.starts_with("I don't know Telegram yet"));
    }

    #[test]
    fn who_mentioned_it_is_looked_up() {
        let db = made_up();
        let ask = |text: &str| wish(&db, text, None).unwrap().map(|w| answer(&db, w).unwrap());
        let found = ask("did anyone say something about slides?").unwrap();
        assert!(found.text.starts_with("Yes, once. It was Sana in Falcon, on "), "{}", found.text);
        assert_eq!(found.shown.cards[0].lines.len(), 1);
        assert_eq!(ask("who mentioned the call").unwrap().shown.cards.len(), 2);
        assert_eq!(ask("who was talking about the calls on discord").unwrap().shown.cards.len(), 1);
        // Nothing with that word, so the model looks for the meaning
        assert!(ask("did anyone say something about dinner?").is_none());
        for other in ["did anyone ask if the slides are done", "who is the landlord", "what about the slides"] {
            assert!(ask(other).is_none(), "{other}");
        }
    }

    #[test]
    fn a_chat_says_nothing() {
        let chat = Recent::made_up("Falcon", &["Sana: who comes along?", "Kiran: me"]);
        assert!(!is_true(&chat, "Falcon asked who comes along."));
        assert!(!is_true(&chat, "Falcon has several messages."));
        assert!(!is_true(&chat, "Sana asked who comes along and you have not answered since."));
        assert!(is_true(&chat, "Sana asked in Falcon who comes along."));
        let mun = Recent::made_up("Mun group", &["Sana: who comes along?"]);
        assert!(!is_true(&mun, "Mun group asked who comes along."));
    }

    #[test]
    fn they_are_the_ones_of_the_last_answer() {
        let db = made_up();
        let ask = |text: &str, before: Option<&Shown>| answer(&db, wish(&db, text, before).unwrap().unwrap()).unwrap();
        for text in ["who messaged me most recently", "who texted me last", "who was the last person to message me"] {
            assert!(ask(text, None).text.starts_with("Dev, 3 minutes ago"), "{text}");
        }
        let before = ask("who just messaged me", None).shown;
        for text in ["what did they say", "what did he say exactly?", "show me her messages"] {
            assert_eq!(ask(text, Some(&before)).shown.cards[0].title, "Dev", "{text}");
        }
        let group = Shown { view: "messages", cards: vec![before.cards[1].clone()] };
        let told = ask("what did they say", Some(&group));
        assert_eq!(told.shown.cards[0].lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["who is in"]);
        assert_eq!(wish(&db, "what did they say about the rent", Some(&before)).unwrap(), None);
        db.keep(&Talk { title: "what is my id".into(), app: "Slack".into(), ..Default::default() }, &[said(1, "Sana", "hi")]).unwrap();
        assert_eq!(wish(&db, "what did they say", None).unwrap(), None);
    }

    #[test]
    fn the_people_of_an_answer_beat_a_wrong_number() {
        let chat = |title: &str, who: &str, text: &str| Card {
            title: title.into(),
            lines: vec![Line { who: who.into(), text: text.into(), ..Default::default() }],
            ..Default::default()
        };
        let all = [chat("Project", "Tara", "come for a call today"), chat("lounge", "Kiran", "I can come at 5 to see it")];
        let titles = |named: &[Card], answer: &str| -> Vec<String> {
            with_its_people(&all, named.to_vec(), answer).into_iter().map(|c| c.title).collect()
        };
        assert_eq!(titles(&all[1..], "Tara asked to come for a call today"), ["Project"]);
        assert_eq!(titles(&all, "Tara asked to come for a call today"), ["Project"]);
        assert_eq!(titles(&all[1..], "Someone wants to come at 5"), ["lounge"]);
        assert!(titles(&[], "I found nothing").is_empty());
    }

    #[test]
    fn who_waits_is_looked_up() {
        let db = made_up();
        let found = |said: &str| answer(&db, wish(&db, said, None).unwrap().unwrap()).unwrap();
        for said in ["who is waiting for my answer", "Who do I still need to reply to?", "who haven't I answered"] {
            assert_eq!(found(said).text, "2 people wrote last and got no answer yet. Dev and Meera Pillai.", "{said}");
        }
        assert_eq!(found("who is waiting for my answer on whatsapp").text, "Meera Pillai wrote last and got no answer yet.");
        assert_eq!(found("summarize the last messages from Mun group").shown.cards.len(), 1);
        assert_eq!(found("summarize my whatsapp messages").shown.view, "news");
    }

    #[test]
    fn a_sentence_on_the_wrong_chat_is_noticed() {
        let chat = |id: &str, who: &str, text: &str| Recent {
            id: id.into(),
            title: id.into(),
            lines: vec![Said { who: who.into(), text: text.into(), ..Default::default() }],
            ..Default::default()
        };
        let (one, two) = (chat("Trip", "Arvind Rao", "tickets are here"), chat("Falcon", "Sana", "700 people signed up"));
        let all = [&one, &two];
        assert!(is_about_another(&one, &all, "Sana says that people signed up."));
        assert!(is_about_another(&one, &all, "There are 700 people now."));
        assert!(!is_about_another(&one, &all, "Arvind sent the tickets."));
        assert!(!is_about_another(&two, &all, "Sana says 700 people signed up."));
    }

    #[test]
    fn what_to_tell_someone_is_understood() {
        let db = made_up();
        let told = |said: &str| to_tell(&db, said).unwrap().map(|(_, what)| what);
        assert_eq!(told("tell Tara I can come at 5 not 11").as_deref(), Some("I can come at 5 not 11"));
        assert_eq!(told("Tell meera pillai that it is done").as_deref(), Some("it is done"));
        assert_eq!(told("ask Tara if they have the keys").as_deref(), Some("ask if they have the keys"));
        assert_eq!(told("let tara know I'm late").as_deref(), Some("I'm late"));
        assert_eq!(told("reply to Tara, yes at 5").as_deref(), Some("yes at 5"));
        for said in ["tell me about Tara", "tell Tara", "message Tara sent", "tell Tara about", "reply to Nobody yes", "Tara is late"] {
            assert_eq!(told(said), None, "{said}");
        }
    }

    #[test]
    fn nothing_to_answer_after_the_user_wrote_last() {
        let db = made_up();
        let found = nothing_to_answer(&db, "draft a reply to Tara").unwrap().expect("the user wrote last");
        assert!(found.text.starts_with("You wrote last to Tara, 2 minutes ago"), "{}", found.text);
        assert_eq!(found.shown.cards[0].lines.len(), 2);
        assert!(nothing_to_answer(&db, "draft a reply to Meera Pillai").unwrap().is_none());
        assert!(nothing_to_answer(&db, "draft a reply to someone").unwrap().is_none());
    }

    #[test]
    fn strangers_in_a_channel_did_not_write_to_the_user() {
        let db = made_up();
        let lounge = Talk { title: "lounge".into(), app: "Slack".into(), ..Default::default() };
        db.keep(&lounge, &[said(1, "Stranger", "anyone here?")]).unwrap();
        let ask = |text: &str| answer(&db, wish(&db, text, None).unwrap().unwrap()).unwrap().text;
        assert!(!ask("who messaged me last").contains("Stranger"));
        assert!(ask("who messaged me on slack").contains("Stranger"));
    }

    #[test]
    fn one_chat_is_shown_as_it_is() {
        let db = made_up();
        let ask = |text: &str| wish(&db, text, None).unwrap();
        let lines = |text: &str| -> Vec<String> {
            let answer = answer(&db, ask(text).unwrap()).unwrap();
            answer.shown.cards[0].lines.iter().map(|l| l.text.clone()).collect()
        };
        assert_eq!(lines("What did Meera say?"), ["call me"]);
        assert_eq!(lines("what did Meera and me talk about"), ["call me"]);
        assert_eq!(lines("show me the last messages in the mun group"), ["hi all", "who is in"]);
        assert_eq!(lines("what did Kiran write in mun group"), ["hi all"]);
        // A chat can be called nothing but emojis
        let nameless = Talk { title: "\u{1f525}\u{1f525}".into(), app: "WhatsApp".into(), ..Default::default() };
        db.keep(&nameless, &[said(1, "Kiran", "ok")]).unwrap();
        assert!(db.chat_titles().unwrap().iter().any(|(_, t)| words(t).is_empty()));
        assert_eq!(ask("What did they say?"), None);
        for other in ["What did Meera say about the lift?", "tell Meera I'm late", "what is the rent", "write Tara a message"] {
            assert_eq!(ask(other), None, "{other}");
        }
    }

    #[test]
    fn nobody_gets_the_words_of_someone_else() {
        let chat = Recent::made_up("Dev", &["Dev: join call", "Dev: yo u on?"]);
        for (sentence, right) in [
            ("Dev asked you to join the call and later if you are on.", true),
            ("Dev asked you to join a call and you replied yo u on.", false),
            ("You said yo u on.", false),
            ("Dev wants to know if you want to join.", true),
        ] {
            assert_eq!(is_true(&chat, sentence), right, "{sentence}");
        }
        let chat = Recent::made_up("Mun", &["You: ok see you", "Kiran: bring the badge", "Rahul: hall three is locked"]);
        for (sentence, right) in [
            ("Kiran said to bring the badge, and Rahul says hall three is locked.", true),
            ("Rahul said to bring the badge.", false),
            ("You said ok, and Kiran wants you to bring the badge.", true),
            ("You said the hall is locked.", false),
        ] {
            assert_eq!(is_true(&chat, sentence), right, "{sentence}");
        }
    }

    #[test]
    fn messages_in_a_row_are_one_block() {
        let line = |minute: i64, who: &str, text: &str| Said {
            time: minute * MINUTE,
            who: who.into(),
            text: text.into(),
            ..Default::default()
        };
        let lines = [line(1, "Dev", "a"), line(2, "Dev", "b"), line(300, "Dev", "c"), line(301, "You", "d")];
        let told: Vec<(&str, usize)> = blocks(&lines).iter().map(|b| (b.who, b.texts.len())).collect();
        assert_eq!(told, [("Dev", 2), ("Dev", 1), ("You", 1)]);
    }

    #[test]
    fn links_fit_to_nothing() {
        let line = |text: &str| Line { who: "Kiran".into(), text: text.into(), ..Default::default() };
        let mut lines = vec![line("https://social.example/falcon.books/reels/12"), line("falcon books posted new reels")];
        keep_fitting(&mut lines, "The folder falcon books reels has 12 files.", 4, 2);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].text.starts_with("falcon"));
    }

    #[test]
    fn pictures_from_chats_are_shown() {
        let db = made_up();
        let ask = |text: &str| wish(&db, text, None).unwrap().map(|w| answer(&db, w).unwrap());
        assert!(ask("show me pictures from whatsapp").unwrap().text.starts_with("I have no pictures from WhatsApp yet"));
        assert!(ask("show me pictures from telegram").unwrap().text.starts_with("I don't know Telegram"));
        let photo = |minutes: i64, who: &str| Message { photo: Some(Default::default()), ..said(minutes, who, "(photo)") };
        let talk = Talk { title: "Mun group".into(), app: "WhatsApp".into(), ..Default::default() };
        let kept = db.keep_all(&talk, &[photo(3, "Kiran"), photo(2, "Rahul"), photo(1, "Rahul")]).unwrap();
        for (_, name) in &kept.without_photo {
            db.keep_photo(&kept.chat, name, b"a photo").unwrap();
        }
        let all = ask("show me pictures from whatsapp").unwrap();
        assert_eq!((all.text.as_str(), all.shown.cards[0].lines.len()), ("Here are 3 pictures.", 3));
        assert!(all.shown.cards[0].lines.iter().all(|l| l.pictures.len() == 1));
        let two = ask("what photos did rahul send me").unwrap();
        assert!(two.shown.cards[0].lines.iter().all(|l| l.who == "Rahul") && two.shown.cards[0].lines.len() == 2);
        assert_eq!(ask("show me 2 pictures from the mun group").unwrap().text, "Here are the newest 2 of 3 pictures.");
        // Nobody is called like that, so it is about files
        assert!(ask("photos from goa").is_none());
        let (text, cards) = keep_promise(vec![all.recent[0].clone()]);
        assert_eq!((text.as_str(), cards.len()), ("Here are the newest 3 pictures from your chats.", 1));
        assert!(keep_promise(Vec::new()).1.is_empty());
    }

    #[test]
    fn an_answer_shows_its_messages() {
        let db = made_up();
        let id = db.chat_titles().unwrap().into_iter().find(|(_, t)| t == "Mun group").unwrap().0;
        let text = "10:00 Kiran: hi all\n10:03 Rahul: who is in".to_string();
        let hit = Hit { path: format!("{PREFIX}{id}"), text, ..Default::default() };
        assert!(proof(&db, "who is in", "Nobody said anything.", &[&hit], &[]).unwrap().is_empty());
        db.keep(
            &Talk { title: "Mun group".into(), app: "WhatsApp".into(), ..Default::default() },
            &[said(1, "Rahul", "the delegate badges are at the desk")],
        )
        .unwrap();
        let hit = Hit { text: format!("{}\n10:06 Rahul: the delegate badges are at the desk", hit.text), ..hit };
        let cards = proof(&db, "where are the badges", "Rahul says the badges are at the desk.", &[&hit], &[]).unwrap();
        for asked in ["what files are in the badges folder", "show me the badge pictures"] {
            assert!(proof(&db, asked, "Rahul says the badges are at the desk.", &[&hit], &[]).unwrap().is_empty());
        }
        let file = Hit { path: "C:/files/badges.txt".into(), ..Default::default() };
        assert!(proof(&db, "where are they", "The badges are at the front.", &[&file, &hit], &[]).unwrap().is_empty());
        assert_eq!(cards[0].lines.iter().map(|l| l.who.as_str()).collect::<Vec<_>>(), ["Rahul"]);
        // The model named the chat with Dev, but it read the right one too
        let dev = db.chat_titles().unwrap().into_iter().find(|(_, t)| t == "Dev").unwrap().0;
        let wrong = Hit { path: format!("{PREFIX}{dev}"), text: "10:00 Dev: join call".into(), ..Default::default() };
        let read = [wrong.clone(), hit];
        let cards = proof(&db, "where are the badges", "Rahul says the delegate badges are at the desk.", &[&wrong], &read).unwrap();
        assert_eq!((cards.len(), cards[0].title.as_str()), (1, "Mun group"));
    }
}
