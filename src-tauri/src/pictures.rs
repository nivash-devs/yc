//! Pictures the user asks to see. Finding them needs no writing, so the answer is there at once.
use crate::core::Core;
use crate::db::{Hit, Picture};
use crate::engine::State;
use crate::extract::{Kind, kind_of};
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
const NEWEST: &[&str] = &["latest", "newest", "last", "recent"];
const POINTERS: &[&str] = &["it", "that", "this", "them", "these", "those", "one"];
const FILLER: &[&str] = &[
    "a", "about", "all", "an", "and", "any", "are", "at", "bro", "by", "can", "could", "da", "do", "every", "file",
    "files", "folder", "folders", "for", "from", "have", "here", "i", "in", "inside", "is", "ka", "ke", "ki", "like",
    "me", "mera", "mere", "meri", "most", "my", "of", "on", "or", "our", "please", "pls", "rq", "saved", "some",
    "taken", "the", "there", "to", "up", "us", "wala", "wali", "want", "was", "we", "where", "which", "with", "you",
    "your",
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

type Period = RangeInclusive<NaiveDate>;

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
fn place_words(path: &str, folders: &[PathBuf]) -> Vec<String> {
    let path = Path::new(path);
    let root = folders.iter().find(|f| path.starts_with(f)).and_then(|f| f.parent());
    let below = root.and_then(|root| path.strip_prefix(root).ok()).unwrap_or(path);
    words(&below.with_extension("").to_string_lossy())
}

fn same(word: &str, term: &str) -> bool {
    let bare = |w: &str| w.strip_suffix('s').unwrap_or(w).to_string();
    bare(word) == bare(term) || (term.chars().count() >= 5 && word.starts_with(term))
}

fn is_name(word: &str) -> bool {
    NAMES.contains(&word.strip_suffix('s').unwrap_or(word))
}

fn names_a_picture(message: &str) -> bool {
    words(message).iter().any(|w| is_name(w))
}

fn wanted(message: &str, today: NaiveDate) -> Option<Wanted> {
    let said = words(message);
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
fn period(said: &[String], today: NaiveDate) -> (Option<Period>, Vec<String>) {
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
