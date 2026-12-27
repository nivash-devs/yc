//! Reads mails from Gmail, the newest first, and later only what changed.
use super::google::{Account, Google, is_refused};
use super::keep_mail;
use crate::core::Core;
use crate::messages::{ME, Message, Talk};
use anyhow::Result;
use base64::Engine;
use base64::alphabet::URL_SAFE;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use futures_util::StreamExt;
use serde_json::Value;
use std::collections::BTreeSet;

/// Advertising would bury what matters
const WANTED: &str = "newer_than:2y -category:promotions -category:social -in:chats";
const LEFT_OUT: &[&str] = &["CATEGORY_PROMOTIONS", "CATEGORY_SOCIAL", "SPAM", "TRASH", "DRAFT", "CHAT"];
/// Conversations of the first reading
const MOST: usize = 3000;
const AT_ONCE: usize = 4;

/// Returns how many messages are new.
pub async fn read(core: &Core, google: &Google, account: &mut Account, tell: impl Fn(usize)) -> Result<usize> {
    let place = google.places.mail.clone();
    let mut new = 0;
    if account.history.is_empty() {
        // Noted before the first reading, so nothing that comes in meanwhile is lost
        let me = google.json(core, account, &format!("{place}/profile"), &[]).await?;
        account.history = text(&me["historyId"]);
        account.page.clear();
        (account.threads, account.mail_done) = (0, false);
        account.save(&core.db)?;
    }
    while !account.mail_done {
        let mut with = vec![("q", WANTED), ("maxResults", "50")];
        let page = account.page.clone();
        if !page.is_empty() {
            with.push(("pageToken", &page));
        }
        let list = match google.json(core, account, &format!("{place}/threads"), &with).await {
            // The mark of the page got too old, what is stored already stays as it is
            Err(error) if is_refused(&error, &[400]) && !page.is_empty() => {
                account.page.clear();
                account.threads = 0;
                account.save(&core.db)?;
                continue;
            }
            other => other?,
        };
        let ids = list["threads"].as_array().into_iter().flatten().map(|t| text(&t["id"])).collect();
        let before = account.threads;
        new += threads(core, google, account, ids, |done| tell(before + done)).await?;
        account.threads += list["threads"].as_array().map_or(0, Vec::len);
        account.page = text(&list["nextPageToken"]);
        account.mail_done = account.page.is_empty() || account.threads >= MOST;
        account.save(&core.db)?;
    }
    Ok(new + changes(core, google, account).await?)
}

/// What came in since the last time.
async fn changes(core: &Core, google: &Google, account: &mut Account) -> Result<usize> {
    let place = format!("{}/history", google.places.mail);
    let (mut ids, mut page, mut newest) = (BTreeSet::new(), String::new(), account.history.clone());
    loop {
        let start = account.history.clone();
        let mut with = vec![("startHistoryId", start.as_str()), ("historyTypes", "messageAdded"), ("maxResults", "500")];
        if !page.is_empty() {
            with.push(("pageToken", &page));
        }
        let list = match google.json(core, account, &place, &with).await {
            // Google only looks back about a week. Then the newest are read once more, known ones stay as they are.
            Err(error) if is_refused(&error, &[404]) => {
                account.history.clear();
                account.save(&core.db)?;
                return Ok(0);
            }
            other => other?,
        };
        for added in list["history"].as_array().into_iter().flatten().flat_map(|h| h["messagesAdded"].as_array()).flatten() {
            if !is_left_out(&added["message"]) {
                ids.insert(text(&added["message"]["threadId"]));
            }
        }
        if list["historyId"].is_string() {
            newest = text(&list["historyId"]);
        }
        page = text(&list["nextPageToken"]);
        if page.is_empty() {
            break;
        }
    }
    let new = threads(core, google, account, ids.into_iter().collect(), |_| ()).await?;
    if account.history != newest {
        account.history = newest;
        account.save(&core.db)?;
    }
    Ok(new)
}

async fn threads(core: &Core, google: &Google, account: &Account, ids: Vec<String>, tell: impl Fn(usize)) -> Result<usize> {
    let place = &google.places.mail;
    let load = |id: String| async move {
        match google.json(core, account, &format!("{place}/threads/{id}"), &[("format", "full")]).await {
            // Deleted since the list was made
            Err(error) if is_refused(&error, &[404]) => Ok(None),
            other => other.map(Some),
        }
    };
    let mut loaded = futures_util::stream::iter(ids.into_iter().map(load)).buffered(AT_ONCE);
    let (mut done, mut new) = (0, 0);
    while let Some(found) = loaded.next().await {
        core.wait_for_questions().await;
        // The user can disconnect at any time, and then nothing more may be stored
        if Account::of(&core.db).is_none_or(|now| now.refresh != account.refresh) {
            anyhow::bail!(super::google::GONE);
        }
        if let Some((talk, messages)) = found?.as_ref().and_then(|t| conversation(t, &account.email)) {
            new += keep_mail(&core.db, &talk, &messages)?;
        }
        done += 1;
        tell(done);
    }
    Ok(new)
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

fn is_left_out(message: &Value) -> bool {
    message["labelIds"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|l| LEFT_OUT.contains(&l))
}

fn header(part: &Value, name: &str) -> String {
    let all = part["headers"].as_array().into_iter().flatten();
    let is_it = |h: &&Value| h["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name));
    let value = all.into_iter().find(is_it).map(|h| text(&h["value"])).unwrap_or_default();
    if !value.contains("=?") {
        return value;
    }
    mailparse::parse_header(format!("X: {value}").as_bytes()).map_or(value, |(h, _)| h.get_value())
}

/// The mails of one conversation, the oldest first.
pub fn conversation(thread: &Value, own: &str) -> Option<(Talk, Vec<Message>)> {
    let mut messages = Vec::new();
    let mut subject = None;
    for mail in thread["messages"].as_array()?.iter().filter(|m| !is_left_out(m)) {
        let head = &mail["payload"];
        subject.get_or_insert_with(|| header(head, "Subject"));
        let (name, address) = who(&header(head, "From"));
        let is_sent = mail["labelIds"].as_array().into_iter().flatten().any(|l| l == "SENT");
        let is_user = is_sent || !own.is_empty() && address.eq_ignore_ascii_case(own);
        let mut found = Found::default();
        found.look(head);
        let time = text(&mail["internalDate"]).parse().unwrap_or(0);
        messages.push(Message {
            id: text(&mail["id"]),
            time,
            sender: if is_user { ME.into() } else { name },
            person: if is_user { String::new() } else { address },
            text: found.text(),
            ..Default::default()
        });
    }
    messages.retain(|m| m.time > 0 && !m.text.is_empty());
    messages.sort_by_key(|m| m.time);
    let subject = subject.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "No subject".into());
    let talk = super::mail_talk(&text(&thread["id"]), &subject);
    (!messages.is_empty()).then_some((talk, messages))
}

/// The name and the address in "Tara Menon <tara@falconbooks.example>".
fn who(from: &str) -> (String, String) {
    let found = mailparse::addrparse(from).ok().and_then(|all| all.extract_single_info());
    let (name, address) = found.map_or((None, from.trim().to_string()), |one| (one.display_name, one.addr));
    let name = name.map(|n| n.trim().trim_matches('"').to_string()).filter(|n| !n.is_empty());
    (name.unwrap_or_else(|| address.clone()), address.to_lowercase())
}

#[derive(Default)]
struct Found {
    plain: String,
    web: String,
    files: Vec<String>,
}

impl Found {
    fn look(&mut self, part: &Value) {
        let kind = part["mimeType"].as_str().unwrap_or_default();
        match part["filename"].as_str().filter(|n| !n.is_empty()) {
            Some(name) => self.files.push(name.into()),
            None if kind == "text/plain" => self.plain.push_str(&body(part)),
            None if kind == "text/html" => self.web.push_str(&body(part)),
            None => part["parts"].as_array().into_iter().flatten().for_each(|p| self.look(p)),
        }
    }

    fn text(&self) -> String {
        let whole = if self.plain.trim().is_empty() { crate::extract::html(&self.web) } else { self.plain.clone() };
        let mut text = tidy(&whole);
        if !self.files.is_empty() {
            text = format!("{text}\nAttachments: {}", self.files.join(", ")).trim().to_string();
        }
        text
    }
}

fn body(part: &Value) -> String {
    const LOOSE: GeneralPurposeConfig = GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true);
    let data = part["body"]["data"].as_str().unwrap_or_default();
    let bytes = GeneralPurpose::new(&URL_SAFE, LOOSE).decode(data).unwrap_or_default();
    let kind = header(part, "Content-Type");
    let kind = mailparse::parse_content_type(&kind);
    let encoding = encoding_rs::Encoding::for_label(kind.charset.as_bytes()).filter(|_| std::str::from_utf8(&bytes).is_err());
    encoding.map_or_else(|| String::from_utf8_lossy(&bytes).into_owned(), |e| e.decode(&bytes).0.into_owned())
}

/// Leaves out the older mails that hang below every answer, and what only computers can read.
pub fn tidy(text: &str) -> String {
    let clean = |c: char| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{34f}' | '\u{ad}' | '\u{feff}' | '\r' | '\u{2060}');
    let text: String = text.chars().filter(|c| clean(*c)).map(|c| if c == '\u{a0}' { ' ' } else { c }).collect();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let starts_old = |i: usize| {
        let line = lines[i];
        let next = lines.get(i + 1).copied().unwrap_or_default();
        let is_quote = line.starts_with("On ") && (line.ends_with("wrote:") || next.ends_with("wrote:"));
        is_quote
            || line.to_lowercase().contains("---original message---")
            || line.starts_with("From:") && lines[i + 1..].iter().take(3).any(|l| l.starts_with("Sent:"))
    };
    let end = (0..lines.len()).find(|i| starts_old(*i)).unwrap_or(lines.len());
    let own: Vec<String> = lines[..end].iter().filter(|l| !l.starts_with('>')).map(|l| short_links(l)).collect();
    let own = squeezed(&own);
    // A mail that is nothing but a passed on one still says something
    if own.is_empty() { squeezed(&lines.iter().map(|l| short_links(l)).collect::<Vec<_>>()) } else { own }
}

/// At most one empty line in a row.
fn squeezed(lines: &[String]) -> String {
    let mut out = String::new();
    for line in lines {
        if !line.is_empty() || !out.ends_with("\n\n") {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.trim().to_string()
}

/// Links that count who clicked are longer than the mail itself.
fn short_links(line: &str) -> String {
    let short = |word: &str| {
        let bare = word.trim_matches(['<', '>', '(', ')', '[', ']']);
        if bare.len() < 90 || !bare.starts_with("http") {
            return word.to_string();
        }
        reqwest::Url::parse(bare).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
    };
    line.split_whitespace().map(short).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mail(id: &str, from: &str, labels: &[&str], time: i64, payload: Value) -> Value {
        let mut payload = payload;
        payload["headers"] = json!([{ "name": "From", "value": from }, { "name": "Subject", "value": "Keys for Friday" }]);
        json!({ "id": id, "labelIds": labels, "internalDate": time.to_string(), "payload": payload })
    }

    fn data(text: &[u8]) -> Value {
        json!({ "data": base64::engine::general_purpose::URL_SAFE.encode(text) })
    }

    #[test]
    fn reads_a_conversation_with_all_its_parts() {
        let first = json!({ "mimeType": "multipart/mixed", "parts": [
            { "mimeType": "multipart/alternative", "parts": [
                { "mimeType": "text/plain", "body": data("Can you bring the keys?\r\n".as_bytes()) },
                { "mimeType": "text/html", "body": data(b"<p>Can you bring the keys?</p>") } ] },
            { "mimeType": "application/pdf", "filename": "Plan.pdf", "body": { "attachmentId": "x" } } ] });
        let second = json!({ "mimeType": "text/html", "body": data(
            b"<div>Sure, at 5</div><div>On Mon, 21 Dec 2026 at 10:00, Tara Menon &lt;tara@falcon.example&gt; wrote:</div><blockquote>Can you</blockquote>") });
        let thread = json!({ "id": "t1", "messages": [
            mail("b", "Dev <dev@falcon.example>", &["SENT"], 2000, second),
            mail("a", "\"Tara Menon\" <Tara@falcon.example>", &["INBOX"], 1000, first),
            mail("c", "Dev <dev@falcon.example>", &["DRAFT"], 3000, json!({ "mimeType": "text/plain", "body": data(b"not sent") })) ] });
        let (talk, messages) = conversation(&thread, "dev@falcon.example").unwrap();
        assert_eq!((talk.title.as_str(), talk.app.as_str(), talk.quiet), ("Keys for Friday", "Gmail", true));
        let said: Vec<_> = messages.iter().map(|m| (m.sender.as_str(), m.person.as_str(), m.text.as_str())).collect();
        assert_eq!(
            said,
            [
                ("Tara Menon", "tara@falcon.example", "Can you bring the keys?\nAttachments: Plan.pdf"),
                (ME, "", "Sure, at 5")
            ]
        );
    }

    #[test]
    fn reads_other_alphabets_and_names() {
        let payload = json!({ "mimeType": "text/plain", "body": data(b"Gr\xfc\xdfe"),
            "headers": [{ "name": "Content-Type", "value": "text/plain; charset=iso-8859-1" }] });
        assert_eq!(body(&payload), "Grüße");
        let head = json!({ "headers": [{ "name": "from", "value": "=?UTF-8?B?SsO8cmdlbg==?= <j@falcon.example>" }] });
        assert_eq!(who(&header(&head, "From")), ("Jürgen".into(), "j@falcon.example".into()));
        assert_eq!(who("noreply@falcon.example").0, "noreply@falcon.example");
    }

    #[test]
    fn leaves_out_what_was_said_before() {
        assert_eq!(tidy("Yes, that works.\n\n\n\nTara\n\nFrom: Dev\nSent: Monday\nTo: Tara\nold"), "Yes, that works.\n\nTara");
        assert_eq!(tidy("ok\n> old words\n> more"), "ok");
        assert_eq!(tidy("On Monday we meet at 5"), "On Monday we meet at 5");
        let long = format!("Open https://click.falcon.example/{} now", "x".repeat(200));
        assert_eq!(tidy(&long), "Open click.falcon.example now");
        assert_eq!(tidy("> only a quote"), "> only a quote");
    }
}
