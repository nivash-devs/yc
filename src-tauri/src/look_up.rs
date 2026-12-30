//! Answers a question from the web, for the window and for the panel beside a page. Reading and writing is what takes long
//! on a normal computer. So a single fact comes from what the search engine shows already, while the pages still load.
use crate::chat::{self, Turn};
use crate::core::Core;
use crate::magic::news::ask;
use crate::db::Hit;
use crate::search::words;
use crate::{browser, errand};
use anyhow::{Context, Result, bail};
use std::pin::pin;

pub enum News<'a> {
    Doing(&'a str),
    /// The pages it goes by. Later ones take the place of earlier ones
    Sources(&'a [Hit]),
    Text(&'a str),
}

/// What a search engine shows about these is often from last week.
const CHANGES: &[&str] = &[
    "latest", "newest", "current", "currently", "today", "tonight", "now", "yesterday", "tomorrow", "week", "weather", "price", "prices", "cost",
    "costs", "version", "score", "stock", "live", "open", "news", "recent", "recently",
];

pub async fn answer(core: &Core, history: &[Turn], question: &str, today: &str, tell: &(impl Fn(News<'_>) + Sync)) -> Result<(String, Vec<Hit>)> {
    let link = core.browser.ready(None).context(browser::NOT_CONNECTED)?;
    if let Some(text) = clock(question, chrono::Utc::now()) {
        tell(News::Text(&text));
        return Ok((text, Vec::new()));
    }
    crate::usage::count(&core.db, crate::usage::Used::Web);
    let asked = chat::to_look_up(history, question);
    tell(News::Doing("Searching the web"));
    let results = async {
        let results = browser::results(core, link, &asked).await;
        if results.is_ok() && !core.is_awake() {
            tell(News::Doing("Waking up the AI"));
        }
        results
    };
    // The AI can wake up while the search runs
    let (results, woke) = tokio::join!(results, core.wake());
    let mut results = results?;
    woke?;
    let said = words(&asked);
    let is_changing = said.iter().any(|w| CHANGES.contains(&w.as_str()));
    // What something costs is known best by whoever sells it
    let is_theirs = |r: &browser::Result_| browser::host_of(&r.url).is_some_and(|h| h.split('.').rev().nth(1).is_some_and(|own| said.iter().any(|w| w == own)));
    if is_changing {
        results.sort_by_key(|r| !is_theirs(r));
    }
    let results = results;
    let mut there = errand::on_unknown_site(&asked, &results);
    if there.is_none()
        && let Some((what, site)) = errand::maybe_on_site(&asked)
        && errand::is_website(core, &asked, &site).await
    {
        there = Some(format!("search for {what} on {site}"));
    }
    if history.is_empty()
        && let Some(there) = there
        && let Ok(came) = Box::pin(errand::run(core, &there, None, &|step: &str| tell(News::Doing(step)))).await
    {
        let hits: Vec<Hit> = came.from.iter().enumerate().map(|(at, (url, title))| browser::hit(at, url, title, String::new())).collect();
        tell(News::Sources(&hits));
        tell(News::Text(&came.text));
        return Ok((came.text, hits));
    }
    let first: Vec<Hit> = results.iter().take(3).enumerate().map(|(at, r)| browser::hit(at, &r.url, &r.title, r.about.clone())).collect();
    tell(News::Sources(&first));
    tell(News::Doing("Reading what it found"));

    let is_quick = errand::is_one_thing(&asked) && !is_changing;
    let mut reading = pin!(browser::read_results(core, link, &results, &asked, if browser::is_how_to(&asked) { 800 } else { 480 }));
    let mut read = None;
    if is_quick {
        let mut quick = pin!(quickly(core, &asked, &results));
        let told = loop {
            tokio::select! {
                told = &mut quick => break told,
                hits = &mut reading, if read.is_none() => read = Some(hits),
            }
        };
        if let Some((text, hits)) = told {
            tell(News::Sources(&hits));
            tell(News::Text(&text));
            return Ok((text, hits));
        }
    }
    let hits = match read {
        Some(hits) => hits,
        None => reading.await,
    };
    if errand::is_one_thing(&asked)
        && let Some((text, hits)) = fact(core, &asked, hits.iter().take(2).cloned().collect()).await
    {
        tell(News::Sources(&hits));
        tell(News::Text(&text));
        return Ok((text, hits));
    }
    if hits.is_empty() {
        bail!("I found pages, but couldn't read any of them");
    }
    tell(News::Sources(&hits));
    let prepared = chat::prepare_from(core, history, question, today, hits.clone())?;
    let mut text = String::new();
    let mut sent = 0;
    // What the pages don't say isn't said right away, there may be another way
    let is_open = |text: &str| MISSED.starts_with(text.trim()) || text.trim().starts_with(MISSED);
    chat::reply_from_pages(core, &prepared, |more| {
        text.push_str(more);
        if !is_open(&text) {
            tell(News::Text(&text[sent..]));
            sent = text.len();
        }
    })
    .await?;
    if text.trim().starts_with(MISSED) && !is_changing && !errand::is_lookup(&asked) {
        tell(News::Doing("The pages don't say it, so the AI answers by itself"));
        text = by_heart(core, &asked, tell).await?;
    } else if sent < text.len() {
        tell(News::Text(&text[sent..]));
    }
    Ok((text, hits))
}

const MISSED: &str = "I couldn't find that there";
const KNOWN: &str = "You answer a question from what you know, in at most three short sentences. The first sentence is the answer. If you aren't \
sure, write only NOT SURE.";

/// Things that don't change, like why the sky is blue. It says where that comes from, because nobody can look it up.
async fn by_heart(core: &Core, asked: &str, tell: &(impl Fn(News<'_>) + Sync)) -> Result<String> {
    let mut text = String::new();
    core.generate(&ask(KNOWN, &[], asked), 140, None, |more| text.push_str(more)).await?;
    let text = match text.trim() {
        "" => format!("{MISSED}."),
        known if known.to_uppercase().contains("NOT SURE") => format!("{MISSED}."),
        known => format!("{known}\n\nThe pages I found don't say it, so this is what the AI knows by itself."),
    };
    tell(News::Text(&text));
    Ok(text)
}

/// "What time is it in Oslo" only needs a clock and the list of time zones.
pub fn clock(question: &str, now: chrono::DateTime<chrono::Utc>) -> Option<String> {
    const CALLED: &[(&str, &str)] = &[
        ("india", "kolkata"), ("delhi", "kolkata"), ("new delhi", "kolkata"), ("mumbai", "kolkata"), ("bangalore", "kolkata"), ("bengaluru", "kolkata"),
        ("chennai", "kolkata"), ("hyderabad", "kolkata"), ("hanoi", "ho chi minh"), ("vietnam", "ho chi minh"), ("ho chi minh city", "ho chi minh"),
        ("saigon", "ho chi minh"), ("japan", "tokyo"), ("osaka", "tokyo"), ("korea", "seoul"), ("south korea", "seoul"), ("china", "shanghai"),
        ("beijing", "shanghai"), ("shenzhen", "shanghai"), ("germany", "berlin"), ("munich", "berlin"), ("frankfurt", "berlin"), ("france", "paris"),
        ("uk", "london"), ("england", "london"), ("italy", "rome"), ("milan", "rome"), ("spain", "madrid"), ("barcelona", "madrid"),
        ("san francisco", "los angeles"), ("sf", "los angeles"), ("la", "los angeles"), ("california", "los angeles"), ("seattle", "los angeles"),
        ("las vegas", "los angeles"), ("nyc", "new york"), ("new york city", "new york"), ("boston", "new york"), ("miami", "new york"),
        ("washington dc", "new york"), ("atlanta", "new york"), ("austin", "chicago"), ("dallas", "chicago"), ("houston", "chicago"),
        ("abu dhabi", "dubai"), ("uae", "dubai"), ("thailand", "bangkok"), ("nepal", "kathmandu"), ("pakistan", "karachi"), ("geneva", "zurich"),
    ];
    let said = words(question);
    let at = said.iter().rposition(|w| w == "in")?;
    let asks = said[..at].iter().all(|w| ["what", "whats", "s", "time", "is", "it", "the", "current", "local", "right", "now", "tell", "me"].contains(&w.as_str()));
    if !asks || !said[..at].iter().any(|w| w == "time") {
        return None;
    }
    let mut place = said[at + 1..].to_vec();
    while place.last().is_some_and(|w| ["now", "right", "today", "currently"].contains(&w.as_str())) {
        place.pop();
    }
    let place = place.join(" ");
    let city = CALLED.iter().find(|(called, _)| *called == place).map_or(place.as_str(), |(_, city)| city);
    let is_it = |zone: &&chrono_tz::Tz| zone.name().contains('/') && words(&zone.name().rsplit('/').next().unwrap_or_default().replace('_', " ")).join(" ") == city;
    let zone = chrono_tz::TZ_VARIANTS.iter().find(is_it)?;
    let name = place.split(' ').map(|w| if w.len() < 4 && ["uk", "uae", "nyc", "la", "sf", "dc"].contains(&w) { w.to_uppercase() } else { w.chars().take(1).flat_map(char::to_uppercase).chain(w.chars().skip(1)).collect() });
    Some(format!("It is {} in {}.", now.with_timezone(zone).format("%-I:%M %p on %A, %-d %B"), name.collect::<Vec<_>>().join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_sentences_are_left_out() {
        let full = "The lamp was made by Tara Rao, who had a small workshop near the river in Falcon.";
        assert_eq!(whole(&format!("{full} Others name Kiran …")), full);
        assert_eq!(whole(full), full);
        assert_eq!(whole("Only one line without an end"), "Only one line without an end");
    }

    #[test]
    fn the_clock_knows_other_places() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-01-10T12:00:00Z").unwrap().to_utc();
        assert_eq!(clock("What time is it in New York?", now).as_deref(), Some("It is 7:00 AM on Saturday, 10 January in New York."));
        assert_eq!(clock("whats the time in hanoi right now", now).as_deref(), Some("It is 7:00 PM on Saturday, 10 January in Hanoi."));
        assert_eq!(clock("what time does the shop in london open", now), None);
        assert_eq!(clock("what is time in physics", now), None);
    }
}

/// One fact out of the few lines the search engine shows about each page, if they have it.
async fn quickly(core: &Core, asked: &str, results: &[browser::Result_]) -> Option<(String, Vec<Hit>)> {
    let hits: Vec<Hit> = results
        .iter()
        .filter(|r| r.about.len() > 60 && errand::says_it(&r.title, &r.about, asked))
        .take(3)
        .enumerate()
        .map(|(at, r)| browser::hit(at, &r.url, &r.title, whole(chat::cut(&r.about, 420)).to_string()))
        .collect();
    // One page alone can be wrong
    if hits.len() < 2 { None } else { fact(core, asked, hits).await }
}

/// Without the sentence that is cut off at the end. Half a name in it would be told as a whole one.
fn whole(text: &str) -> &str {
    let text = text.trim();
    if text.ends_with(['.', '!', '?']) && !text.ends_with("..") {
        return text;
    }
    match [". ", "! ", "? "].iter().filter_map(|end| text.rfind(end)).max() {
        Some(at) if at > 60 => &text[..=at],
        _ => text,
    }
}

/// One sentence, and only if it holds against what the pages say.
async fn fact(core: &Core, asked: &str, hits: Vec<Hit>) -> Option<(String, Vec<Hit>)> {
    let page = hits.iter().map(|h| format!("{}\n{}", h.name, h.text)).collect::<Vec<_>>().join("\n\n");
    let text = errand::told_by(core, "", &page, asked).await.ok()?;
    let from = chat::origins(asked, &text, &hits);
    let cites: String = from.iter().take(2).map(|at| format!(" [{}]", at + 1)).collect();
    Some((format!("{text}{cites}"), hits))
}
