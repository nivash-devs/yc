//! Chats and mails as cards for the drawer, each with one sentence about it.
use crate::messages::Recent;
use serde::Serialize;

#[derive(Serialize, Clone, Default, Debug, PartialEq)]
pub struct Card {
    pub title: String,
    /// The app a chat is in, empty for a mail
    pub network: String,
    /// When the newest message came, 0 if that is not known
    pub time: i64,
    /// Someone wrote to the user alone and got no answer yet
    pub waiting: bool,
    /// One sentence about it, or the last message until that is written
    pub text: String,
    pub is_written: bool,
    pub lines: Vec<Line>,
    /// The picture of the person or group
    pub face: Option<u32>,
}

#[derive(Serialize, Clone, Default, Debug, PartialEq)]
pub struct Line {
    pub who: String,
    pub text: String,
    pub time: i64,
    /// Numbers to ask for the pictures with
    pub pictures: Vec<u32>,
}

/// `keep` gives a picture its number.
pub fn of_chats(recent: &[Recent], mut keep: impl FnMut(&str) -> u32) -> Vec<Card> {
    let card = |chat: &Recent| {
        let lines: Vec<Line> = chat
            .lines
            .iter()
            .map(|l| Line {
                who: l.who.clone(),
                text: l.text.clone(),
                time: l.time,
                pictures: l.pictures.iter().map(|p| keep(p)).collect(),
            })
            .collect();
        let last = lines.last().cloned().unwrap_or_default();
        Card {
            title: chat.title.clone(),
            network: chat.network.clone(),
            time: last.time,
            waiting: chat.is_waiting(),
            text: if chat.direct { last.text } else { format!("{}: {}", last.who, last.text) },
            is_written: false,
            lines,
            face: chat.face.as_deref().map(&mut keep),
        }
    };
    recent.iter().map(card).collect()
}

/// The cards of the chats that an answer names with [2]. All of them would bury the answer.
pub fn named(cards: Vec<Card>, answer: &str) -> Vec<Card> {
    let is_named = |n: usize| {
        answer
            .split('[')
            .skip(1)
            .filter_map(|p| p.split(']').next())
            .any(|p| p.split(',').any(|p| p.trim() == n.to_string()))
    };
    // The model forgets a number now and then, but not the name
    let says =
        |title: &str| title.chars().count() > 2 && answer.split(|c: char| !c.is_alphanumeric()).any(|w| w == title);
    let cards = cards.into_iter().enumerate().filter(|(i, card)| is_named(i + 1) || says(&card.title));
    cards.map(|(_, card)| Card { is_written: true, ..card }).collect()
}

/// Puts "2. Tara asks for the logo" on the second card.
pub fn fill(cards: &mut [Card], told: &str) {
    for line in told.lines() {
        let line = line.trim().replace("**", "");
        let digits = line.chars().take_while(char::is_ascii_digit).count();
        let Some(card) = line[..digits].parse::<usize>().ok().and_then(|n| cards.get_mut(n.checked_sub(1)?)) else {
            continue;
        };
        let mut text = line[digits..].trim_start_matches(['.', ')', ':', ' ']).trim();
        // The small model likes to repeat the name
        if let Some(rest) = text.strip_prefix(card.title.as_str()).and_then(|t| t.strip_prefix(':')) {
            text = rest.trim();
        }
        if !text.is_empty() {
            card.text = text.to_string();
            card.is_written = true;
        }
    }
}

/// "Metro Bank: Your statement is ready" for each mail.
pub fn of_mails(told: &str) -> Vec<Card> {
    let card = |line: &str| {
        let line = line.trim().trim_start_matches(['-', '*', ' ']).replace("**", "");
        let (from, text) = line.split_once(": ")?;
        let is_name = !from.is_empty() && from.chars().count() < 60;
        is_name.then(|| Card {
            title: from.trim().into(),
            text: text.trim().into(),
            is_written: true,
            ..Default::default()
        })
    };
    told.lines().filter_map(card).collect()
}

/// For the Copy button.
pub fn as_text(cards: &[Card]) -> String {
    cards.iter().map(|c| format!("{}: {}", c.title, c.text)).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_go_on_their_cards() {
        let card = |title: &str| Card { title: title.into(), text: "raw".into(), ..Default::default() };
        let mut cards = [card("Riya Sen"), card("Cricket"), card("Dev")];
        fill(&mut cards, "1. Riya Sen: Is coming at 6.\n2) Match moved to 7:30.\n9. Nobody\nHello\n3.");
        let texts: Vec<(&str, bool)> = cards.iter().map(|c| (c.text.as_str(), c.is_written)).collect();
        assert_eq!(texts, [("Is coming at 6.", true), ("Match moved to 7:30.", true), ("raw", false)]);
        assert_eq!(as_text(&cards[..1]), "Riya Sen: Is coming at 6.");
    }

    #[test]
    fn only_named_chats_are_shown() {
        let card = |title: &str| Card { title: title.into(), ..Default::default() };
        let titles = |answer: &str| -> Vec<String> {
            named(vec![card("A"), card("B"), card("C")], answer).into_iter().map(|c| c.title).collect()
        };
        assert_eq!(titles("Ravi wants to meet [2]. Sana too [3, 1]."), ["A", "B", "C"]);
        assert_eq!(titles("Ravi wants to meet [2]."), ["B"]);
        assert_eq!(named(vec![card("Ravi"), card("Tara")], "Ravi wants to meet.").len(), 1);
        assert!(titles("I found nothing about that.").is_empty());
    }

    #[test]
    fn mails_become_cards() {
        let cards = of_mails("Riya Sen: Asks for the keys: today.\n- Metro Bank: Statement is ready.\nNothing else");
        let read: Vec<(&str, &str)> = cards.iter().map(|c| (c.title.as_str(), c.text.as_str())).collect();
        assert_eq!(read, [("Riya Sen", "Asks for the keys: today."), ("Metro Bank", "Statement is ready.")]);
    }
}
