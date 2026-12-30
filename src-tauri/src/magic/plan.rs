//! Turns one sentence into all the things the user wants, in order. There is no limit to how many. The list is made from the
//! user's own words only, before anything is read, so no mail or message can add to it.
use super::orders;
use crate::chat::cut;
use crate::search::harmless;
use serde_json::{Value, json};

#[derive(Debug, PartialEq)]
pub enum Plan {
    /// Clear from the words alone
    Steps(Vec<String>),
    /// The model has to read it
    Unclear,
}

/// Where one thing can end and the next begin. The longer ones come first.
const JOINTS: &[&str] = &[
    ". and then ",
    ", and then ",
    " and then ",
    " and after that ",
    ". after that ",
    ", after that ",
    " after that ",
    ". then ",
    ", then ",
    " then ",
    ". and also ",
    ", and also ",
    " and also ",
    ". also ",
    ", also ",
    " also ",
    ". and ",
    ", and ",
    " and ",
    " & ",
    "? ",
    "! ",
    ". ",
    "; ",
    ", ",
];

pub fn plan(said: &str) -> Plan {
    let mut steps: Vec<String> = Vec::new();
    let mut unclear = false;
    for (joint, piece) in pieces(said) {
        // "Idk, find me a lamp"
        if steps.is_empty() && orders::without_politeness(&piece.to_lowercase()).trim().is_empty() {
            continue;
        }
        let kind = orders::kind(piece);
        let Some(last) = steps.last_mut() else {
            steps.push(piece.to_string());
            continue;
        };
        let before = orders::kind(last);
        let is_next = match (before, kind) {
            (_, None) => false,
            // "Tell her yes and ask when" is one message
            (Some(orders::Kind::Write), Some(orders::Kind::Write)) => joint.contains("then"),
            // "Tell him to open the file" and "reply yes and open the file" look the same from here
            (Some(orders::Kind::Write), Some(_)) => {
                unclear |= !joint.contains("then");
                true
            }
            // "What is the rent and when is it due" is one question
            (Some(orders::Kind::Ask | orders::Kind::Look), Some(orders::Kind::Ask)) => false,
            _ => true,
        };
        if is_next {
            steps.push(piece.to_string());
        } else {
            last.push_str(joint);
            last.push_str(piece);
        }
    }
    let starts_unclear = steps.first().is_some_and(|s| orders::kind(s).is_none());
    if unclear || starts_unclear && (steps.len() > 1 || has_joint(said) && orders::names_a_place(said)) {
        return Plan::Unclear;
    }
    Plan::Steps(steps.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
}

fn has_joint(said: &str) -> bool {
    pieces(said).len() > 1
}

/// Each piece with what stood before it.
fn pieces(said: &str) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    let (mut joint, mut from, mut at) = ("", 0, 0);
    while at < said.len() {
        let rest = &said[at..];
        let next = JOINTS.iter().find(|j| rest.get(..j.len()).is_some_and(|r| r.eq_ignore_ascii_case(j)));
        if let Some(next) = next.filter(|_| at > from) {
            found.push((joint, &said[from..at]));
            joint = &said[at..at + next.len()];
            at += next.len();
            from = at;
        } else {
            at += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    found.push((joint, &said[from..]));
    found
}

const RULES: &str = "You split what the user says into separate orders for a computer assistant, in the order they should happen. \
Give as many as the user asks for, never fewer and never more. Write each as one short sentence that is clear on its own, so put \
the name in place of \"it\", \"that\" or \"there\". Keep names, times and the user's wishes exact.
The assistant can: open an app, a website, a folder or a file. Search a website. Tell what is new in the emails. Tell what is new \
in the messages. Look something up in the emails, the messages or the files. Summarize the screen. Write a reply or a text. Fix a \
text. Do something in an app, on a website or in the settings.
Something the user dictates as a message is one order, so repeat it word for word.";
const EXAMPLES: [(&str, &[&str]); 5] = [
    (
        "i need chrome and spotify and whatever came in on whatsapp, and if theres a mail about the invoice tell me",
        &["Open Chrome", "Open Spotify", "Summarize my new WhatsApp messages", "Look for the invoice in my emails"],
    ),
    ("reply that I'm in and open the calendar", &["Reply that I'm in", "Open the calendar"]),
    ("yes but only at 8, and I'll bring the mail with me", &["yes but only at 8, and I'll bring the mail with me"]),
    (
        "ok so first the rent agreement I want to see it, what's the notice period, then write Meera that we're leaving and put youtube on",
        &[
            "Open the rent agreement",
            "What is the notice period in the rent agreement?",
            "Write Meera that we're leaving",
            "Open YouTube",
        ],
    ),
    ("tell Dev to open the file and call me", &["Tell Dev to open the file and call me"]),
];

pub fn ask(said: &str) -> Value {
    let mut messages = vec![json!({ "role": "system", "content": RULES })];
    for (said, steps) in EXAMPLES {
        messages.push(json!({ "role": "user", "content": said }));
        messages.push(json!({ "role": "assistant", "content": json!({ "steps": steps }).to_string() }));
    }
    messages.push(json!({ "role": "user", "content": harmless(cut(said, 1500)) }));
    messages.into()
}

pub fn shape() -> Value {
    json!({
        "type": "object",
        "properties": { "steps": { "type": "array", "minItems": 1, "items": { "type": "string" } } },
        "required": ["steps"]
    })
}

/// The steps the model wrote. One step means the words of the user, they are better than a copy.
pub fn read(written: &str, said: &str) -> Vec<String> {
    let steps = serde_json::from_str::<Value>(written).ok().and_then(|v| {
        let steps = v["steps"].as_array()?.iter().filter_map(Value::as_str).map(|s| s.trim().to_string());
        Some(steps.filter(|s| !s.is_empty()).collect::<Vec<_>>())
    });
    match steps {
        Some(steps) if steps.len() > 1 => steps,
        _ => vec![said.to_string()],
    }
}

/// "Tell me what's there" after "open Gmail" is about the mails.
pub fn about(step: &str, opened: Option<&str>) -> String {
    let lower = step.to_lowercase().replace('’', "'");
    let bare = lower.trim_end_matches(['.', '!', '?']);
    let points = [" there", " in there", " in it", " on it", " inside", " inside it", " it says", " it", " that"];
    let is_looking = matches!(orders::kind(step), Some(orders::Kind::Look | orders::Kind::Ask));
    let is_short = bare.split_whitespace().count() <= 8;
    let asks_news =
        ["what's new", "tell me what's new", "read it", "check it", "summarize", "sum it up"].contains(&bare);
    let Some(opened) =
        opened.filter(|_| is_looking && is_short && (asks_news || points.iter().any(|p| bare.ends_with(p))))
    else {
        return step.to_string();
    };
    match orders::app(opened) {
        Some(app) => format!("Summarize my recent {app} messages"),
        None if orders::is_mail(opened) => "Tell me my recent emails".into(),
        None => "Summarize this page".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_become_steps() {
        for (said, steps) in [
            ("Open up Gmail and then tell me what's there.", &["Open up Gmail", "tell me what's there."][..]),
            ("open chrome", &["open chrome"]),
            ("open chrome, whatsapp and discord", &["open chrome, whatsapp and discord"]),
            (
                "Open VS Code, open Chrome, summarize my WhatsApp messages, tell me my new emails and then find the rent agreement.",
                &[
                    "Open VS Code",
                    "open Chrome",
                    "summarize my WhatsApp messages",
                    "tell me my new emails",
                    "find the rent agreement.",
                ],
            ),
            (
                "Open Spotify. Then open my downloads. Any new mails?",
                &["Open Spotify", "open my downloads", "Any new mails?"],
            ),
            ("what is the rent and when is it due?", &["what is the rent and when is it due?"]),
            ("Tell her yes, and ask when she comes", &["Tell her yes, and ask when she comes"]),
            ("yes but at 8 and bring snacks", &["yes but at 8 and bring snacks"]),
            ("open notepad then write a poem about rain", &["open notepad", "write a poem about rain"]),
        ] {
            assert_eq!(plan(said), Plan::Steps(steps.iter().map(|s| s.to_string()).collect()), "{said}");
        }
        assert_eq!(plan("Reply that I'm in and open the calendar"), Plan::Unclear);
        assert_eq!(plan("i want chrome, my mails and whatsapp"), Plan::Unclear);
    }

    #[test]
    fn there_is_what_was_opened() {
        assert_eq!(about("tell me what's there.", Some("Gmail")), "Tell me my recent emails");
        assert_eq!(about("tell me what's new", Some("WhatsApp")), "Summarize my recent WhatsApp messages");
        assert_eq!(about("summarize it", Some("Wikipedia")), "Summarize this page");
        assert_eq!(about("find the rent agreement", Some("Gmail")), "find the rent agreement");
        assert_eq!(about("tell me what's there", None), "tell me what's there");
    }

    #[test]
    fn written_steps_are_read() {
        assert_eq!(read(r#"{"steps":["Open Chrome"," ","Open Word"]}"#, "x"), ["Open Chrome", "Open Word"]);
        assert_eq!(read(r#"{"steps":["Yes."]}"#, "yes but at 8"), ["yes but at 8"]);
        assert_eq!(read("broken", "open word"), ["open word"]);
    }
}
