//! Mails as cards for the drawer, and the sentences the model writes for the cards of chats.
use crate::messages::Recent;
use crate::recap::{self, Card};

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

/// Puts "2. Tara asks for the logo" on the card of the second chat. Only whole lines count, and a sentence that gives
/// someone the words of someone else is left out. The last message stays there then.
pub fn fill(cards: &mut [Card], chats: &[&Recent], told: &str, is_done: bool) {
    let end = if is_done { told.len() } else { told.rfind('\n').unwrap_or(0) };
    for line in told[..end].lines() {
        let line = line.trim().replace("**", "");
        let digits = line.chars().take_while(char::is_ascii_digit).count();
        let Some(chat) = line[..digits].parse::<usize>().ok().and_then(|n| chats.get(n.checked_sub(1)?)) else {
            continue;
        };
        let Some(card) = cards.iter_mut().find(|c| c.id == chat.id) else { continue };
        let mut text = line[digits..].trim_start_matches(['.', ')', ':', ' ']).trim();
        // The small model likes to repeat the name
        if let Some(rest) = text.strip_prefix(card.title.as_str()).and_then(|t| t.strip_prefix(':')) {
            text = rest.trim();
        }
        if !text.is_empty() && recap::is_true(chat, text) && !recap::is_about_another(chat, chats, text) {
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
        let chat = |id: &str, line: &str| Recent { id: id.into(), ..Recent::made_up(id, &[line]) };
        let chats = [chat("Riya Sen", "Riya Sen: coming at 6"), chat("Cricket", "Dev: 7:30 now"), chat("Dev", "Dev: join call")];
        let mut cards: Vec<Card> = chats.iter().map(recap::card).collect();
        let chats: Vec<&Recent> = chats.iter().collect();
        let told = "1. Riya Sen: Is coming at 6.\n2) Match moved to 7:30.\n9. Nobody\nHello\n3. You said to join the call";
        fill(&mut cards, &chats, told, false);
        assert!(!cards[2].is_written && cards[1].is_written);
        fill(&mut cards, &chats, told, true);
        let texts: Vec<(&str, bool)> = cards.iter().map(|c| (c.text.as_str(), c.is_written)).collect();
        // The last one was not said by the user
        assert_eq!(texts, [("Is coming at 6.", true), ("Match moved to 7:30.", true), ("Dev: join call", false)]);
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
