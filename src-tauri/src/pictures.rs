//! Pictures the user asks to see. Finding them needs no writing, so the answer is there at once.
use crate::core::Core;
use crate::db::{Db, Hit, Picture};
use crate::engine::State;
use crate::extract::{Kind, kind_of};
use crate::magic::orders;
use crate::search::words;
use anyhow::Result;
use chrono::{DateTime, Datelike, Days, Local, Months, NaiveDate};
use std::collections::HashSet;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

/// Nobody scrolls through more, and each one has to be opened
const MOST: usize = 60;
/// Pictures that only fit by meaning. The later ones are usually guesses.
const BY_MEANING: usize = 3;
const MIN_SIMILARITY: f32 = 0.45;

const NAMES: &[&str] = &["photo", "picture", "pic", "image", "img", "foto", "screenshot"];
const SHOW: &[&str] = &[
    "show", "see", "find", "open", "view", "display", "pull", "get", "give", "bring", "search", "look", "where",
    "dikha", "dikhao", "dikhana", "dikhado",
];
/// The user wants to know or do something, not just look
const OTHERWISE: &[&str] = &[
    "what",
    "whats",
    "how",
    "many",
    "count",
    "when",
    "why",
    "who",
    "whose",
    "much",
    "say",
    "says",
    "said",
    "text",
    "total",
    "amount",
    "number",
    "price",
    "list",
    "write",
    "draft",
    "reply",
    "respond",
    "caption",
    "email",
    "mail",
    "post",
    "create",
    "make",
    "generate",
    "draw",
    "edit",
    "crop",
    "delete",
    "remove",
    "rename",
    "send",
    "describe",
    "explain",
    "compare",
    "translate",
    "summarize",
    "summarise",
    "read",
    "remember",
];
const SENTENCE: &[&str] = &["is", "are", "was", "were", "i", "can", "could", "should", "did", "does", "has", "looks"];
pub const NEWEST: &[&str] = &["latest", "newest", "last", "recent"];
const POINTERS: &[&str] = &["it", "that", "this", "them", "these", "those", "one"];
const FILLER: &[&str] = &[
    "a", "about", "all", "an", "and", "any", "are", "at", "bro", "by", "can", "could", "da", "do", "every", "file",
    "files", "folder", "folders", "for", "from", "have", "here", "i", "in", "inside", "is", "ka", "ke", "ki", "like",
    "me", "mera", "mere", "meri", "most", "my", "of", "on", "or", "our", "please", "pls", "rq", "saved", "some",
    "taken", "the", "there", "to", "up", "us", "wala", "wali", "want", "was", "we", "where", "which", "with", "you",
    "your",
];
/// Said to agree, or out of habit
const YES: &[&str] = &[
    "yes", "yea", "yeah", "yep", "yup", "ya", "ye", "ok", "okay", "sure", "haan", "han", "go", "ahead", "then", "now", "so",
    "br", "bruh", "man", "plz", "dude", "just", "only",
];
/// Where the words begin that say which ones
const FROM: &[&str] = &["from", "of", "in", "with"];
const CHATS: &[&str] = &["chat", "chats", "message", "messages", "dm", "dms", "group", "groups", "texts"];
const SENT: &[&str] = &["sent", "send", "got", "received", "receive", "share", "shared"];
/// The user wants something else than to look at what came in a chat
const NO_LOOK: &[&str] = &[
    "how", "many", "count", "when", "why", "say", "says", "text", "total", "amount", "number", "price", "write", "draft",
    "reply", "respond", "caption", "email", "mail", "post", "create", "make", "generate", "draw", "edit", "crop", "delete",
    "remove", "rename", "describe", "explain", "compare", "translate", "summarize", "summarise", "read", "remember",
];
const MONTHS: &[&str] = &[
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

pub type Period = RangeInclusive<NaiveDate>;

/// Pictures that came in a chat.
#[derive(Debug, Clone, PartialEq)]
pub struct FromChats {
    pub app: Option<&'static str>,
    /// Who sent them or which chat they are in
    pub terms: Vec<String>,
    pub period: Option<Period>,
    pub limit: usize,
    /// If chats are named, and not only a word that could be a person
    pub is_sure: bool,
}

/// "Show me the pictures from WhatsApp" or "what photos did Tara send me".
pub fn from_chats(message: &str, today: NaiveDate) -> Option<FromChats> {
    const MOST: usize = 12;
    let said = words(message);
    let has = |list: &[&str]| said.iter().any(|w| list.contains(&w.as_str()));
    let is_file = said.iter().any(|w| w.starts_with("screenshot")) || has(&["folder", "folders", "file", "files"]);
    if said.is_empty() || said.len() > 16 || !names_a_picture(message) || is_file || has(NO_LOOK) || said[0] == "send" {
        return None;
    }
    let asks = has(&["what", "whats", "which", "who", "did", "any"]);
    if asks && !has(SENT) && !has(SHOW) && !has(&["any", "new"]) || !asks && !has(SHOW) && said.len() > 7 {
        return None;
    }
    let app = orders::app_named(&said);
    let (period, mut left) = period(&said, today);
    let count = left.iter().position(|w| w.parse::<usize>().is_ok_and(|n| (1..=MOST).contains(&n)));
    let count = count.map(|place| left.remove(place).parse().unwrap_or(MOST));
    let single = has(NEWEST) && !said.iter().any(|w| is_name(w) && w.ends_with('s'));
    const ASKS: &[&str] = &["what", "whats", "which", "who", "did", "does", "new", "has", "app"];
    left.retain(|w| {
        let known = [SHOW, FILLER, NEWEST, POINTERS, YES, CHATS, SENT, ASKS].iter().any(|list| list.contains(&w.as_str()));
        !known && !is_name(w) && orders::app_named(std::slice::from_ref(w)).is_none()
    });
    let is_sure = app.is_some() || has(CHATS);
    let limit = count.unwrap_or(if single { 1 } else { MOST });
    (is_sure || !left.is_empty()).then_some(FromChats { app, terms: left, period, limit, is_sure })
}

/// If a picture file is called like that, or is in a folder that is.
pub fn is_in_files(core: &Db, terms: &[String]) -> Result<bool> {
    let folders = core.folders()?;
    Ok(!terms.is_empty()
        && core.pictures()?.iter().any(|p| {
            let place = place_words(&p.path, &folders);
            terms.iter().all(|t| place.iter().any(|w| same(w, t)))
        }))
}

/// "Yea show them" or "show me 5 from june" right after pictures, said in full. Nothing if it is about something else.
/// `before` are the messages before it with their answers, oldest first. `known` tells if pictures are called like that.
pub fn in_full(before: &[(&str, &str)], message: &str, known: &dyn Fn(&[String]) -> bool) -> Option<String> {
    let today = Local::now().date_naive();
    let mut topic: Option<String> = None;
    let mut offered = false;
    for (asked, answer) in &before[before.len().saturating_sub(8)..] {
        let is_about = names_a_picture(asked) && (wanted(asked, today).is_some() || from_chats(asked, today).is_some());
        topic = match &topic {
            _ if is_about => Some(asked.to_string()),
            Some(topic) => follow(topic, offered, asked, today),
            None => None,
        };
        topic = topic.or_else(|| without_topic(asked, today, known));
        // "Here are 5 pictures" stands under pictures that are there already
        offered = is_promise(answer) && !answer.starts_with("Here ");
    }
    let full = topic.and_then(|topic| follow(&topic, offered, message, today));
    full.or_else(|| without_topic(message, today, known))
}

/// "Show me 5 from goa" without anything before it is about pictures if there are some from there.
fn without_topic(message: &str, today: NaiveDate, known: &dyn Fn(&[String]) -> bool) -> Option<String> {
    let said = words(message);
    if said.iter().any(|w| w.starts_with("file") || w.starts_with("folder")) || orders::app_named(&said).is_some() {
        return None;
    }
    let full = follow("", false, message, today)?;
    let terms = wanted(&full, today)?.terms;
    (!terms.is_empty() && known(&terms)).then_some(full)
}

fn follow(topic: &str, offered: bool, message: &str, today: NaiveDate) -> Option<String> {
    let said = words(message);
    let has = |list: &[&str]| said.iter().any(|w| list.contains(&w.as_str()));
    if said.is_empty() || said.len() > 12 || names_a_picture(message) || has(OTHERWISE) {
        return None;
    }
    let split = |said: &[String]| {
        let at = said.iter().position(|w| FROM.contains(&w.as_str())).unwrap_or(said.len());
        (said[..at].to_vec(), said[at..].to_vec())
    };
    let (head, tail) = split(&said);
    let count = head.iter().find(|w| w.parse::<usize>().is_ok_and(|n| (1..=MOST).contains(&n)));
    // "Show me the invoice from Kaveri" is about an invoice
    let is_plain = |w: &String| {
        Some(w) == count || w == "ones" || [SHOW, FILLER, POINTERS, YES].iter().any(|l| l.contains(&w.as_str()))
    };
    if !head.iter().all(is_plain) {
        return None;
    }
    let asks = has(SHOW) || count.is_some() || has(&["ones", "those", "them", "these"]);
    let is_yes = said.iter().all(|w| YES.contains(&w.as_str()) || FILLER.contains(&w.as_str()));
    if !asks && !(is_yes && offered && tail.is_empty() && has(YES)) {
        return None;
    }
    let number = count.map(|n| format!("{n} ")).unwrap_or_default();
    let which: Vec<String> = tail.into_iter().filter(|w| !YES.contains(&w.as_str()) && !POINTERS.contains(&w.as_str())).collect();
    if which.iter().any(|w| !FILLER.contains(&w.as_str())) {
        return Some(format!("show me {number}pictures {}", which.join(" ")));
    }
    if count.is_none() {
        // The one before was about pictures too, or it would not be the topic
        return Some(topic.to_string());
    }
    let (head, tail) = split(&words(topic));
    let (_, left) = period(&head, today);
    let named = left.into_iter().filter(|w| {
        !is_name(w) && w.parse::<usize>().is_err() && ![SHOW, FILLER, NEWEST, POINTERS, YES].iter().any(|l| l.contains(&w.as_str()))
    });
    let which: Vec<String> = named.chain(tail).collect();
    Some(format!("show me {number}pictures {}", which.join(" ")).trim().to_string())
}

/// If an answer says that there are pictures to see. The model can't show any, so the app has to.
pub fn is_promise(answer: &str) -> bool {
    const SAYS: &[&str] = &[
        "i can show", "can show you", "i found", "ive found", "i have", "here are", "here is", "heres", "want me to show",
        "would you like", "do you want to see", "want to see", "take a look", "let me show", "ill show", "showing you",
    ];
    const NOT: &[&str] = &["no", "not", "couldnt", "cant", "cannot", "didnt", "dont", "without"];
    answer.split(['.', '!', '?', '\n']).any(|sentence| {
        let said = words(sentence);
        let text = format!(" {} ", said.join(" "));
        said.iter().any(|w| is_name(w))
            && SAYS.iter().any(|s| text.contains(&format!(" {s} ")))
            && !said.iter().any(|w| NOT.contains(&w.as_str()))
    })
}

/// The picture files an answer names, if the user asked about pictures.
pub fn told(core: &Core, asked: &str, answer: &str) -> Result<Vec<Hit>> {
    if !names_a_picture(asked) {
        return Ok(Vec::new());
    }
    let answer = answer.to_lowercase();
    let is_told = |p: &Picture| p.name.chars().count() > 5 && answer.contains(&p.name.to_lowercase());
    core.db.pictures()?.into_iter().filter(is_told).take(12).map(|p| hit(core, p)).collect()
}

/// The pictures an answer talks about, from the files it names or the folders in it.
pub fn promised(core: &Core, answer: &str, named: &[&Hit]) -> Result<Vec<Hit>> {
    const MOST: usize = 12;
    let said = words(answer);
    let count = said.iter().find_map(|w| w.parse::<usize>().ok().filter(|n| (1..=MOST).contains(n))).unwrap_or(MOST);
    let is_picture = |h: &&&Hit| kind_of(Path::new(&h.path)) == Some(Kind::Image);
    let mut hits: Vec<Hit> = named.iter().filter(is_picture).map(|h| Hit { shown: true, ..(*h).clone() }).collect();
    if hits.is_empty() {
        let text = format!(" {} ", said.join(" "));
        let is_named = |p: &Picture| {
            let folder = Path::new(&p.path).parent().and_then(|f| f.file_name()).map(|f| words(&f.to_string_lossy()));
            folder.is_some_and(|f| f.join(" ").chars().count() > 3 && text.contains(&format!(" {} ", f.join(" "))))
        };
        let mut found: Vec<Picture> = core.db.pictures()?.into_iter().filter(is_named).collect();
        found.sort_by_key(|p| std::cmp::Reverse((taken(p), p.modified)));
        found.truncate(count);
        hits = found.into_iter().map(|p| hit(core, p)).collect::<Result<_>>()?;
    }
    hits.truncate(count);
    Ok(hits)
}

#[derive(Debug, PartialEq)]
struct Wanted {
    terms: Vec<String>,
    period: Option<Period>,
    screenshots: bool,
    /// What the last answer was about, like "show it to me"
    again: bool,
    limit: usize,
}

/// The answer to a message that asks to see pictures, or nothing if it asks for something else.
pub async fn answer(core: &Core, last: &[Hit], message: &str) -> Result<Option<(String, Vec<Hit>)>> {
    let Some(wanted) = wanted(message, Local::now().date_naive()) else { return Ok(None) };
    if wanted.again {
        let visual = |h: &&Hit| {
            let fits = matches!(kind_of(Path::new(&h.path)), Some(Kind::Image | Kind::Pdf));
            fits && (!wanted.screenshots || is_screenshot(&h.path))
        };
        let hits: Vec<Hit> = last.iter().filter(visual).map(|h| Hit { shown: true, ..h.clone() }).collect();
        if !hits.is_empty() {
            return Ok(Some(("Here it is.".into(), hits)));
        }
        // "Show me that" may mean anything
        if !names_a_picture(message) {
            return Ok(None);
        }
    }
    let all = core.db.pictures()?;
    if all.is_empty() {
        return Ok(Some(("There are no pictures in your folders yet.".into(), Vec::new())));
    }
    let mut found = choose(core, all, &wanted).await?;
    let total = found.len();
    found.truncate(wanted.limit);
    let hits = found.into_iter().map(|p| hit(core, p)).collect::<Result<Vec<_>>>()?;
    let text = match hits.len() {
        0 => "I found no picture like that. I can find pictures by the text in them, their name, folder or date, \
              but not yet by what a photo shows."
            .into(),
        1 => "Here it is.".into(),
        shown if shown < total && wanted.limit == MOST => format!("Here are the newest {shown} of {total} pictures."),
        shown => format!("Here are {shown} pictures."),
    };
    Ok(Some((text, hits)))
}

fn hit(core: &Core, picture: Picture) -> Result<Hit> {
    let known = match picture.chunk_id {
        Some(id) => core.db.hit(id)?,
        None => None,
    };
    Ok(match known {
        Some(hit) => Hit { shown: true, ..hit },
        // A photo without text has no passage, so it borrows a number no passage can have
        None => Hit {
            chunk_id: -picture.file_id,
            file_id: picture.file_id,
            name: picture.name,
            path: picture.path,
            page: None,
            label: "Picture".into(),
            text: String::new(),
            modified: picture.modified,
            opening: String::new(),
            shown: true,
            used: false,
        },
    })
}

/// The pictures that fit best, newest first.
async fn choose(core: &Core, all: Vec<Picture>, wanted: &Wanted) -> Result<Vec<Picture>> {
    let mut dated: Vec<(NaiveDate, Picture)> = all.into_iter().map(|p| (taken(&p), p)).collect();
    if let Some(period) = &wanted.period {
        dated.retain(|(date, _)| period.contains(date));
    }
    dated.sort_by_key(|(date, p)| std::cmp::Reverse((*date, p.modified)));
    let mut pictures: Vec<Picture> = dated.into_iter().map(|(_, p)| p).collect();
    if wanted.terms.is_empty() {
        pictures.retain(|p| !wanted.screenshots || is_screenshot(&p.path));
        return Ok(pictures);
    }

    let folders = core.db.folders()?;
    let mut inside = Vec::new();
    for term in &wanted.terms {
        inside.push(core.db.files_with(term)?);
    }
    let scores: Vec<usize> = pictures
        .iter()
        .map(|p| {
            let place = place_words(&p.path, &folders);
            let fits = |(term, files): &(&String, &HashSet<i64>)| {
                files.contains(&p.file_id) || place.iter().any(|word| same(word, term))
            };
            wanted.terms.iter().zip(&inside).filter(fits).count()
        })
        .collect();
    let best = scores.iter().max().copied().unwrap_or(0);
    let mut kept: Vec<Picture> = Vec::new();
    if best > 0 && best * 2 >= wanted.terms.len() {
        kept = pictures.into_iter().zip(scores).filter(|(_, score)| *score == best).map(|(p, _)| p).collect();
    } else if core.engine.embed_state() == State::Ready
        && let Ok(vector) = core.engine.embed_query(&wanted.terms.join(" ")).await
    {
        let ids: HashSet<i64> = pictures.iter().map(|p| p.file_id).collect();
        for file in core.db.closest_files(&ids, &vector, MIN_SIMILARITY).into_iter().take(BY_MEANING) {
            if let Some(place) = pictures.iter().position(|p| p.file_id == file) {
                kept.push(pictures.swap_remove(place));
            }
        }
    }
    // A screenshot that was sent around is often called something else
    if wanted.screenshots && kept.iter().any(|p| is_screenshot(&p.path)) {
        kept.retain(|p| is_screenshot(&p.path));
    }
    Ok(kept)
}

fn is_screenshot(path: &str) -> bool {
    let path = path.to_lowercase();
    path.contains("screenshot") || path.contains("screen shot")
}

/// The words of a file's name and of the folders it is in, from the added folder down.
pub fn place_words(path: &str, folders: &[PathBuf]) -> Vec<String> {
    let path = Path::new(path);
    let root = folders.iter().find(|f| path.starts_with(f)).and_then(|f| f.parent());
    let below = root.and_then(|root| path.strip_prefix(root).ok()).unwrap_or(path);
    words(&below.with_extension("").to_string_lossy())
}

pub fn same(word: &str, term: &str) -> bool {
    let bare = |w: &str| w.strip_suffix('s').unwrap_or(w).to_string();
    let (word, term) = (letters(word), letters(term));
    bare(&word) == bare(&term) || (term.chars().count() >= 5 && word.starts_with(&term))
}

/// Account names are often written with numbers for letters, like "n0va". People ask for them with the letters.
fn letters(word: &str) -> String {
    if !word.contains(|c: char| c.is_alphabetic()) || !word.contains(|c: char| c.is_ascii_digit()) {
        return word.into();
    }
    let letter = |c| match c {
        '0' => 'o',
        '1' => 'i',
        '3' => 'e',
        '4' => 'a',
        '5' => 's',
        '7' => 't',
        c => c,
    };
    word.chars().map(letter).collect()
}

fn is_name(word: &str) -> bool {
    NAMES.contains(&word.strip_suffix('s').unwrap_or(word))
}

pub fn names_a_picture(message: &str) -> bool {
    words(message).iter().any(|w| is_name(w))
}

/// "What pictures do I have of the shop" is "show pictures of the shop" in other words.
fn without_asking(said: Vec<String>) -> Vec<String> {
    const ASKS: &[&[&str]] = &[&["do", "i", "have"], &["have", "i"], &["are", "there"], &["did", "i", "take"], &["i", "have"]];
    let [first, things, rest @ ..] = said.as_slice() else { return said };
    if !["what", "which"].contains(&first.as_str()) || !is_name(things) {
        return said;
    }
    let ask = ASKS.iter().find(|ask| rest.len() >= ask.len() && rest.iter().zip(**ask).all(|(a, b)| a == b));
    match ask {
        Some(ask) => ["show".into(), things.clone()].into_iter().chain(rest[ask.len()..].iter().cloned()).collect(),
        None => said,
    }
}

fn wanted(message: &str, today: NaiveDate) -> Option<Wanted> {
    let said = without_asking(words(message));
    let has = |list: &[&str]| said.iter().any(|w| list.contains(&w.as_str()));
    if said.is_empty() || said.len() > 25 || has(OTHERWISE) {
        return None;
    }
    let shows = has(SHOW)
        || [&["do", "you", "have"][..], &["is", "there"], &["are", "there"], &["any"]]
            .iter()
            .any(|start| said.iter().zip(*start).filter(|(a, b)| a == *b).count() == start.len());
    let named = said.iter().any(|w| is_name(w));
    if !named && !(shows && has(POINTERS) && said.len() <= 6) {
        return None;
    }
    if !shows && (has(SENTENCE) || said.len() > 7) {
        return None;
    }

    let (period, mut left) = period(&said, today);
    let count = left.iter().position(|w| w.parse::<usize>().is_ok_and(|n| (1..=MOST).contains(&n)));
    let count = count.map(|place| left.remove(place).parse().unwrap_or(MOST));
    let newest = has(NEWEST);
    let single = named && !said.iter().any(|w| is_name(w) && w.ends_with('s'));
    left.retain(|w| {
        let w = w.as_str();
        !is_name(w) && ![SHOW, FILLER, NEWEST, POINTERS].iter().any(|list| list.contains(&w))
    });
    let bare = left.is_empty() && period.is_none() && count.is_none() && !newest;
    // Without a word for pictures, anything more means that something else is wanted
    if !named && !bare {
        return None;
    }
    Some(Wanted {
        again: bare && (has(POINTERS) || (single && !has(&["my", "all", "any", "every", "find", "search"]))),
        limit: count.unwrap_or(if newest && single && left.is_empty() { 1 } else { MOST }),
        screenshots: said.iter().any(|w| w.starts_with("screenshot")),
        terms: left,
        period,
    })
}

/// The time a message names, and the words that do not belong to it.
pub fn period(said: &[String], today: NaiveDate) -> (Option<Period>, Vec<String>) {
    let without = |from: usize, to: usize| [&said[..from], &said[to..]].concat();
    let word = |i: usize| said.get(i).map(String::as_str).unwrap_or("");
    let year = |i: usize| word(i).parse::<i32>().ok().filter(|y| (1990..=today.year() + 1).contains(y));
    let day = |i: usize| {
        let digits = word(i).trim_end_matches(|c: char| c.is_alphabetic());
        digits.parse::<u32>().ok().filter(|d| (1..=31).contains(d))
    };
    let month_of = |first: NaiveDate| first..=first + Months::new(1) - Days::new(1);
    let first_of_month = today.with_day(1).unwrap_or(today);
    for i in 0..said.len() {
        match (word(i), word(i + 1)) {
            ("today", _) => return (Some(today..=today), without(i, i + 1)),
            ("yesterday", _) => {
                let day = today - Days::new(1);
                return (Some(day..=day), without(i, i + 1));
            }
            (which @ ("this" | "last"), unit @ ("week" | "month" | "year")) => {
                let start = match unit {
                    "week" => today - Days::new(today.weekday().num_days_from_monday().into()),
                    "month" => first_of_month,
                    _ => NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap_or(today),
                };
                let before = match unit {
                    "week" => start - Days::new(7),
                    "month" => start - Months::new(1),
                    _ => start - Months::new(12),
                };
                let range = if which == "this" { start..=today } else { before..=start - Days::new(1) };
                return (Some(range), without(i, i + 2));
            }
            _ => {}
        }
        // Dates like 2026-06-02
        if let Some(date) = year(i).and_then(|y| NaiveDate::from_ymd_opt(y, word(i + 1).parse().ok()?, day(i + 2)?)) {
            return (Some(date..=date), without(i, i + 3));
        }
        let name = |m: &&str| **m == *word(i) || (word(i).len() == 3 && m.starts_with(word(i)));
        let Some(month) = MONTHS.iter().position(|m| name(&m)) else { continue };
        let before = i.checked_sub(1).and_then(day).filter(|_| year(i - 1).is_none());
        let after = day(i + 1).filter(|_| year(i + 1).is_none());
        let of = i.checked_sub(1).is_some_and(|p| ["in", "from", "of", "last", "this", "during"].contains(&word(p)));
        let named_day = before.or(after);
        let end = i + 1 + usize::from(before.is_none() && after.is_some());
        let named_year = year(end);
        // Also words of their own
        if ["may", "march", "mar"].contains(&word(i)) && !of && named_day.is_none() && named_year.is_none() {
            continue;
        }
        let from = i - usize::from(before.is_some());
        let to = end + usize::from(named_year.is_some());
        let make = |y: i32| NaiveDate::from_ymd_opt(y, month as u32 + 1, named_day.unwrap_or(1));
        // Without a year it was the last time this month came by
        let start = match named_year {
            Some(y) => make(y),
            None => make(today.year()).filter(|d| *d <= today).or_else(|| make(today.year() - 1)),
        };
        if let Some(start) = start {
            let range = if named_day.is_some() { start..=start } else { month_of(start) };
            return (Some(range), without(from, to));
        }
    }
    // A year alone comes last, "june 2026" is more exact
    if let Some((i, y)) = (0..said.len()).find_map(|i| Some((i, year(i)?)))
        && let (Some(start), Some(end)) = (NaiveDate::from_ymd_opt(y, 1, 1), NaiveDate::from_ymd_opt(y, 12, 31))
    {
        return (Some(start..=end), without(i, i + 1));
    }
    (None, said.to_vec())
}

/// When a picture was taken. Copying a file changes its date, the name that a phone gave it stays.
fn taken(picture: &Picture) -> NaiveDate {
    date_in(&picture.name).unwrap_or_else(|| {
        DateTime::from_timestamp_millis(picture.modified).unwrap_or_default().with_timezone(&Local).date_naive()
    })
}

/// Finds dates like in IMG_20260511_101500.jpg and Screenshot 2026-06-02.png.
fn date_in(name: &str) -> Option<NaiveDate> {
    let bytes = name.as_bytes();
    let number = |from: usize, length: usize| -> Option<u32> {
        let part = bytes.get(from..from + length)?;
        part.iter().all(u8::is_ascii_digit).then(|| std::str::from_utf8(part).ok()?.parse().ok())?
    };
    (0..bytes.len()).filter(|i| *i == 0 || !bytes[i - 1].is_ascii_digit()).find_map(|i| {
        let year = number(i, 4).filter(|y| (2000..2100).contains(y))?;
        let gap = usize::from(matches!(bytes.get(i + 4), Some(b'-' | b'_' | b'.' | b' ')));
        let month = number(i + 4 + gap, 2)?;
        let same_gap = gap == 0 || bytes.get(i + 7) == bytes.get(i + 4);
        let day = number(i + 6 + 2 * gap, 2).filter(|_| same_gap)?;
        NaiveDate::from_ymd_opt(year as i32, month, day)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn ask(message: &str) -> Option<Wanted> {
        // A Friday
        wanted(message, date(2026, 12, 25))
    }

    #[test]
    fn asking_to_see_pictures_is_noticed() {
        for (message, terms) in [
            ("show me the whiteboard photo", vec!["whiteboard"]),
            ("find the screenshot of the UPI payment", vec!["upi", "payment"]),
            ("photos from goa", vec!["goa"]),
            ("do you have any pictures of the shop?", vec!["shop"]),
            ("bro goa trip ki photo dikhao", vec!["goa", "trip"]),
            ("show me all my photos", vec![]),
        ] {
            let wanted = ask(message).unwrap_or_else(|| panic!("{message}"));
            assert_eq!(wanted.terms, terms, "{message}");
            assert!(!wanted.again, "{message}");
        }
        for message in [
            "what does the screenshot say",
            "how many photos do I have",
            "write a caption for the launch photo",
            "show me the total in the screenshot",
            "the picture is wrong",
            "show me when the lease ends",
            "show me that clause about the deposit",
            "hello",
        ] {
            assert_eq!(ask(message), None, "{message}");
        }
    }

    #[test]
    fn the_last_answer_can_be_shown() {
        for message in ["show it to me", "can i see it?", "show me the picture", "open that one"] {
            assert!(ask(message).unwrap().again, "{message}");
        }
    }

    #[test]
    fn following_messages_are_about_the_same_pictures() {
        let first = ("show me my photos", "Here are the newest 60 of 90 pictures.");
        let full = |before: &[(&str, &str)], message: &str| in_full(before, message, &|_| false);
        let known = |before: &[(&str, &str)], message: &str| in_full(before, message, &|t| t == ["nova", "dev"]);
        let start = ("show me 5 from nova,dev", "I couldn't find that.");
        assert_eq!(known(&[], start.0).unwrap(), "show me 5 pictures from nova dev");
        assert_eq!(known(&[start], "yea show them br").unwrap(), "show me 5 pictures from nova dev");
        assert_eq!(known(&[start], "just 2").unwrap(), "show me 2 pictures from nova dev");
        for message in ["show me the files from nova dev", "show me 5 from whatsapp", "what is new from nova dev"] {
            assert_eq!(known(&[], message), None, "{message}");
        }
        assert_eq!(full(&[first], "show me 5 from n0va,dev").unwrap(), "show me 5 pictures from n0va dev");
        assert_eq!(full(&[first], "yea show them to me bro").unwrap(), first.0);
        assert_eq!(full(&[first], "the ones from june").unwrap(), "show me pictures from june");
        let offer = ("show me 5 from n0va,dev", "I can show you 5 pictures from the reels folder.");
        for message in ["yea show them br", "yes", "yea", "show them"] {
            assert_eq!(full(&[first, offer], message).unwrap(), "show me 5 pictures from n0va dev", "{message}");
        }
        assert_eq!(full(&[("goa trip photos", "Here are 20 pictures.")], "just show 3").unwrap(), "show me 3 pictures goa trip");
        // Something else
        for message in ["show me the invoice from Kaveri", "what is written on it", "ok", "thanks", "when is the exam"] {
            assert_eq!(full(&[first], message), None, "{message}");
        }
        assert_eq!(full(&[first, ("when is the exam", "On Friday.")], "show me 5"), None);
        assert_eq!(full(&[], "yea show them"), None);
    }

    #[test]
    fn asking_what_there_is_shows_it() {
        let terms = |m: &str| wanted(m, date(2026, 12, 25)).map(|w| w.terms);
        assert_eq!(terms("what pictures do i have of the shop opening").unwrap(), ["shop", "opening"]);
        assert_eq!(terms("which photos are there from goa").unwrap(), ["goa"]);
        assert!(terms("what screenshots do i have").unwrap().is_empty());
        for message in ["what is in the picture", "what pictures did i delete", "how many pictures do i have", "which photo is best"] {
            assert_eq!(terms(message), None, "{message}");
        }
    }

    #[test]
    fn pictures_from_chats_are_noticed() {
        let ask = |m: &str| from_chats(m, date(2026, 12, 25));
        for (message, app, terms, sure) in [
            ("show me the pictures from whatsapp", Some("WhatsApp"), vec![], true),
            ("any new pics on whatsapp?", Some("WhatsApp"), vec![], true),
            ("what photos did tara send me", None, vec!["tara"], false),
            ("show me the photos in the mun group", None, vec!["mun"], true),
            ("photos from goa", None, vec!["goa"], false),
        ] {
            let found = ask(message).unwrap_or_else(|| panic!("{message}"));
            assert_eq!((found.app, found.terms, found.is_sure), (app, terms.into_iter().map(String::from).collect(), sure), "{message}");
        }
        assert_eq!(ask("show me the latest picture from discord").unwrap().limit, 1);
        for message in ["how many photos are on whatsapp", "send tara the photos", "write a caption for the whatsapp photo", "show my photos"] {
            assert_eq!(ask(message), None, "{message}");
        }
    }

    #[test]
    fn a_promise_is_noticed() {
        assert!(is_promise("I can show you 5 pictures from the @n0va.dev reels folder."));
        assert!(is_promise("I found several pictures in recent WhatsApp chats."));
        for other in ["I found no pictures in your chats.", "The picture is from June.", "I found the invoice. It has a photo."] {
            assert!(!is_promise(other), "{other}");
        }
        assert!(same("n0va", "nova") && same("2026", "2026") && !same("n0va", "neva"));
    }

    #[test]
    fn times_are_understood() {
        for (message, from, to, terms) in [
            ("photos from june", date(2026, 6, 1), date(2026, 6, 30), vec![]),
            ("show me photos from may 2025", date(2025, 5, 1), date(2025, 5, 31), vec![]),
            ("screenshots from 2 june", date(2026, 6, 2), date(2026, 6, 2), vec![]),
            ("show june 2nd pictures", date(2026, 6, 2), date(2026, 6, 2), vec![]),
            ("show pictures from 2026-06-02", date(2026, 6, 2), date(2026, 6, 2), vec![]),
            (
                "show me yesterdays photos and photos from yesterday",
                date(2026, 12, 24),
                date(2026, 12, 24),
                vec!["yesterdays"],
            ),
            ("goa photos from last month", date(2026, 11, 1), date(2026, 11, 30), vec!["goa"]),
            ("photos from last week", date(2026, 12, 14), date(2026, 12, 20), vec![]),
            ("photos of 2024", date(2024, 1, 1), date(2024, 12, 31), vec![]),
        ] {
            let wanted = ask(message).unwrap_or_else(|| panic!("{message}"));
            assert_eq!(
                (wanted.period, wanted.terms),
                (Some(from..=to), terms.into_iter().map(String::from).collect()),
                "{message}"
            );
        }
        assert_eq!(ask("show the photo of the march past").unwrap().terms, ["march", "past"]);
        let three = ask("show me the last 3 screenshots").unwrap();
        assert_eq!((three.limit, three.screenshots, three.again), (3, true, false));
        assert_eq!(ask("show my latest photo").unwrap().limit, 1);
    }

    #[test]
    fn names_tell_when_a_picture_was_taken() {
        for name in
            ["IMG_20260511.jpg", "IMG-20260511-WA0003.jpg", "IMG20260511101500.jpg", "Screenshot 2026-05-11 at 9.png"]
        {
            assert_eq!(date_in(name), Some(date(2026, 5, 11)), "{name}");
        }
        for name in ["photo.jpg", "1718000000000.png", "20269911.jpg", "फोटो २०२६.png", "2026.png"] {
            assert_eq!(date_in(name), None, "{name}");
        }
    }
}
