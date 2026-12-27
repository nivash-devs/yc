//! Files the user asks for by their kind or their age, like "find my latest pdf". No passage of text says which file is
//! the newest, so the list of files answers that.
use crate::db::{Db, Hit, Picture};
use crate::extract::{Kind, kind_of};
use crate::magic::orders;
use crate::pictures::{NEWEST, Period, period, place_words, same};
use crate::search::words;
use anyhow::Result;
use chrono::{DateTime, Local, NaiveDate};
use std::collections::HashSet;
use std::path::Path;

/// More would only be a list to search through
const MOST: usize = 10;

const PDFS: &[Kind] = &[Kind::Pdf];
const TEXTS: &[Kind] = &[Kind::Word, Kind::OldWord, Kind::OpenText, Kind::Rtf];
const SLIDES: &[Kind] = &[Kind::Slides];
const SHEETS: &[Kind] = &[Kind::Sheet, Kind::Csv];
const NOTES: &[Kind] = &[Kind::Text];
const PAPERS: &[Kind] = &[Kind::Pdf, Kind::Word, Kind::OldWord, Kind::OpenText, Kind::Rtf, Kind::Slides, Kind::Sheet, Kind::Csv, Kind::Text];

/// What people call them, what one of them is called in an answer, and what counts
const NAMES: &[(&[&str], &str, &[Kind])] = &[
    (&["pdf"], "PDF", PDFS),
    (&["ppt", "pptx", "powerpoint", "presentation", "slide", "slideshow", "deck"], "presentation", SLIDES),
    (&["excel", "xlsx", "xls", "spreadsheet", "sheet", "csv"], "spreadsheet", SHEETS),
    (&["docx", "word"], "Word document", TEXTS),
    (&["txt"], "text file", NOTES),
    (&["document", "doc", "file", "download"], "file", PAPERS),
];
const SHOW: &[&str] = &["show", "see", "find", "open", "view", "display", "pull", "get", "give", "bring", "search", "look", "where", "wheres"];
/// The user wants to know or do something with it, not just have it
const OTHERWISE: &[&str] = &[
    "how", "many", "much", "count", "when", "why", "who", "whose", "say", "says", "said", "about", "total", "amount", "number", "price",
    "list", "write", "draft", "reply", "email", "mail", "post", "create", "make", "generate", "edit", "delete", "remove", "rename",
    "send", "sent", "describe", "explain", "compare", "translate", "summarize", "summarise", "summary", "read", "remember", "convert",
    "inside", "chat", "chats", "message", "messages", "folders", "print", "difference", "does", "did", "should",
];
const FILLER: &[&str] = &[
    "a", "all", "an", "and", "any", "are", "at", "bro", "by", "can", "could", "da", "every", "folder", "for", "from", "have", "here",
    "i", "in", "is", "it", "ka", "ke", "ki", "me", "mera", "mere", "meri", "most", "my", "of", "on", "one", "our", "please", "pls", "plz",
    "recently", "rq", "saved", "some", "that", "the", "there", "to", "up", "us", "want", "was", "we", "what", "whats", "which", "with", "you",
    "your", "yo", "need", "named", "called", "made", "edited", "changed", "downloaded", "added",
];

#[derive(Debug, PartialEq)]
struct Wanted {
    /// What one of them is called
    name: &'static str,
    kinds: &'static [Kind],
    /// Words from its name, its folder or its text
    terms: Vec<String>,
    period: Option<Period>,
    is_newest: bool,
    limit: usize,
}

fn wanted(message: &str, today: NaiveDate) -> Option<Wanted> {
    let said = words(message);
    let has = |list: &[&str]| said.iter().any(|w| list.contains(&w.as_str()));
    if said.is_empty() || said.len() > 14 || has(OTHERWISE) || orders::app_named(&said).is_some() {
        return None;
    }
    let (period, mut left) = period(&said, today);
    let bare = |w: &str| if w.len() > 3 { w.strip_suffix('s').unwrap_or(w).to_string() } else { w.to_string() };
    let is_called = |w: &str, names: &[&str]| names.contains(&bare(w).as_str());
    let (names, name, kinds) = NAMES.iter().find(|(names, ..)| left.iter().any(|w| is_called(w, names)))?;
    // "The word that comes last" is about a word
    if *name == "Word document" && !left.iter().any(|w| ["docx", "doc", "docs", "document", "documents", "file", "files"].contains(&w.as_str())) {
        return None;
    }
    let is_newest = left.iter().any(|w| NEWEST.contains(&w.as_str()));
    let count = left.iter().position(|w| w.parse::<usize>().is_ok_and(|n| (1..=MOST).contains(&n)));
    let count = count.map(|place| left.remove(place).parse().unwrap_or(MOST));
    let is_one = !left.iter().any(|w| w.ends_with('s') && w.len() > 3 && is_called(w, names));
    let is_any = |w: &str| is_called(w, names) || NAMES.iter().any(|(n, ..)| ["doc", "document", "file"].contains(&bare(w).as_str()) && n.contains(&"doc"));
    left.retain(|w| {
        let w = w.as_str();
        !is_any(w) && ![SHOW, FILLER, NEWEST].iter().any(|list| list.contains(&w))
    });
    // "Show my files" is about the folders, and "is there a file" about what is in them
    // "Show me the pdf" is about one that came up before
    let is_told = !left.is_empty() || !is_one || count.is_some();
    let is_exact = is_newest || period.is_some() || *name != "file" && has(SHOW) && is_told;
    let is_asked = is_newest || has(SHOW);
    if !is_exact || !is_asked || left.len() > 4 {
        return None;
    }
    let limit = count.unwrap_or(if is_newest && is_one { 1 } else { MOST });
    Some(Wanted { name, kinds, terms: left, period, is_newest, limit })
}

fn date_of(file: &Picture) -> NaiveDate {
    DateTime::from_timestamp_millis(file.modified).unwrap_or_default().with_timezone(&Local).date_naive()
}

/// Those that fit, the newest first.
fn choose(db: &Db, wanted: &Wanted) -> Result<Vec<Picture>> {
    let mut all = db.files(true)?;
    all.retain(|f| {
        kind_of(Path::new(&f.path)).is_some_and(|k| wanted.kinds.contains(&k))
            && wanted.period.as_ref().is_none_or(|p| p.contains(&date_of(f)))
    });
    if !wanted.terms.is_empty() {
        let folders = db.folders()?;
        let inside = wanted.terms.iter().map(|t| db.files_with(t)).collect::<Result<Vec<HashSet<i64>>>>()?;
        let place = |f: &Picture| place_words(&f.path, &folders);
        let is_named = |f: &Picture| wanted.terms.iter().all(|t| place(f).iter().any(|w| same(w, t)));
        // One that is called like that is meant before one that only mentions it
        if all.iter().any(is_named) {
            all.retain(is_named);
        } else {
            all.retain(|f| {
                let place = place(f);
                wanted.terms.iter().zip(&inside).all(|(t, files)| files.contains(&f.file_id) || place.iter().any(|w| same(w, t)))
            });
        }
    }
    all.sort_by_key(|f| std::cmp::Reverse(f.modified));
    Ok(all)
}

fn day(date: NaiveDate, today: NaiveDate) -> String {
    match (today - date).num_days() {
        0 => "today".into(),
        1 => "yesterday".into(),
        _ => date.format("%-d %B %Y").to_string(),
    }
}

/// The files a message asks for with a short answer. Nothing if it asks for something else, or if none is called like that,
/// because then the search may still know what is meant.
pub fn answer(db: &Db, message: &str) -> Result<Option<(String, Vec<Hit>)>> {
    let today = Local::now().date_naive();
    let Some(wanted) = wanted(message, today) else { return Ok(None) };
    let mut found = choose(db, &wanted)?;
    let name = wanted.name;
    if found.is_empty() {
        let when = if wanted.period.is_some() { " from then" } else { "" };
        let text = format!("There is no {name}{when} in the folders you added.");
        return Ok(wanted.terms.is_empty().then_some((text, Vec::new())));
    }
    let total = found.len();
    found.truncate(wanted.limit);
    // Only these can be shown as a picture of their page
    let is_shown = found.iter().all(|f| kind_of(Path::new(&f.path)) == Some(Kind::Pdf));
    let line = |f: &Picture| format!("{}, from {}", f.name, day(date_of(f), today));
    let mark = |place: usize| if is_shown { String::new() } else { format!(" [{}]", place + 1) };
    let text = match found.as_slice() {
        [one] if total == 1 && !wanted.is_newest => format!("Here it is, {}{}", line(one), mark(0)),
        [one] => format!("Your newest {name} is {}{}", line(one), mark(0)),
        several => {
            let lines: Vec<String> = several.iter().enumerate().map(|(i, f)| format!("- {}{}", line(f), mark(i))).collect();
            let first = if several.len() < total { format!("Your newest {} of {total} {name}s", several.len()) } else { format!("Your {name}s, the newest first") };
            format!("{first}\n{}", lines.join("\n"))
        }
    };
    let hits = found.into_iter().map(|f| hit(db, f, is_shown)).collect::<Result<Vec<_>>>()?;
    Ok(Some((text, hits)))
}

/// If a message asks to open such a file, and not only to see which one it is.
pub fn wants_open(message: &str) -> bool {
    orders::to_open(message).is_some_and(|(_, is_sure)| is_sure)
}

fn hit(db: &Db, file: Picture, shown: bool) -> Result<Hit> {
    let known = file.chunk_id.map(|id| db.hit(id)).transpose()?.flatten();
    Ok(match known {
        Some(hit) => Hit { shown, ..hit },
        // One without text has no passage, so it borrows a number no passage can have
        None => Hit {
            chunk_id: -file.file_id,
            file_id: file.file_id,
            page: (kind_of(Path::new(&file.path)) == Some(Kind::Pdf)).then_some(1),
            name: file.name,
            path: file.path,
            modified: file.modified,
            shown,
            ..Hit::default()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    #[test]
    fn files_are_asked_for_in_many_ways() {
        let today = date(2026, 12, 25);
        for (message, name, terms, limit, newest) in [
            ("find my latest pdf", "PDF", vec![], 1, true),
            ("Find my latest PDF.", "PDF", vec![], 1, true),
            ("whats my newest pdf", "PDF", vec![], 1, true),
            ("bro show me my last 3 pdfs", "PDF", vec![], 3, true),
            ("my recent presentations", "presentation", vec![], MOST, true),
            ("open the latest excel sheet", "spreadsheet", vec![], 1, true),
            ("latest word document", "Word document", vec![], 1, true),
            ("find the kaveri invoice pdf", "PDF", vec!["kaveri", "invoice"], MOST, false),
            ("latest pdf in downloads", "PDF", vec!["downloads"], 1, true),
            ("show me the newest file", "file", vec![], 1, true),
            ("show pdfs from yesterday", "PDF", vec![], MOST, false),
        ] {
            let found = wanted(message, today).unwrap_or_else(|| panic!("{message}"));
            let terms: Vec<String> = terms.into_iter().map(String::from).collect();
            assert_eq!((found.name, found.terms, found.limit, found.is_newest), (name, terms, limit, newest), "{message}");
        }
        assert_eq!(wanted("show pdfs from yesterday", today).unwrap().period, Some(date(2026, 12, 24)..=date(2026, 12, 24)));
    }

    #[test]
    fn other_questions_stay_what_they_are() {
        for message in [
            "summarize my latest pdf",
            "how many pdfs do I have",
            "what does the latest pdf say",
            "show my files",
            "show me the pdf",
            "latest files from whatsapp",
            "find the last word",
            "show me my latest photo",
            "what is the rent",
            "write a mail about the latest pdf",
        ] {
            assert_eq!(wanted(message, date(2026, 12, 25)), None, "{message}");
        }
    }
}
