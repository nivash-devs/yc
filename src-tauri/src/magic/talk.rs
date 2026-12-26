//! A chat app shows what the user wrote on the right and what the others wrote on the left. That tells who said what,
//! which no app says in words.
use super::screen::is_clock;
use crate::messages::{ME, Message};

/// A piece of text and where it stands, from the left edge of the screen.
#[derive(Clone, Debug, Default)]
pub struct Line {
    pub text: String,
    pub left: i32,
    pub right: i32,
    /// How far it is over the message box
    pub over: i32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub is_user: bool,
    /// The writer, where more than one other person writes
    pub who: Option<String>,
    pub text: String,
    /// In milliseconds, 0 if it is not known
    pub time: i64,
}

/// Apps still tell old places for what was scrolled further away than this
const NEAR: i32 = 1300;
/// How many messages are kept
const NEWEST: usize = 24;

/// The messages of an open chat, oldest first. Nothing if it does not look like one. The message box stands under
/// them, from `left` to `right`.
pub fn messages(lines: &[Line], (left, right): (i32, i32)) -> Vec<Said> {
    let mut found: Vec<(i32, i32, String)> = Vec::new();
    let mut parts: Vec<&Line> = Vec::new();
    // The list of the other chats is beside the box, not over it. Next to the box are a few buttons.
    let beside = (right - left) / 8;
    let is_over = |l: &&Line| l.right > left - beside && l.left < right + beside && l.over < NEAR;
    for line in lines.iter().filter(is_over) {
        let text = line.text.trim();
        if !is_clock(text) {
            if !is_noise(text) {
                parts.push(line);
            }
        // Yesterday and the like stand between messages, the time stands at the end of one
        } else if text.contains(|c: char| c.is_ascii_digit())
            && let Some(last) = parts.last()
        {
            let text = parts.iter().map(|p| p.text.trim()).collect::<Vec<_>>().join(" ");
            found.push((last.left.min(line.left), last.right.max(line.right), text));
            parts.clear();
        }
    }
    let left = found.iter().map(|m| m.0).fold(left, i32::min);
    let right = found.iter().map(|m| m.1).fold(right, i32::max);
    // Messages leave room on the other side
    let room = (right - left) / 8;
    let count = found.len();
    let said = found.into_iter().filter_map(|(from, to, text)| {
        let (before, after) = (from - left, right - to);
        let is_user = before > room && before * 2 > after * 3;
        (is_user || after > room && after * 2 > before * 3).then_some(Said { is_user, text, ..Default::default() })
    });
    let mut said: Vec<Said> = said.collect();
    // A mail has times too, but its text goes from one side to the other
    if said.len() < 2 || (count - said.len()) * 3 > said.len() {
        return Vec::new();
    }
    // Everything over the first message ended up in it
    if said.len() > 3 {
        said.remove(0);
    }
    said.split_off(said.len().saturating_sub(NEWEST))
}

/// The messages a chat app names itself, which is better than guessing by the side they stand on.
pub fn from_app(is_direct: bool, messages: Vec<Message>) -> Vec<Said> {
    let newest = messages.len().saturating_sub(NEWEST);
    let said = messages.into_iter().skip(newest).map(|m| {
        let is_user = m.sender == ME;
        let first = m.sender.split_whitespace().next().map(str::to_string);
        Said { is_user, who: first.filter(|_| !is_user && !is_direct), text: m.text, time: m.time }
    });
    said.collect()
}

/// Numbers and marks that stand next to the name of someone who is not saved.
fn is_noise(text: &str) -> bool {
    !text.chars().any(char::is_alphabetic) && (text.starts_with('+') || text.chars().count() < 2)
}

/// What the others wrote since the user last did.
pub fn unanswered(said: &[Said]) -> &[Said] {
    let start = said.iter().rposition(|s| s.is_user).map_or(0, |i| i + 1);
    &said[start..]
}

/// The way the model gets to see it.
pub fn written_out(said: &[Said]) -> String {
    let line = |s: &Said| {
        let who = s.who.as_ref().map(|w| format!("{w} ")).unwrap_or_default();
        format!("{}: {who}{}", if s.is_user { "You" } else { "Them" }, shortened(&s.text))
    };
    let lines = said.iter().map(line);
    lines.collect::<Vec<_>>().join("\n")
}

fn shortened(text: &str) -> String {
    if text.chars().count() <= 600 { text.into() } else { text.chars().take(600).chain(['…']).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, left: i32, right: i32) -> Line {
        Line { text: text.into(), left, right, over: 100 }
    }

    fn chat() -> Vec<Line> {
        vec![
            at("Tara", 70, 110),
            at("7:10 pm", 380, 430),
            at("Yesterday", 820, 890),
            at("~", 515, 527),
            at("Kiran", 527, 598),
            at("+91 00000 00000", 942, 1029),
            at("Are we still on for the match?", 515, 760),
            at("8:12 pm", 780, 824),
            at("yes, 7 at the ground", 1010, 1160),
            at("8:14 pm", 1170, 1214),
            at("ok bring the ball and also the long mat that is in your garage if you can", 515, 1021),
            at("8:15 pm", 985, 1029),
            at("y", 515, 523),
            at("8:15 pm", 530, 574),
        ]
    }

    #[test]
    fn sides_tell_who_wrote() {
        let said = messages(&chat(), (547, 1217));
        assert_eq!(said.iter().map(|s| s.is_user).collect::<Vec<_>>(), [true, false, false]);
        assert_eq!(said[0].text, "yes, 7 at the ground");
        assert_eq!(unanswered(&said).len(), 2);
        assert!(written_out(&said).ends_with("Them: y"));
    }

    #[test]
    fn a_mail_is_not_a_chat() {
        let mail = [
            at("Riya Sen", 450, 520),
            at("10:02", 1200, 1240),
            at("Can you leave the key at the desk? The painter comes back on Monday.", 450, 1230),
            at("Dev", 450, 480),
            at("10:40", 1200, 1240),
        ];
        assert!(messages(&mail, (450, 1230)).is_empty());
        assert!(messages(&[], (0, 0)).is_empty());
    }
}
