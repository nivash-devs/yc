//! Replies the user gave no direction for. Facts may come from the files, but only the user knows
//! if they will come on Monday. Those questions are answered with a gap, by grammar and not by the model,
//! which would happily agree to anything.

use crate::search::codes;

/// What a message asks for, taken apart.
#[derive(Debug, Default, PartialEq)]
pub struct Open {
    /// Who wrote it, if that is known
    pub name: Option<String>,
    /// What the files may answer
    pub facts: Option<String>,
    /// Sentences for the reply, each with a gap for the user
    pub gaps: Vec<String>,
}

const REASONS: &[&str] =
    &[", i ", ", i'm ", ", we ", ", so ", ", as ", ", because ", " because ", " so that ", ", the "];
/// Someone "your ..." can be about
const OTHERS: &[&str] = &[
    "team",
    "driver",
    "staff",
    "people",
    "guys",
    "brother",
    "sister",
    "mother",
    "father",
    "mom",
    "dad",
    "wife",
    "husband",
    "son",
    "daughter",
    "friend",
    "friends",
    "manager",
    "office",
    "company",
    "partner",
    "colleague",
    "side",
];

impl Open {
    /// `chat` is for lines like "Tara: are you coming".
    pub fn new(message: &str, chat: bool) -> Self {
        let mut open = Self::default();
        let mut facts: Vec<&str> = Vec::new();
        for line in message.lines() {
            let mut line = line.trim();
            if chat && let Some((sender, text)) = line.split_once(": ") {
                open.name = Some(sender.to_string());
                line = text;
            }
            for sentence in sentences(line).into_iter().flat_map(joined) {
                match gap(sentence) {
                    Some(gap) if !open.gaps.contains(&gap) => open.gaps.push(gap),
                    Some(_) => {}
                    None => facts.push(sentence),
                }
            }
        }
        if !chat {
            let end = facts.last().filter(|_| facts.len() + open.gaps.len() > 1);
            open.name = end.filter(|e| is_name(e)).map(|e| e.trim_end_matches('.').to_string());
        }
        // A name first and then only what the user has to decide leaves nothing for the model
        if open.gaps.is_empty() || facts.iter().any(|f| asks(f)) {
            open.facts = Some(facts.join(" "));
        }
        open
    }

    /// Questions about an invoice or the like that none of the excerpts name. The model would answer with another one.
    pub fn drop_unknown(&mut self, excerpts: &str) {
        let Some(facts) = &self.facts else { return };
        let excerpts = excerpts.to_lowercase();
        let mut kept = Vec::new();
        let mut unknown = Vec::new();
        for sentence in sentences(facts) {
            let (known, missing): (Vec<&str>, Vec<&str>) =
                codes(sentence).partition(|c| excerpts.contains(&c.to_lowercase()));
            if missing.is_empty() || !asks(sentence) {
                kept.push(sentence.to_string());
                continue;
            }
            unknown.extend(missing.iter().map(|code| format!("For {code} it is [not found].")));
            if !known.is_empty() {
                kept.push(without(sentence, &missing));
            }
        }
        self.gaps.splice(0..0, unknown);
        self.facts = (self.gaps.is_empty() || kept.iter().any(|k| asks(k))).then(|| kept.join(" "));
    }

    /// News, thanks and the like. There is nothing to look up, but it still deserves a reply.
    pub fn asks_nothing(&self) -> bool {
        self.gaps.is_empty() && self.facts.as_ref().is_some_and(|f| !sentences(f).into_iter().any(wants_answer))
    }

    /// The reply to news. What the user will do is not for the model to say.
    pub fn react(&self, answer: &str) -> String {
        const PROMISES: &[&str] = &["i'll ", "i will ", "we'll ", "we will ", "i can ", "we can ", "i have ", "i've "];
        const HARMLESS: &[&str] = &["keep an eye", "look out", "look forward", "wait", "be waiting"];
        let answer = answer.trim().replace('\u{2019}', "'");
        let is_fine = |sentence: &&str| {
            let said = sentence.to_lowercase();
            !PROMISES.iter().any(|p| said.contains(p)) || HARMLESS.iter().any(|h| said.contains(h))
        };
        let kept: Vec<&str> = sentences(&answer).into_iter().filter(is_fine).collect();
        let kept = kept.join(" ");
        if self.is_only_greeting(&kept) { format!("{} thank you for letting me know.", self.greeting()) } else { kept }
    }

    pub fn is_only_greeting(&self, answer: &str) -> bool {
        answer.split_whitespace().count() <= self.greeting().split_whitespace().count()
    }

    pub fn greeting(&self) -> String {
        let first = self.name.as_deref().and_then(|n| n.split_whitespace().next());
        match first.filter(|n| n.chars().all(char::is_alphabetic) && *n != "Someone") {
            Some(name) => format!("Hi {name},"),
            None => "Hi,".into(),
        }
    }

    /// The whole reply. `answer` is what the model wrote about the facts.
    pub fn finish(&self, answer: &str) -> String {
        let answer = from_our_side(self.facts.as_deref().unwrap_or(""), &without_promises(answer.trim()));
        let mut gaps = self.gaps.clone();
        if answer.is_empty() {
            // After "Hi Tara," the sentence goes on
            if let Some(first) =
                gaps.first_mut().filter(|g| ["We ", "Our ", "It ", "For "].iter().any(|s| g.starts_with(s)))
            {
                *first = format!("{}{}", first[..1].to_lowercase(), &first[1..]);
            }
            gaps.insert(0, self.greeting());
        } else {
            gaps.insert(0, answer);
        }
        gaps.join(" ")
    }
}

/// "How much did you charge us" is answered with "we charged you". A small model repeats "you charged us".
fn from_our_side(asked: &str, answer: &str) -> String {
    let bare = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let is_us = |w: &str| ["us", "me"].contains(&w);
    let asked: Vec<String> = asked.split_whitespace().map(bare).collect();
    // The first letters are the same in "charge" and "charged"
    let stem = |w: &str| w.chars().take(4).collect::<String>();
    let done: Vec<String> = asked.windows(3).filter(|w| w[0] == "you" && is_us(&w[2])).map(|w| stem(&w[1])).collect();
    let mut words: Vec<String> = answer.split(' ').map(String::from).collect();
    for at in 0..words.len().saturating_sub(2) {
        let (you, verb, us) = (bare(&words[at]), bare(&words[at + 1]), bare(&words[at + 2]));
        if you == "you" && is_us(&us) && done.contains(&stem(&verb)) {
            words[at] = if words[at].starts_with('Y') { "We" } else { "we" }.into();
            let after = words[at + 2][us.len()..].to_string();
            words[at + 2] = format!("you{after}");
        }
    }
    words.join(" ")
}

fn sentences(line: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut start = 0;
    for (at, letter) in line.char_indices() {
        let end = at + letter.len_utf8();
        let last = line[end..].chars().next().is_none_or(char::is_whitespace);
        if ['?', '!', '.'].contains(&letter) && last {
            found.push(line[start..end].trim());
            start = end;
        }
    }
    found.push(line[start..].trim());
    found.retain(|s| !s.is_empty());
    found
}

/// "The total of FB-1 and FB-2?" without FB-2 is "The total of FB-1?"
fn without(sentence: &str, gone: &[&str]) -> String {
    let joins = |w: &str| ["and", "or", "&"].contains(&w);
    let mut kept: Vec<String> = Vec::new();
    for word in sentence.split_whitespace() {
        if !gone.iter().any(|g| word.contains(g)) {
            // Nothing is left for the "and" to join
            if !(joins(word) && kept.last().is_some_and(|k| joins(k) || k == "of" || k == "on" || k == "for")) {
                kept.push(word.to_string());
            }
        } else if word.ends_with('?') {
            kept.pop_if(|k| joins(k));
            if let Some(last) = kept.last_mut() {
                last.push('?');
            }
        }
    }
    kept.pop_if(|k| joins(k));
    kept.join(" ")
}

fn is_name(text: &str) -> bool {
    let mut words = text.trim_end_matches('.').split_whitespace().peekable();
    let known = ["Thanks", "Thank", "Regards", "Please", "Ok", "Okay", "Bye", "Hi", "Hello", "Hey"];
    text.split_whitespace().count() <= 2
        && words.peek().is_some_and(|w| !known.contains(w))
        && words.all(|w| w.starts_with(char::is_uppercase) && w.chars().all(char::is_alphabetic))
}

/// "Please keep an eye on your inbox" needs no answer, "please send the invoice" does.
fn wants_answer(sentence: &str) -> bool {
    const WANTED: &[&str] =
        &["send", "share", "confirm", "tell", "remind", "reply", "answer", "give", "provide", "let"];
    let text = sentence.to_lowercase();
    let words: Vec<&str> = text.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric())).collect();
    let wanted = |at: usize| words.get(at).is_some_and(|w| WANTED.contains(w));
    let asked = words.iter().position(|w| ["please", "pls", "plz", "kindly"].contains(w));
    wanted(0)
        || asked.is_some_and(|at| wanted(at + 1))
        || ["let me know", "let us know", "tell me", "waiting"].iter().any(|s| text.contains(s))
        || is_question(&text)
}

fn asks(sentence: &str) -> bool {
    let signs = ["let me know", "tell me", "please", "share", "confirm", "remind"];
    let text = sentence.to_lowercase();
    is_question(&text) || signs.iter().any(|s| text.contains(s))
}

pub fn is_question(lower: &str) -> bool {
    let starts = ["what", "whats", "what's", "when", "who", "how", "where", "which", "why", "does", "did", "is"];
    const BEFORE: &[&str] =
        &["and", "also", "so", "but", "hey", "hi", "hello", "yo", "ok", "okay", "bro", "um", "btw", "quick", "question"];
    let bare = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
    let first = lower.split_whitespace().map(bare).find(|w| !w.is_empty() && !BEFORE.contains(&w.as_str()));
    lower.contains('?') || first.is_some_and(|w| starts.contains(&w.as_str()))
}

/// "When does the lease end and are you free on Monday" is a question for the files and one for the user.
fn joined(sentence: &str) -> Vec<&str> {
    const AND: &str = " and ";
    let is_asked = |part: &str, own: bool| own || is_question(&part.to_lowercase().replace('?', ""));
    for (at, _) in sentence.match_indices(AND) {
        let (first, second) = (&sentence[..at], &sentence[at + AND.len()..]);
        let (own_first, own_second) = (gap(first).is_some(), gap(second).is_some());
        if own_first != own_second && is_asked(first, own_first) && is_asked(second, own_second) {
            return vec![first.trim_end_matches(','), second];
        }
    }
    vec![sentence]
}

/// The answer to a question only the user can decide, with a gap where the decision goes.
fn gap(sentence: &str) -> Option<String> {
    let whole = format!("{} ", sentence.trim_end_matches(['?', '!', '.', ' ']));
    let lower = whole.to_lowercase();
    // The same places in both, which some letters would break
    if lower.len() != whole.len() {
        return None;
    }
    let end = REASONS.iter().filter_map(|r| lower.find(r)).min().unwrap_or(whole.len());
    let words: Vec<&str> = whole.get(..end)?.split_whitespace().collect();
    let low: Vec<String> = words.iter().map(|w| w.trim_matches([',', ':']).to_lowercase()).collect();
    let low: Vec<String> = low.into_iter().map(|w| if w == "r" { "are".into() } else { w }).collect();
    let low: Vec<&str> = low.iter().map(String::as_str).collect();
    (0..low.len().min(6)).find_map(|at| gap_at(&low[at..], &words[at..], &low[..at]))
}

fn gap_at(low: &[&str], words: &[&str], before: &[&str]) -> Option<String> {
    match low {
        ["how", "many", "of", "you", rest @ ..] | ["how", "many", "people" | "persons" | "guests", rest @ ..] => {
            let skip = coming(rest)?;
            Some(finish("We will be [number] people", &words[words.len() - rest.len() + skip..], true))
        }
        ["how", "many" | "much", thing, "do" | "will" | "would", "you" | "u", "need" | "want", ..] => {
            Some(finish(&format!("We need [number] {thing}"), &words[6..], true))
        }
        ["when", rest @ ..] | ["what", "time", rest @ ..] => {
            let gap = if low[0] == "when" { "[when]" } else { "[time]" };
            let words = &words[words.len() - rest.len()..];
            let verb = match rest.first()? {
                &"will" | &"would" => "will",
                &"can" | &"could" => "can",
                &"are" => "am",
                _ => return None,
            };
            let (who, plural, used) = subject(&rest[1..])?;
            let verb = match (verb, plural) {
                ("am", true) => "are",
                (verb, _) => verb,
            };
            words.get(1 + used)?;
            let text = finish(&format!("{who} {verb}"), &words[1 + used..], plural);
            Some(format!("{} {gap}.", text.trim_end_matches('.')))
        }
        // "Which bank are you with" and "what can you see" are something else
        _ if before.iter().any(|w| ["what", "which", "who", "how", "where", "why", "when", "if"].contains(w)) => None,
        [verb @ ("can" | "could" | "will" | "would" | "shall"), rest @ ..] => {
            let (who, plural, mut used) = subject(rest)?;
            while rest.get(used).is_some_and(|w| ["please", "pls", "plz", "kindly", "also", "guys", "all"].contains(w))
            {
                used += 1;
            }
            let asked = &rest[used..];
            if asked.is_empty() || wants_a_fact(asked) {
                return None;
            }
            let choice = if ["will", "would"].contains(verb) { "[will / won't]" } else { "[can / can't]" };
            Some(finish(&format!("{who} {choice}"), &words[1 + used..], plural))
        }
        ["are", "you" | "u", "guys" | "all", _, ..] => Some(finish("We [are / aren't]", &words[3..], true)),
        ["are", "you" | "u", _, ..] => Some(finish("I [am / am not]", &words[2..], false)),
        ["do", "you" | "u", verb @ ("want" | "need" | "have"), rest @ ..] => {
            let free = *verb != "have" || rest.iter().take(2).any(|w| *w == "time");
            (free && !rest.is_empty()).then(|| finish(&format!("I [{verb} / don't {verb}]"), &words[3..], false))
        }
        ["is", "it" | "that" | "this", fine @ ("ok" | "okay" | "fine" | "alright" | "possible"), ..] => {
            Some(finish(&format!("It [is / isn't] {fine}"), &words[3..], false))
        }
        ["is" | "does", rest @ ..] => {
            let fits = if low[0] == "is" { &["ok", "okay", "fine"][..] } else { &["work"][..] };
            let at = rest.iter().position(|w| fits.contains(w)).filter(|at| (1..=6).contains(at))?;
            let mut what = words[1..=at].join(" ");
            if let Some(first) = what.get(..1) {
                what = format!("{}{}", first.to_uppercase(), &what[1..]);
            }
            let choice = match low[0] {
                "is" => format!("[is / isn't] {}", rest[at]),
                _ => "[works / doesn't work]".to_string(),
            };
            Some(finish(&format!("{what} {choice}"), &words[at + 2..], false))
        }
        _ => None,
    }
}

/// How many words "are coming" and the like take.
fn coming(rest: &[&str]) -> Option<usize> {
    let verbs = ["coming", "come", "joining", "join", "attending", "attend", "there", "visiting", "visit"];
    let at = rest.iter().take(4).position(|w| verbs.contains(w))?;
    ["are", "will", "would", "can", "is", "r"].contains(rest.first()?).then_some(at + 1)
}

/// Who the question is about, seen from the user, and how many words that took.
fn subject(words: &[&str]) -> Option<(String, bool, usize)> {
    match words {
        ["you" | "u", "guys" | "all", ..] => Some(("We".into(), true, 2)),
        ["you" | "u", ..] => Some(("I".into(), false, 1)),
        ["we", ..] => Some(("We".into(), true, 1)),
        ["your" | "ur", rest @ ..] => {
            let at = rest.iter().take(3).position(|w| OTHERS.contains(w))?;
            Some((format!("Our {}", rest[..=at].join(" ")), true, at + 2))
        }
        _ => None,
    }
}

/// "Can you tell me the total" is a question for the files.
fn wants_a_fact(asked: &[&str]) -> bool {
    const DETAILS: &[&str] = &[
        "number", "address", "date", "dates", "amount", "details", "detail", "name", "names", "total", "price", "fee",
        "cost", "time", "timings", "link", "email", "id", "status", "what", "when", "how", "who", "which", "if",
        "rent", "salary", "figure",
    ];
    // The salary sheet is a file, the salary is a fact
    let things = ["sheet", "file", "document", "report", "copy", "pdf", "slip", "deck", "photo", "photos"];
    match asked[0] {
        "tell" | "remind" | "explain" | "clarify" => true,
        "send" | "share" | "give" | "confirm" | "check" => {
            asked.iter().any(|w| DETAILS.contains(w)) && !asked.iter().any(|w| things.contains(w))
        }
        _ => false,
    }
}

/// The rest of the question, said by the other side.
fn finish(start: &str, rest: &[&str], plural: bool) -> String {
    let mut said = vec![start.to_string()];
    let mut before = String::new();
    for word in rest {
        let bare = word.trim_end_matches([',', ';', ':']);
        let mark = &word[bare.len()..];
        let low = bare.to_lowercase();
        let opens = ["if", "that", "when", "as", "what", "while", "before", "after", "than", "and", "until"];
        let turned = match low.as_str() {
            "me" | "i" | "us" => "you",
            "my" | "our" => "your",
            "mine" | "ours" => "yours",
            "we" if !start.starts_with("We [") => "you",
            "i'm" | "im" | "we're" => "you're",
            "i'll" | "we'll" => "you'll",
            "i've" | "we've" => "you've",
            "am" | "is" if before == "i" => "are",
            "was" if before == "i" => "were",
            "are" if before == "you" && !plural => "am",
            "you" | "u" if opens.contains(&before.as_str()) => {
                if plural {
                    "we"
                } else {
                    "I"
                }
            }
            "you" | "u" => {
                if plural {
                    "us"
                } else {
                    "me"
                }
            }
            "your" | "ur" => {
                if plural {
                    "our"
                } else {
                    "my"
                }
            }
            "yours" => {
                if plural {
                    "ours"
                } else {
                    "mine"
                }
            }
            _ => bare,
        };
        said.push(format!("{turned}{mark}"));
        before = low;
    }
    let text = said.join(" ");
    format!("{}.", text.trim_end_matches([',', ';', ':', ' ']))
}

/// The model may still agree to something. That stays the user's choice.
fn without_promises(text: &str) -> String {
    const PROMISES: &[(&str, &str)] = &[
        ("I'll ", "I [will / won't] "),
        ("I will ", "I [will / won't] "),
        ("We'll ", "We [will / won't] "),
        ("We will ", "We [will / won't] "),
        ("I can ", "I [can / can't] "),
        ("We can ", "We [can / can't] "),
        ("I cannot ", "I [can / can't] "),
        ("I can't ", "I [can / can't] "),
        ("I won't ", "I [will / won't] "),
    ];
    let mut changed = text.replace('\u{2019}', "'");
    for (promise, choice) in PROMISES {
        changed = changed.replace(promise, choice);
        if let Some(rest) = promise.strip_prefix("We") {
            changed = changed.replace(&format!(" we{rest}"), &format!(" we{}", &choice[2..]));
        }
    }
    if changed.contains(" / ") && !text.contains(" / ") {
        for yes in ["Yes, ", "Sure, ", "Yes. ", "Sure. ", "Of course, ", "Okay, ", "Ok, ", "No, "] {
            changed = changed.replace(yes, "");
        }
    }
    match changed.get(..1) {
        Some(first) => format!("{}{}", first.to_uppercase(), &changed[1..]),
        None => changed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_come_from_the_user() {
        let asked = "hey how much did you charge us for gst filing on FB-1041";
        assert!(is_question(asked) && is_question("hi, what is the rent") && !is_question("hey nice, see you"));
        let told = "Hi, you charged us Rs 12,000 for GST filing.";
        assert_eq!(from_our_side(asked, told), "Hi, we charged you Rs 12,000 for GST filing.");
        assert_eq!(from_our_side("did you invoice me?", "You invoiced me."), "We invoiced you.");
        let fine = "Hi, you told us it is fine.";
        assert_eq!(from_our_side(asked, fine), fine);
    }

    #[test]
    fn only_the_user_decides() {
        for (asked, answer) in [
            (
                "Can your team come on Monday 28th at 5 pm instead of 11 am?",
                "Our team [can / can't] come on Monday 28th at 5 pm instead of 11 am.",
            ),
            ("Also how many people will come, I have to arrange gate passes", "We will be [number] people."),
            ("And how many of you are coming on Monday?", "We will be [number] people on Monday."),
            (
                "can you send the salary sheet to me by tonight",
                "I [can / can't] send the salary sheet to you by tonight.",
            ),
            ("Are you coming to Riya's birthday on Sunday?", "I [am / am not] coming to Riya's birthday on Sunday."),
            ("Could you lend me 5000 till Friday?", "I [can / can't] lend you 5000 till Friday."),
            ("When can you deliver the laptops?", "I can deliver the laptops [when]."),
            ("bro will you play in the match tomorrow", "I [will / won't] play in the match tomorrow."),
            ("Do you want to join our Discord server?", "I [want / don't want] to join your Discord server."),
            (
                "Would you be able to review my deck before 6 pm?",
                "I [will / won't] be able to review your deck before 6 pm.",
            ),
            ("what time will you reach the airport", "I will reach the airport [time]."),
            ("Is it ok if I bring my brother?", "It [is / isn't] ok if you bring your brother."),
            ("Is it ok if I am late?", "It [is / isn't] ok if you are late."),
            ("Does Monday at 4 work for you?", "Monday at 4 [works / doesn't work] for me."),
            ("Is 10 am ok for your team?", "10 am [is / isn't] ok for my team."),
            ("Can we meet at 5?", "We [can / can't] meet at 5."),
            ("How many chairs do you need?", "We need [number] chairs."),
            ("Are you guys free tomorrow?", "We [are / aren't] free tomorrow."),
        ] {
            assert_eq!(gap(asked).as_deref(), Some(answer), "{asked}");
        }
    }

    #[test]
    fn two_questions_in_one_are_taken_apart() {
        for (asked, fact, own) in [
            ("when does the office lease end and are u free monday", "when does the office lease end", "I [am / am not] free monday."),
            ("r u free monday and what is the rent?", "what is the rent?", "I [am / am not] free monday."),
            ("what is the total, and can you send it today?", "what is the total", "I [can / can't] send it today."),
        ] {
            let open = Open::new(asked, false);
            assert_eq!((open.facts.as_deref(), open.gaps.as_slice()), (Some(fact), &[own.to_string()][..]), "{asked}");
        }
        for whole in ["what is the rent and the deposit?", "Can you come and help?"] {
            assert_eq!(joined(whole), [whole]);
        }
    }

    #[test]
    fn facts_are_left_for_the_files() {
        for asked in [
            "Hi Arvind, what was the total on FB-1042?",
            "who pays for the lift?",
            "Can you tell me when the lease ends?",
            "could you please send me the invoice number",
            "Which bank are you with?",
            "How many leave days do employees get?",
            "how many people work there?",
            "Is the deposit refundable?",
            "Does the lease renew by itself?",
            "Loading is happening in the morning",
            "",
        ] {
            assert_eq!(gap(asked), None, "{asked}");
        }
    }

    #[test]
    fn a_message_is_taken_apart() {
        let open =
            Open::new("Hi Arvind, what was the total on FB-1042? And how many of you are coming on Monday?", false);
        assert_eq!(open.facts.as_deref(), Some("Hi Arvind, what was the total on FB-1042?"));
        assert_eq!(
            open.finish("Hi, the total on FB-1042 was Rs 29,500."),
            "Hi, the total on FB-1042 was Rs 29,500. We will be [number] people on Monday."
        );

        let open = Open::new(
            "Raghunath K: Can your team come at 5.30 pm? Loading is in the morning\nRaghunath K: Also how many people will come, I have to arrange passes",
            true,
        );
        assert_eq!(open.facts, None);
        assert_eq!(
            open.finish(""),
            "Hi Raghunath, our team [can / can't] come at 5.30 pm. We will be [number] people."
        );

        let open = Open::new("how much is the rent again? Also, who pays for the lift? Meera", false);
        assert_eq!((open.greeting().as_str(), open.gaps.len()), ("Hi Meera,", 0));
        assert_eq!(
            Open::new("Tara: still waiting on the logo", true).facts.as_deref(),
            Some("still waiting on the logo")
        );
    }

    #[test]
    fn another_invoice_is_not_an_answer() {
        let ask = "Hi Arvind, what was the total on FB-1042? And how many of you are coming on Monday?";
        let mut open = Open::new(ask, false);
        open.drop_unknown("Tax Invoice FB-1042, total 29,500");
        assert!(open.facts.is_some());
        open.drop_unknown("Tax Invoice FB-1041, total 84,960");
        assert_eq!(open.finish(""), "Hi, for FB-1042 it is [not found]. We will be [number] people on Monday.");
        assert_eq!(open.facts, None);

        for (asked, left) in [
            ("whats the total of FB-1041 and FB-7777?", "whats the total of FB-1041?"),
            ("whats the total of FB-7777 and FB-1041?", "whats the total of FB-1041?"),
            ("total of FB-7777, FB-1041 and FB-8888?", "total of FB-1041?"),
        ] {
            let mut open = Open::new(asked, false);
            open.drop_unknown("Tax Invoice FB-1041, total 84,960");
            assert_eq!(open.facts.as_deref(), Some(left));
            assert!(open.gaps[0].starts_with("For FB-7777 it is [not found]"));
        }
    }

    #[test]
    fn news_gets_a_reply_too() {
        let news = "Hey Arvind,\nAll places are taken, so we can't confirm yours yet.\nYou don't need to do anything.\n\
                    We'll email you as soon as we know more.\nPlease keep an eye on your inbox.\nThanks,\nLena";
        let open = Open::new(news, false);
        assert!(open.asks_nothing());
        assert_eq!(open.greeting(), "Hi Lena,");
        assert!(open.is_only_greeting("Hi Lena,"));
        assert_eq!(open.react("Hi Lena,"), "Hi Lena, thank you for letting me know.");
        let fine = "Hi Lena, thank you for the update. I'll keep an eye on my inbox.";
        assert_eq!(open.react(fine), fine);
        assert_eq!(
            open.react("Hi Lena, thanks for telling me. I'll take the stairs."),
            "Hi Lena, thanks for telling me."
        );
        for asked in [
            "What is the rent?",
            "whats the total on FB-1041",
            "Please send me the invoice number",
            "let me know the rent",
            "still waiting on the logo",
            "The mail came. Can we meet at 5?",
        ] {
            assert!(!Open::new(asked, false).asks_nothing(), "{asked}");
        }
    }

    #[test]
    fn the_model_promises_nothing() {
        assert_eq!(without_promises("Hi Tara, I\u{2019}ll send the logo."), "Hi Tara, I [will / won't] send the logo.");
        assert_eq!(without_promises("Yes, we can come."), "We [can / can't] come.");
        assert_eq!(without_promises("Yes, the deposit is refundable."), "Yes, the deposit is refundable.");
    }
}
