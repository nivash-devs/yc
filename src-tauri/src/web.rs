//! Decides by itself where an answer comes from, the user's own files and chats or the web. Only a question that is about
//! nothing of theirs goes out, and only the words of the question.
use crate::core::Core;
use crate::chat::Turn;
use crate::magic::orders;
use crate::search::{self, words};
use crate::{browser, chat, errand, found, library, messages};
use std::time::Duration;

/// What it says if the files have nothing, see the rules in chat.rs
pub const MISSED: &str = "I couldn't find that in your files";

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Way {
    /// The user's files, chats, mails and meetings
    Own,
    Web,
    /// Something to do on a website
    Errand,
}

/// Looks on the web by itself, unless the user turned that off.
pub fn is_on(core: &Core) -> bool {
    core.browser.ready(None).is_some() && core.db.setting("web").is_ok_and(|s| s != "off")
}

pub async fn way(core: &Core, history: &[Turn], message: &str) -> Way {
    if core.browser.ready(None).is_none() || chat::is_writing(message) {
        return Way::Own;
    }
    if errand::is_errand(message) || goes_on(core, message) {
        return Way::Errand;
    }
    if chat::search_words(message).is_some() {
        return Way::Web;
    }
    if !is_on(core) {
        return Way::Own;
    }
    // "And how old is it" belongs to what was asked before
    if let Some(last) = history.last().filter(|_| chat::follows_up(message)) {
        let was_web = last.sources.iter().any(|s| browser::is_web(&s.path));
        return if was_web && !is_personal(message) { Way::Web } else { Way::Own };
    }
    if !is_public(message)
        || library::is_about_files(message)
        || messages::named_chat(&core.db, message).is_ok_and(|c| c.is_some())
        || found::answer(&core.db, message).is_ok_and(|f| f.is_some())
        || is_in_files(core, message).await
    {
        return Way::Own;
    }
    Way::Web
}

/// "Now go to the docs" after it did something on a website.
fn goes_on(core: &Core, message: &str) -> bool {
    core.browser.last(Duration::from_secs(600)).is_some()
        && (orders::to_press(message) || errand::is_step(message))
        && !is_personal(message)
        && !orders::is_only_open(message)
}

/// If a question is about the user, so it must not leave the computer by itself.
pub fn is_personal(message: &str) -> bool {
    const OWN: &[&str] = &["my", "mine", "i", "im", "ive", "id", "ill", "we", "our", "ours", "us", "myself", "me"];
    // "Tell me" and "find me" say nothing about anybody
    const GIVE: &[&str] = &["tell", "show", "give", "find", "get", "explain", "teach", "let", "help", "to", "for"];
    let said = words(&message.replace(['’', '\''], ""));
    said.iter().enumerate().any(|(i, w)| {
        let is_given = w == "me" && i > 0 && GIVE.contains(&said[i - 1].as_str());
        let is_polite = w == "i" && said.get(i + 1).is_some_and(|n| ["want", "need", "wanna"].contains(&n.as_str()));
        // "How do I tie a tie" is what anybody asks
        let is_anybody = w == "i" && i > 1 && said[i - 2] == "how" && ["do", "can", "should", "would", "could"].contains(&said[i - 1].as_str());
        OWN.contains(&w.as_str()) && !is_given && !is_polite && !is_anybody
    })
}

/// A question that anybody could ask.
pub fn is_public(message: &str) -> bool {
    const ASKS: &[&str] = &[
        "what", "whats", "who", "whos", "when", "whens", "where", "wheres", "which", "how", "hows", "why", "is", "are", "was", "were", "does", "do",
        "did", "can", "should", "will", "has", "have", "find", "tell", "look", "search", "check", "explain", "compare", "show", "give",
        "define", "best", "latest", "news", "weather", "price",
    ];
    // This app, or something that is on the screen or was said before
    const NEAR: &[&str] = &["you", "your", "yourself", "entopia", "this", "that", "these", "those", "it", "they", "he", "she", "them", "here"];
    let lower = message.trim().to_lowercase().replace(['’', '\''], "");
    let bare = orders::without_politeness(&lower);
    let said = words(bare);
    let asks = said.first().is_some_and(|w| ASKS.contains(&w.as_str())) || message.trim_end().ends_with('?');
    asks && said.len() > 1 && said.len() < 40 && !is_personal(message) && !said.iter().any(|w| NEAR.contains(&w.as_str())) && !chat::is_small_talk(message)
}

const COMMON: &[&str] = &[
    "what", "whats", "when", "where", "which", "who", "whos", "how", "why", "does", "did", "the", "and", "for", "are", "was", "were", "is",
    "much", "many", "have", "has", "with", "from", "they", "will", "would", "could", "should", "can", "tell", "find", "show", "give", "look",
    "about", "today", "tomorrow", "now", "right", "currently", "get", "got", "there", "best", "good", "latest", "newest", "next", "last",
    "mean", "means", "explain", "check", "long", "old", "tall", "big", "far", "come", "out", "not", "than", "between",
];

/// If one passage has every word that matters in the question. Then the answer is most likely here already.
pub async fn is_in_files(core: &Core, question: &str) -> bool {
    let asked: Vec<String> = words(question).into_iter().filter(|w| w.chars().count() > 2 && !COMMON.contains(&w.as_str())).collect();
    if asked.is_empty() {
        return true;
    }
    let hits = search::find(core, question).await.unwrap_or_default();
    let same = |a: &str, b: &str| a == b || a.trim_end_matches('s') == b.trim_end_matches('s');
    hits.iter().take(4).any(|hit| {
        let there = words(&format!("{} {}", hit.name, hit.text));
        asked.iter().all(|w| there.iter().any(|t| same(t, w)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_about_the_user_stays_here() {
        for own in ["how do i open my report", "when do i leave", "when is my exam", "what did we agree on", "how much do I owe", "is this true?", "what can you do", "who are you", "hey", "thanks", "the sky is blue", "whats up", "what did she say"] {
            assert!(!is_public(own), "{own}");
        }
        for open in ["who won the last world cup", "tell me the capital of Peru", "what's the weather in Pune tomorrow", "how tall is the Burj Khalifa?", "find me a good pasta recipe", "bro what is quantum tunnelling"] {
            assert!(is_public(open), "{open}");
        }
    }
}
