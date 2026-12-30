//! Keeps the messages that were read from the chat apps on this computer, and finds them again.
//! Nothing in the whole app can send, change or delete a message in one of those apps.
use crate::apps::node::Area;
use crate::chat::cut;
use crate::db::Db;
use crate::extract::Section;
use crate::search::words;
use anyhow::Result;
use chrono::{DateTime, Local};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Chats are stored next to the files. Their path starts with this, which no real path does.
pub const PREFIX: &str = "chat:";
/// How the user is called in the stored messages
pub const ME: &str = "Me";
/// Someone whose name could not be seen. It is never guessed.
pub const SOMEONE: &str = "Someone";
/// Photos that were copied out of a window are kept in the database, and their place starts with this
pub const PHOTO: &str = "photo:";

const PASSAGE: usize = 900;
/// A longer silence starts a new conversation
const PAUSE: i64 = 4 * 60 * 60 * 1000;
const LONGEST: usize = 12_000;

/// One conversation with a person or a group.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Talk {
    /// The app's own name for it, or empty if the app does not show one
    pub id: String,
    pub title: String,
    pub app: String,
    /// With one person, not a group
    pub direct: bool,
    /// Muted, so it is left out when the user asks what is new
    pub quiet: bool,
    /// Where the picture of the person or group is on this computer
    pub face: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    /// The app's own name for it, or empty if the app does not show one
    pub id: String,
    /// In milliseconds
    pub time: i64,
    /// `ME` for the user, `SOMEONE` if the app did not show who it was
    pub sender: String,
    /// What the app knows the writer by, like their phone number, or empty. Names can be shared and changed, this not.
    pub person: String,
    pub text: String,
    /// The message it answers, like "Tara: are you coming", or empty
    pub reply: String,
    /// Where its picture is on this computer
    pub picture: Option<String>,
    /// Where its picture stands in the window, to copy it from there
    pub photo: Option<Area>,
}

/// What came of keeping messages.
#[derive(Debug, Default, PartialEq)]
pub struct Kept {
    pub new: usize,
    /// Messages whose picture is not stored yet, by their place in the list and their name in the database
    pub without_photo: Vec<(usize, String)>,
    /// Where the chat is kept
    pub chat: String,
}

/// A chat for the list the user picks from.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Known {
    pub id: String,
    pub title: String,
    pub app: String,
    pub messages: i64,
    pub newest: i64,
    /// The user does not want it to be read
    pub never: bool,
}

/// How much is known from each app.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct AppCount {
    pub app: String,
    pub chats: i64,
    pub messages: i64,
}

/// Someone who wrote last and got no answer yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting {
    pub title: String,
    /// What they wrote since the user's last message, oldest first
    pub lines: Vec<Unanswered>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Unanswered {
    pub time: i64,
    pub sender: String,
    pub text: String,
}

/// A message the way it is searched.
struct Line {
    time: i64,
    sender: String,
    text: String,
}

/// Versions before 0.2 kept the chats in other tables, under names of another app.
pub fn take_over(connection: &rusqlite::Connection) -> Result<()> {
    let old: i64 =
        connection.query_row("SELECT count(*) FROM sqlite_master WHERE name = 'beeper_chats'", [], |r| r.get(0))?;
    if old == 0 {
        return Ok(());
    }
    let change = connection.unchecked_transaction()?;
    let has_kind: i64 =
        change.query_row("SELECT count(*) FROM pragma_table_info('beeper_chats') WHERE name = 'quiet'", [], |r| {
            r.get(0)
        })?;
    let kind = if has_kind > 0 { "direct, quiet" } else { "0, 0" };
    let chats: Vec<(String, String, String, bool, bool)> = change
        .prepare(&format!("SELECT id, title, network, {kind} FROM beeper_chats WHERE network <> 'Beeper'"))?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (old, title, app, direct, quiet) in chats {
        let named =
            |id: &str| key_of(&Talk { id: id.into(), title: title.clone(), app: app.clone(), ..Default::default() });
        let add = |id: &str| {
            change.execute(
                "INSERT OR IGNORE INTO talks (id, title, app, direct, quiet) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, title, app, direct, quiet],
            )
        };
        let mut new = named("");
        if add(&new)? == 0 {
            // Another chat has the same title
            new = named(&old);
            add(&new)?;
        }
        change.execute(
            "INSERT OR IGNORE INTO messages (chat_id, id, time, sender, text)
             SELECT ?1, id, time, sender, text FROM beeper_messages WHERE chat_id = ?2",
            [&new, &old],
        )?;
        change.execute(
            "UPDATE talks SET seen = (SELECT coalesce(max(time), 0) FROM messages WHERE chat_id = ?1) WHERE id = ?1",
            [&new],
        )?;
        for table in ["files", "learned"] {
            change.execute(
                &format!("UPDATE OR IGNORE {table} SET path = ?1 WHERE path = ?2"),
                [format!("{PREFIX}{new}"), format!("beeper:{old}")],
            )?;
        }
        change.execute(
            "UPDATE turns SET sources = replace(sources, ?2, ?1)",
            [format!("{PREFIX}{new}"), format!("beeper:{old}")],
        )?;
    }
    change.execute_batch(
        "DELETE FROM chunks_fts WHERE rowid IN
             (SELECT c.id FROM chunks c JOIN files f ON f.id = c.file_id WHERE f.path LIKE 'beeper:%');
         DELETE FROM files WHERE path LIKE 'beeper:%';
         DELETE FROM learned WHERE path LIKE 'beeper:%';
         DROP TABLE beeper_messages;
         DROP TABLE beeper_chats;",
    )?;
    change.commit()?;
    Ok(())
}

/// Older versions did not know who a message is from beyond a name, and took the one before for it in groups. Those
/// groups are read once more.
pub fn add_people(connection: &rusqlite::Connection) -> Result<()> {
    let has: i64 = connection.query_row(
        "SELECT count(*) FROM pragma_table_info('messages') WHERE name = 'person'",
        [],
        |r| r.get(0),
    )?;
    if has == 0 {
        connection.execute_batch(
            "ALTER TABLE messages ADD COLUMN person TEXT NOT NULL DEFAULT '';
             ALTER TABLE messages ADD COLUMN reply TEXT NOT NULL DEFAULT '';
             ALTER TABLE talks ADD COLUMN own TEXT;
             UPDATE talks SET seen = 0 WHERE app = 'WhatsApp' AND NOT direct;
             UPDATE messages SET person = '?' WHERE sender <> 'Me'
                 AND chat_id IN (SELECT id FROM talks WHERE app = 'WhatsApp' AND NOT direct);",
        )?;
    }
    Ok(())
}

/// Older versions took "Kiran joined via an invite link" for a message.
pub fn drop_events(connection: &rusqlite::Connection) -> Result<()> {
    const DONE: &str = "events_dropped";
    let is_done: i64 = connection.query_row("SELECT count(*) FROM settings WHERE name = ?1", [DONE], |r| r.get(0))?;
    if is_done > 0 {
        return Ok(());
    }
    let mut query = connection.prepare(
        "SELECT m.chat_id, m.id, m.text FROM messages m JOIN talks c ON c.id = m.chat_id
         WHERE m.sender = c.title OR m.sender = ?1 OR m.text LIKE m.sender || '%'",
    )?;
    let rows = query.query_map([SOMEONE], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
    let events: Vec<_> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let change = connection.unchecked_transaction()?;
    for (chat, id, _) in events.iter().filter(|(_, _, text)| crate::apps::whatsapp::is_event(text)) {
        change.execute("DELETE FROM messages WHERE chat_id = ?1 AND id = ?2", [chat, id])?;
    }
    change.execute("INSERT INTO settings (name, value) VALUES (?1, '1')", [DONE])?;
    change.commit()?;
    Ok(())
}

fn short_hash(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().take(9).map(|b| format!("{b:02x}")).collect()
}

/// A stored message while new ones are compared with it.
struct Same {
    id: String,
    minute: i64,
    text: String,
    length: usize,
    sender: String,
    person: String,
    has_photo: bool,
    taken: bool,
}

/// Stands for the number of a writer in messages from before the writer was known for sure
const UNSURE: &str = "?";

impl Same {
    /// Whether these can be the same person, for two messages with the same words in the same minute.
    fn can_be_from(&self, sender: &str, person: &str) -> bool {
        if self.sender == SOMEONE || sender == SOMEONE || self.person == UNSURE {
            return true;
        }
        (self.sender == ME) == (sender == ME)
            && (person.is_empty() || self.person.is_empty() || person == self.person)
    }

    /// Whether the new name is the better one. A short "ok" can just as well be from someone else.
    fn is_worse_than(&self, sender: &str, person: &str) -> bool {
        const LONG: usize = 24;
        sender != SOMEONE
            && sender != self.sender
            && !self.sender.starts_with(sender)
            && (self.sender == SOMEONE
                || self.person == UNSURE
                || !person.is_empty() && person == self.person
                || self.text.len() > LONG)
    }
}

fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The same words, or one is how the other starts. Spaces don't count, an app leaves out some next to emojis.
fn is_same(a: &str, b: &str) -> bool {
    let (a, b) = (squeezed(a), squeezed(b));
    let start = |long: &str, short: &str| {
        let short = short.trim_end_matches(['\u{2026}', '.']);
        short.chars().count() > 17 && long.starts_with(short)
    };
    a == b || start(&a, &b) || start(&b, &a) || is_with_preview(&a, &b) || is_with_preview(&b, &a)
}

/// The preview of a link stands in front of the message, but only once it is loaded.
fn is_with_preview(long: &str, short: &str) -> bool {
    short.contains("://") && long.len() > short.len() && long.ends_with(short)
}

/// Whether we made up the name of a message ourselves, from its minute.
fn is_unnamed(id: &str, minute: i64) -> bool {
    id.strip_prefix(&minute.to_string()).is_some_and(|rest| rest.starts_with('-'))
}

fn squeezed(text: &str) -> String {
    text.split_whitespace().collect()
}

/// An id that starts with this is where the chat is kept already
const KEPT: &str = "kept:";
/// One that starts with this is for a chat that only shares its title with another one
const TWIN: &str = "twin:";

/// The name a chat is stored under.
fn key_of(talk: &Talk) -> String {
    if let Some(key) = talk.id.strip_prefix(KEPT) {
        return key.into();
    }
    let name = if talk.id.is_empty() { &talk.title } else { &talk.id };
    format!("{}/{}", talk.app, short_hash(name))
}

/// Splits a chat into conversations. The same messages always give the same pieces, so old ones keep their embedding.
fn conversations(lines: &[Line]) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    let mut before: Option<i64> = None;
    let local = |time: i64| DateTime::from_timestamp_millis(time).map(|t| t.with_timezone(&Local));
    for line in lines {
        let at = local(line.time);
        let clock = at.map(|t| t.format("%H:%M ").to_string()).unwrap_or_default();
        let entry = format!("{clock}{}: {}", line.sender, line.text);
        let fits = sections.last().is_some_and(|s| s.text.len() + entry.len() < PASSAGE);
        // The day stands over a piece, so a new day starts a new one
        let is_near = |time: i64| {
            line.time - time < PAUSE && local(time).map(|t| t.date_naive()) == at.map(|t| t.date_naive())
        };
        if fits && before.is_some_and(is_near) {
            let last = sections.last_mut().expect("it fits into one");
            last.text.push('\n');
            last.text.push_str(&entry);
        } else {
            let label = at.map(|t| t.format("%A %-d %B %Y, %H:%M").to_string());
            sections.push(Section { page: None, label: label.unwrap_or_default(), text: entry });
        }
        before = Some(line.time);
    }
    sections
}

/// The chat whose title shares the most words with the message.
fn named(chats: &[(String, String)], message: &str) -> Option<String> {
    const COMMON: &[&str] = &[
        "the",
        "and",
        "for",
        "you",
        "chat",
        "group",
        "what",
        "with",
        "from",
        "whatsapp",
        "discord",
        "telegram",
        "slack",
        "teams",
        "instagram",
        "new",
    ];
    // A pasted message would name all kinds of people
    let said = words(cut(message, 300));
    let whole = format!(" {} ", said.join(" "));
    let mut best: Option<(usize, String)> = None;
    for (id, title) in chats {
        let names = words(title);
        let score =
            names.iter().filter(|w| w.chars().count() > 2 && !COMMON.contains(&w.as_str()) && said.contains(w)).count();
        // Two people can share a first name
        let exact = score > 0 && whole.contains(&format!(" {} ", names.join(" ")));
        let score = if exact { score + 10 } else { score };
        // Chats come newest first, so the newest one wins a tie
        if score > best.as_ref().map_or(0, |(top, _)| *top) {
            best = Some((score, id.clone()));
        }
    }
    best.map(|(_, id)| id)
}

fn asks_for_new(said: &[String]) -> bool {
    const NEW: &[&str] =
        &["latest", "recent", "new", "unread", "today", "last", "texted", "messaged", "answer", "reply", "waiting"];
    const TALK: &[&str] =
        &["message", "messages", "chat", "chats", "text", "texts", "dms", "texted", "messaged", "who", "everyone"];
    let has = |list: &[&str]| said.iter().any(|w| list.contains(&w.as_str()));
    has(NEW) && has(TALK)
}

/// Everyone who wrote last and got no answer yet, if the user asks what is new. The model alone tends to miss some.
pub fn waiting(db: &Db, message: &str) -> Result<Option<String>> {
    if named(&db.message_chats()?, message).is_some() || !asks_for_new(&words(cut(message, 300))) {
        return Ok(None);
    }
    let mut list = String::new();
    for person in db.waiting_chats(8)? {
        let now = Local::now();
        let line = |l: &Unanswered| {
            let text = crate::calendar::dated(cut(&l.text, 300), l.time);
            format!("{} {}: {text}", crate::recap::when(l.time, now), l.sender)
        };
        let lines: Vec<String> = person.lines.iter().map(line).collect();
        list.push_str(&format!("- In the chat \"{}\"\n  {}\n", person.title, lines.join("\n  ")));
    }
    Ok((!list.is_empty()).then_some(list))
}

/// What the person the user names wrote since the user last answered them.
pub fn unanswered(db: &Db, message: &str) -> Result<Option<String>> {
    let Some(chat) = named(&db.message_chats()?, message) else { return Ok(None) };
    let lines = db.since_answer(&chat)?;
    let line = |l: &Unanswered| format!("{}: {}", l.sender, crate::calendar::dated(&l.text, l.time));
    Ok((!lines.is_empty()).then(|| lines.iter().map(line).collect::<Vec<_>>().join("\n")))
}

/// Where the chat the user names is kept, if they name one.
pub fn named_chat(db: &Db, message: &str) -> Result<Option<String>> {
    Ok(named(&db.message_chats()?, message).map(|id| format!("{PREFIX}{id}")))
}

/// The newest passages of the chat the user names, or of the newest chats if they ask what is new.
pub fn newest(db: &Db, message: &str) -> Result<Vec<i64>> {
    let chats = db.message_chats()?;
    if let Some(chat) = named(&chats, message) {
        return db.last_passages(&chat, 2);
    }
    if !asks_for_new(&words(cut(message, 300))) {
        return Ok(Vec::new());
    }
    let mut passages = Vec::new();
    for (id, _) in chats.iter().take(4) {
        passages.extend(db.last_passages(id, 1)?);
    }
    Ok(passages)
}

/// The newest messages of one chat, oldest first
#[derive(Debug, Default, Clone)]
pub struct Recent {
    pub id: String,
    pub title: String,
    pub network: String,
    /// With one person, not a group
    pub direct: bool,
    pub lines: Vec<Said>,
    /// Where the picture of the person or group is
    pub face: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct Said {
    /// "You" for the user
    pub who: String,
    /// What the app knows the writer by, or empty
    pub person: String,
    pub text: String,
    /// The message it answers, like "Tara: are you coming", or empty
    pub reply: String,
    pub time: i64,
    /// Where its pictures are
    pub pictures: Vec<String>,
}

impl Recent {
    /// Someone wrote to the user alone and got no answer yet.
    pub fn is_waiting(&self) -> bool {
        self.direct && self.lines.last().is_some_and(|l| l.who != "You")
    }

    /// For tests of the model, from lines like "Tara: hello".
    #[cfg(test)]
    pub fn made_up(title: &str, lines: &[&str]) -> Self {
        let said = |line: &&str| {
            let (who, text) = line.split_once(": ").unwrap();
            Said { who: who.into(), text: text.into(), ..Default::default() }
        };
        Self { title: title.into(), lines: lines.iter().map(said).collect(), ..Default::default() }
    }
}

impl Db {
    /// Adds what was read from one chat and returns how many messages were new.
    /// Reading the same ones again changes nothing.
    pub fn keep(&self, talk: &Talk, messages: &[Message]) -> Result<usize> {
        Ok(self.keep_all(talk, messages)?.new)
    }

    /// The same, and says which photos are still missing.
    pub fn keep_all(&self, talk: &Talk, messages: &[Message]) -> Result<Kept> {
        let Some(id) = self.chat_for(talk)? else { return Ok(Kept::default()) };
        let own = self.account(&talk.app)?.told;
        let mut without_photo = Vec::new();
        let new = {
            let mut db = self.lock();
            let change = db.transaction()?;
            let mut new = 0;
            // Without a name of its own a message is known by its minute and its words
            // too, and one with a name can have come without it before
            let times = messages.iter().filter(|m| m.time > 0).map(|m| m.time);
            let (first, last) = times.fold((i64::MAX, 0), |(first, last), t| (first.min(t), last.max(t)));
            let mut known: Vec<Same> = Vec::new();
            if last > 0 {
                let mut query = change.prepare_cached(
                    "SELECT id, time, text, sender, picture IS NOT NULL, person FROM messages
                     WHERE chat_id = ?1 AND time BETWEEN ?2 - 60000 AND ?3 + 60000 ORDER BY time, id",
                )?;
                let rows = query.query_map(params![id, first, last], |r| {
                    let (id, time, text): (String, i64, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
                    Ok(Same {
                        id,
                        minute: time.div_euclid(60_000),
                        length: text.len(),
                        text: plain(&text),
                        sender: r.get(3)?,
                        has_photo: r.get(4)?,
                        person: r.get(5)?,
                        taken: false,
                    })
                })?;
                known = rows.collect::<rusqlite::Result<_>>()?;
            }
            for (place, message) in messages.iter().enumerate() {
                let text = cut(message.text.trim(), LONGEST);
                let minute = message.time.div_euclid(60_000);
                if text.is_empty() || message.time <= 0 {
                    continue;
                }
                let sender = Some(message.sender.trim()).filter(|s| !s.is_empty()).unwrap_or(SOMEONE);
                // The user said themself that this name is theirs here
                let is_own = own.iter().any(|o| o == sender) && !(talk.direct && talk.title == sender);
                let sender = if is_own { ME } else { sender };
                let (person, reply) = (message.person.trim(), cut(message.reply.trim(), 300));
                if !person.is_empty() && ![ME, SOMEONE].contains(&sender) {
                    change.execute(
                        "INSERT INTO people (app, id, name) VALUES (?1, ?2, ?3)
                         ON CONFLICT (app, id) DO UPDATE SET name = ?3",
                        params![talk.app, person, sender],
                    )?;
                }
                let words = plain(text);
                if !message.id.is_empty() {
                    let old = known.iter_mut().find(|k| {
                        !k.taken
                            && is_unnamed(&k.id, minute)
                            && k.minute == minute
                            && is_same(&k.text, &words)
                            && k.can_be_from(sender, person)
                    });
                    let mut picture = message.picture.clone();
                    if let Some(old) = old {
                        old.taken = true;
                        picture = picture.or(change.query_row(
                            "DELETE FROM messages WHERE chat_id = ?1 AND id = ?2 RETURNING picture",
                            params![id, old.id],
                            |r| r.get(0),
                        )?);
                    }
                    new += change.execute(
                        "INSERT INTO messages (chat_id, id, time, sender, text, picture, person, reply)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                         ON CONFLICT (chat_id, id) DO UPDATE SET sender = iif(?4 = ?9, sender, ?4), text = ?5,
                             picture = coalesce(?6, picture), person = iif(?7 = '', person, ?7), reply = ?8
                         WHERE text <> ?5 OR sender <> ?4 AND ?4 <> ?9",
                        params![id, message.id, message.time, sender, text, picture, person, reply, SOMEONE],
                    )?;
                    if message.photo.is_some() {
                        let has: bool = change.query_row(
                            "SELECT picture IS NOT NULL FROM messages WHERE chat_id = ?1 AND id = ?2",
                            params![id, message.id],
                            |r| r.get(0),
                        )?;
                        if !has {
                            without_photo.push((place, message.id.clone()));
                        }
                    }
                    continue;
                }
                let fits = |k: &&mut Same| {
                    !k.taken && k.minute == minute && is_same(&k.text, &words) && k.can_be_from(sender, person)
                };
                let same = known.iter_mut().filter(fits).min_by_key(|k| k.sender != sender);
                if let Some(same) = same {
                    same.taken = true;
                    if message.photo.is_some() && !same.has_photo {
                        without_photo.push((place, same.id.clone()));
                    }
                    // Seen better this time
                    if same.is_worse_than(sender, person) {
                        new += change.execute(
                            "UPDATE messages SET sender = ?3, person = ?4, reply = ?5 WHERE chat_id = ?1 AND id = ?2",
                            params![id, same.id, sender, person, reply],
                        )?;
                    } else if !person.is_empty() || !reply.is_empty() {
                        change.execute(
                            "UPDATE messages SET person = iif(?3 = '', person, ?3), reply = iif(?4 = '', reply, ?4)
                             WHERE chat_id = ?1 AND id = ?2",
                            params![id, same.id, person, reply],
                        )?;
                    }
                    // A list only shows how a long message starts
                    let is_only_preview = !is_unnamed(&same.id, minute) && is_with_preview(&squeezed(text), &squeezed(&same.text));
                    if text.len() > same.length + 3 && !is_only_preview {
                        new += change.execute(
                            "UPDATE messages SET text = ?3 WHERE chat_id = ?1 AND id = ?2",
                            params![id, same.id, text],
                        )?;
                    }
                    continue;
                }
                let count = known.iter().filter(|k| k.minute == minute && k.text == words).count();
                let name = format!("{minute}-{}-{count}", short_hash(&words));
                new += change.execute(
                    "INSERT OR IGNORE INTO messages (chat_id, id, time, sender, text, picture, person, reply)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![id, name, message.time, sender, text, message.picture, person, reply],
                )?;
                if message.photo.is_some() {
                    without_photo.push((place, name.clone()));
                }
                known.push(Same {
                    id: name,
                    minute,
                    length: text.len(),
                    text: words,
                    sender: sender.into(),
                    person: person.into(),
                    has_photo: message.picture.is_some(),
                    taken: true,
                });
            }
            change.commit()?;
            new
        };
        if new > 0 {
            self.index_chat(&id)?;
        }
        Ok(Kept { new, without_photo, chat: id })
    }

    /// Version 0.3.2 could save the messages of one Slack chat under the names of others too. Nobody can tell from here
    /// where they belong, so all copies go, and these chats are read again from the start.
    pub fn drop_strays(&self) -> Result<usize> {
        const DONE: &str = "no strays";
        if !self.setting(DONE)?.is_empty() {
            return Ok(0);
        }
        let gone: Vec<(String, String)> = {
            let mut db = self.lock();
            let change = db.transaction()?;
            let gone = {
                // Slack tells the time to the millisecond, so the same words at the same time are the same message
                let mut query = change.prepare(
                    "WITH slack AS MATERIALIZED (
                         SELECT m.chat_id, m.id, m.time, m.text FROM messages m JOIN talks c ON c.id = m.chat_id
                         WHERE c.app = 'Slack' AND m.time % 1000 <> 0),
                     strays AS MATERIALIZED (
                         SELECT time, text FROM slack GROUP BY time, text HAVING count(DISTINCT chat_id) > 1)
                     SELECT s.chat_id, s.id FROM strays x JOIN slack s ON s.time = x.time AND s.text = x.text
                     ORDER BY s.chat_id",
                )?;
                let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<rusqlite::Result<Vec<(String, String)>>>()?
            };
            for (chat, id) in &gone {
                change.execute("DELETE FROM messages WHERE chat_id = ?1 AND id = ?2", [chat, id])?;
                change.execute("UPDATE talks SET seen = 0 WHERE id = ?1", [chat])?;
            }
            change.commit()?;
            gone
        };
        let mut chats: Vec<&String> = gone.iter().map(|(chat, _)| chat).collect();
        chats.dedup();
        for chat in chats {
            self.index_chat(chat)?;
        }
        self.save_setting(DONE, "yes")?;
        Ok(gone.len())
    }

    /// Older versions kept a message with a link twice, with and without its preview. The one with a name of its own
    /// stays, or else the longer one.
    pub fn drop_doubles(&self) -> Result<usize> {
        const DONE: &str = "no doubles";
        if !self.setting(DONE)?.is_empty() {
            return Ok(0);
        }
        type Row = (String, String, i64, String, String, bool, bool);
        let mut gone: Vec<(String, String)> = Vec::new();
        {
            let db = self.lock();
            let mut query = db.prepare(
                "SELECT m.chat_id, m.id, m.time / 60000, m.sender, m.text, m.picture IS NOT NULL, c.direct
                 FROM messages m JOIN talks c ON c.id = m.chat_id
                 ORDER BY m.chat_id, m.time / 60000, m.id LIKE (m.time / 60000) || '-%', length(m.text) DESC, m.id DESC",
            )?;
            let rows = query.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })?;
            let rows: Vec<Row> = rows.collect::<rusqlite::Result<_>>()?;
            for minute in rows.chunk_by(|a, b| a.0 == b.0 && a.2 == b.2) {
                for (place, short) in minute.iter().enumerate() {
                    let is_double = |long: &Row| {
                        let both = [&long.3, &short.3];
                        // There is only one other person in a direct chat, whatever names they had
                        let is_renamed = short.6 && !both.iter().any(|s| *s == ME) && long.3 != short.3;
                        let is_their = long.3 == short.3 || is_renamed || both.iter().any(|s| *s == SOMEONE);
                        // "ok" and "ok" can really be two
                        let is_other = is_renamed || !is_unnamed(&long.1, long.2) || plain(&long.4) != plain(&short.4);
                        is_their && is_other && is_same(&long.4, &short.4)
                    };
                    if is_unnamed(&short.1, short.2) && !short.5 && minute[..place].iter().any(is_double) {
                        gone.push((short.0.clone(), short.1.clone()));
                    }
                }
            }
            // The same words in the same millisecond are one message too, stored under an older name
            let mut query = db.prepare(
                "SELECT m.chat_id, m.id FROM messages m WHERE m.time % 1000 <> 0 AND EXISTS (
                     SELECT 1 FROM messages o WHERE o.chat_id = m.chat_id AND o.time = m.time AND o.text = m.text
                         AND length(o.id) > length(m.id) AND (m.picture IS NULL OR o.picture IS NOT NULL))",
            )?;
            let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            gone.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
            gone.sort();
            gone.dedup();
            for (chat, id) in &gone {
                db.execute("DELETE FROM messages WHERE chat_id = ?1 AND id = ?2", [chat, id])?;
            }
        }
        let mut chats: Vec<&String> = gone.iter().map(|(chat, _)| chat).collect();
        chats.dedup();
        for chat in chats {
            self.index_chat(chat)?;
        }
        self.save_setting(DONE, "yes")?;
        Ok(gone.len())
    }

    /// Two chats of an app can have the same title. If the app shows no id either, they are told apart by what was said
    /// in them. The id of the talk is filled in then. False if it can't be known, and then nothing may be kept.
    /// `shown` is how many chats with this title the app lists.
    pub fn tell_apart(&self, talk: &mut Talk, messages: &[Message], shown: usize) -> Result<bool> {
        if !talk.id.is_empty() || messages.is_empty() {
            return Ok(true);
        }
        let db = self.read();
        let mut query =
            db.prepare_cached("SELECT id, direct FROM talks WHERE app = ?1 AND title = ?2 AND NOT never ORDER BY id")?;
        let rows = query.query_map([&talk.app, &talk.title], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let known = rows.collect::<rusqlite::Result<Vec<(String, bool)>>>()?;
        let (first, last) =
            messages.iter().fold((i64::MAX, 0), |(first, last), m| (first.min(m.time), last.max(m.time)));
        let mut said = db.prepare_cached(
            "SELECT time, text FROM messages WHERE chat_id = ?1 AND time BETWEEN ?2 - 60000 AND ?3 + 60000",
        )?;
        let mut others = 0;
        for (id, _) in &known {
            let rows = said.query_map(params![id, first, last], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let there = rows.collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
            let is_there = |m: &Message| {
                there.iter().any(|(time, text)| {
                    time.div_euclid(60_000) == m.time.div_euclid(60_000) && is_same(&plain(text), &plain(&m.text))
                })
            };
            if messages.iter().any(is_there) {
                talk.id = format!("{KEPT}{id}");
                return Ok(true);
            }
            // At the same time something else was said there
            others += usize::from(there.len() > 1 && messages.len() > 1);
        }
        match known.len() {
            0 => Ok(true),
            1 if others == 0 && shown < 2 => Ok(true),
            count if others == count || count < shown => {
                talk.id = format!("{TWIN}{} {first}", talk.title);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Whether a chat with one person, as far as it is known.
    pub fn is_direct(&self, app: &str, title: &str) -> Result<Option<bool>> {
        let sql = "SELECT direct FROM talks WHERE app = ?1 AND title = ?2 LIMIT 1";
        Ok(self.read().query_row(sql, [app, title], |r| r.get(0)).optional()?)
    }

    /// Whether more than one chat has this title.
    pub fn is_shared_title(&self, app: &str, title: &str) -> Result<bool> {
        let sql = "SELECT count(*) > 1 FROM talks WHERE app = ?1 AND title = ?2";
        Ok(self.read().query_row(sql, [app, title], |r| r.get(0))?)
    }

    /// Stores the photo of a message, locked like the message itself.
    pub fn keep_photo(&self, chat: &str, message: &str, jpeg: &[u8]) -> Result<()> {
        let place = format!("{PHOTO}{}", short_hash(&format!("{chat} {message}")));
        let db = self.lock();
        db.execute("INSERT OR REPLACE INTO photos (place, chat_id, jpeg) VALUES (?1, ?2, ?3)", params![place, chat, jpeg])?;
        db.execute("UPDATE messages SET picture = ?3 WHERE chat_id = ?1 AND id = ?2", [chat, message, &place])?;
        Ok(())
    }

    /// Chats of an app that have no picture of the person yet.
    pub fn is_faceless(&self, app: &str, title: &str) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM talks WHERE app = ?1 AND title = ?2 AND NOT never AND face IS NULL)";
        Ok(!self.is_shared_title(app, title)? && self.read().query_row(sql, [app, title], |r| r.get(0))?)
    }

    /// Stores the picture of the person or group.
    pub fn keep_face(&self, app: &str, title: &str, jpeg: &[u8]) -> Result<()> {
        let db = self.lock();
        let sql = "SELECT id FROM talks WHERE app = ?1 AND title = ?2";
        let Some(chat): Option<String> = db.query_row(sql, [app, title], |r| r.get(0)).optional()? else { return Ok(()) };
        let place = format!("{PHOTO}{}", short_hash(&format!("{chat} face")));
        db.execute("INSERT OR REPLACE INTO photos (place, chat_id, jpeg) VALUES (?1, ?2, ?3)", params![place, chat, jpeg])?;
        db.execute("UPDATE talks SET face = ?2 WHERE id = ?1", [&chat, &place])?;
        Ok(())
    }

    /// The picture at a place that a message or a chat names.
    pub fn picture_at(&self, place: &str) -> Result<Vec<u8>> {
        if place.starts_with(PHOTO) {
            return Ok(self.read().query_row("SELECT jpeg FROM photos WHERE place = ?1", [place], |r| r.get(0))?);
        }
        Ok(std::fs::read(place)?)
    }

    /// Where this chat is kept. Nothing if the user does not want it to be read.
    fn chat_for(&self, talk: &Talk) -> Result<Option<String>> {
        let db = self.lock();
        let own = key_of(talk);
        // A chat can be known by its title only, from a place that did not show more
        let known: Option<(String, bool)> = db
            .query_row(
                "SELECT id, never FROM talks WHERE id = ?1 OR own = ?1
                     OR (app = ?2 AND title = ?3 AND (?4 OR ?6 AND id = ?5 AND own IS NULL))
                 ORDER BY never DESC, id = ?1 DESC, own = ?1 DESC LIMIT 1",
                params![
                    own,
                    talk.app,
                    talk.title,
                    talk.id.is_empty(),
                    key_of(&Talk { id: String::new(), ..talk.clone() }),
                    !talk.id.starts_with(TWIN)
                ],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let id = match known {
            Some((_, true)) => return Ok(None),
            Some((id, false)) => id,
            None => own.clone(),
        };
        // From now on it belongs to the chat with this id, and no other one with the same title gets it
        if id != own {
            db.execute("UPDATE talks SET own = ?2 WHERE id = ?1 AND own IS NULL", [&id, &own])?;
        }
        db.execute(
            "INSERT INTO talks (id, title, app, direct, quiet, face) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (id) DO UPDATE SET title = ?2, direct = ?4, quiet = ?5, face = coalesce(?6, face)",
            params![id, talk.title, talk.app, talk.direct, talk.quiet, talk.face],
        )?;
        Ok(Some(id))
    }

    /// Where a chat with this name of its own is stored, and if it must never be read.
    pub fn stored_as(&self, talk: &Talk) -> Result<Option<(String, bool)>> {
        let db = self.read();
        let mut query = db.prepare_cached("SELECT id, never FROM talks WHERE id = ?1")?;
        Ok(query.query_row([key_of(talk)], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    }

    /// Up to when the chat was read without a gap. Zero if it never was.
    pub fn seen(&self, talk: &Talk) -> Result<i64> {
        let Some(id) = self.chat_for(talk)? else { return Ok(0) };
        Ok(self.read().query_row("SELECT seen FROM talks WHERE id = ?1", [id], |r| r.get(0))?)
    }

    pub fn set_seen(&self, talk: &Talk, time: i64) -> Result<()> {
        if let Some(id) = self.chat_for(talk)? {
            let now = chrono::Utc::now().timestamp_millis();
            let sql = "UPDATE talks SET seen = max(seen, ?2), looked = ?3 WHERE id = ?1";
            self.lock().execute(sql, params![id, time, now])?;
        }
        Ok(())
    }

    /// When the chat was last read to where it was known, or 0.
    pub fn looked(&self, talk: &Talk) -> Result<i64> {
        let Some(id) = self.chat_for(talk)? else { return Ok(0) };
        Ok(self.read().query_row("SELECT looked FROM talks WHERE id = ?1", [id], |r| r.get(0))?)
    }

    /// If something of this chat was read before.
    pub fn has_chat(&self, talk: &Talk) -> Result<bool> {
        Ok(self
            .lock()
            .query_row("SELECT 1 FROM talks WHERE app = ?1 AND title = ?2", [&talk.app, &talk.title], |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// Whether the user said that this chat is never to be read.
    pub fn is_never(&self, app: &str, title: &str) -> Result<bool> {
        Ok(self
            .lock()
            .query_row("SELECT 1 FROM talks WHERE app = ?1 AND title = ?2 AND never", [app, title], |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// Every chat that is stored or left out, newest first.
    pub fn known_chats(&self) -> Result<Vec<Known>> {
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT t.id, t.title, t.app, count(m.id), coalesce(max(m.time), 0) AS newest, t.never
             FROM talks t LEFT JOIN messages m ON m.chat_id = t.id
             GROUP BY t.id HAVING count(m.id) > 0 OR t.never ORDER BY newest DESC",
        )?;
        let rows = query.query_map([], |r| {
            let (id, title, app) = (r.get(0)?, r.get(1)?, r.get(2)?);
            Ok(Known { id, title, app, messages: r.get(3)?, newest: r.get(4)?, never: r.get(5)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Deletes one chat with everything that was learned from it. With `never` it is not read again either.
    pub fn forget_chat(&self, id: &str, never: bool) -> Result<()> {
        self.forget_from(&format!("{PREFIX}{id}"), true)?;
        let db = self.lock();
        db.execute("DELETE FROM messages WHERE chat_id = ?1", [id])?;
        db.execute("DELETE FROM photos WHERE chat_id = ?1", [id])?;
        if never {
            db.execute("UPDATE talks SET never = 1, face = NULL WHERE id = ?1", [id])?;
        } else {
            db.execute("DELETE FROM talks WHERE id = ?1", [id])?;
        }
        Ok(())
    }

    /// The user wants this chat to be read after all.
    pub fn allow_chat(&self, id: &str) -> Result<()> {
        self.lock().execute("DELETE FROM talks WHERE id = ?1 AND never", [id])?;
        Ok(())
    }

    /// Never read a chat that is not stored yet.
    pub fn never_read(&self, app: &str, title: &str) -> Result<()> {
        let talk = Talk { title: title.into(), app: app.into(), ..Default::default() };
        if let Some(id) = self.chat_for(&talk)? {
            self.forget_chat(&id, true)?;
        }
        Ok(())
    }

    /// Deletes everything from one app. Chats the user never wants to be read stay left out.
    pub fn forget_app(&self, app: &str) -> Result<()> {
        self.forget_from(&format!("{PREFIX}{app}/"), false)?;
        let db = self.lock();
        db.execute("DELETE FROM messages WHERE chat_id IN (SELECT id FROM talks WHERE app = ?1)", [app])?;
        db.execute("DELETE FROM photos WHERE chat_id IN (SELECT id FROM talks WHERE app = ?1)", [app])?;
        db.execute("DELETE FROM people WHERE app = ?1", [app])?;
        db.execute("DELETE FROM talks WHERE app = ?1 AND NOT never", [app])?;
        Ok(())
    }

    /// Removes what the search and the memory know about a chat, or about all that start like this.
    fn forget_from(&self, start: &str, whole: bool) -> Result<()> {
        let is_it = |path: &str| if whole { path == start } else { path.starts_with(start) };
        self.forget(|path| !is_it(path))?;
        let ids: Vec<i64> = {
            let db = self.read();
            let mut query = db.prepare("SELECT id, path FROM files WHERE substr(path, 1, length(?1)) = ?1")?;
            let rows = query.query_map([start], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?;
            let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            rows.into_iter().filter(|(_, path)| is_it(path)).map(|(id, _)| id).collect()
        };
        ids.into_iter().try_for_each(|id| self.remove_file(id))
    }

    pub fn app_counts(&self) -> Result<Vec<AppCount>> {
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT t.app, count(DISTINCT t.id), count(*) FROM talks t JOIN messages m ON m.chat_id = t.id
             GROUP BY t.app ORDER BY 3 DESC",
        )?;
        let rows = query.query_map([], |r| Ok(AppCount { app: r.get(0)?, chats: r.get(1)?, messages: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The apps that chats came from, for the model.
    pub fn networks(&self) -> Result<Vec<String>> {
        Ok(self.app_counts()?.into_iter().map(|a| a.app).collect())
    }

    /// Whether a picture belongs to a stored message or chat, so nothing else on the computer can be asked for.
    pub fn is_picture(&self, place: &str) -> Result<bool> {
        Ok(self.read().query_row(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE picture = ?1) OR EXISTS (SELECT 1 FROM talks WHERE face = ?1)",
            [place],
            |r| r.get(0),
        )?)
    }

    /// The chats with the newest messages, of one app if it is named. Muted ones are left out.
    pub fn recent_chats(&self, network: Option<&str>, most: usize) -> Result<Vec<Recent>> {
        const DAYS: i64 = 3 * 24 * 60 * 60 * 1000;
        self.chats_since(network, chrono::Utc::now().timestamp_millis() - DAYS, most, 12)
    }

    /// Conversations by mail and when someone else last wrote in them, the newest first. With words it is only what came
    /// from someone who is called like that, or whose address has them.
    pub fn mails_from(&self, from: &[String]) -> Result<Vec<(String, i64)>> {
        let apps: Vec<&str> = crate::apps::APPS.iter().filter(|a| a.is_mail).map(|a| a.name).collect();
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT c.id, c.app, m.sender, m.person, max(m.time) FROM talks c JOIN messages m ON m.chat_id = c.id
             WHERE m.sender <> ?1 AND NOT c.never GROUP BY c.id, m.sender, m.person ORDER BY 5 DESC",
        )?;
        let mut rows = query.query([ME])?;
        let mut found: Vec<(String, i64)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        while let Some(row) = rows.next()? {
            let app: String = row.get(1)?;
            let who = format!("{} {}", row.get::<_, String>(2)?, row.get::<_, String>(3)?).to_lowercase();
            if apps.contains(&app.as_str()) && from.iter().all(|w| who.contains(w.as_str())) {
                let id: String = row.get(0)?;
                if seen.insert(id.clone()) {
                    found.push((id, row.get(4)?));
                }
            }
        }
        Ok(found)
    }

    /// The same from a point in time on, with up to `longest` messages of each.
    pub fn chats_since(&self, network: Option<&str>, since: i64, most: usize, longest: usize) -> Result<Vec<Recent>> {
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT c.id, max(m.time) AS newest FROM talks c JOIN messages m ON m.chat_id = c.id
             WHERE NOT c.quiet AND (?1 IS NULL OR c.app = ?1)
             GROUP BY c.id HAVING newest > ?2 ORDER BY newest DESC LIMIT ?3",
        )?;
        let rows = query.query_map(params![network, since, most as i64], |r| r.get::<_, String>(0))?;
        let ids = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut recent = Vec::new();
        for id in ids {
            recent.extend(self.chat_between(&db, &id, since, i64::MAX, longest)?);
        }
        crate::people::tell_apart(&mut recent);
        Ok(recent)
    }

    /// The last messages of one chat. Nothing if the chat is gone.
    pub fn one_chat(&self, id: &str, from: i64, to: i64, longest: usize) -> Result<Option<Recent>> {
        self.chat_between(&self.read(), id, from, to, longest)
    }

    fn chat_between(
        &self,
        db: &rusqlite::Connection,
        id: &str,
        from: i64,
        to: i64,
        longest: usize,
    ) -> Result<Option<Recent>> {
        let mut query = db.prepare_cached("SELECT title, app, direct, face FROM talks WHERE id = ?1 AND NOT never")?;
        let chat = query.query_row([id], |r| {
            Ok(Recent {
                id: id.into(),
                title: r.get(0)?,
                network: r.get(1)?,
                direct: r.get(2)?,
                face: r.get(3)?,
                lines: vec![],
            })
        });
        let Some(mut chat) = chat.optional()? else { return Ok(None) };
        let account = self.account_in(db, &chat.network)?;
        // Who wrote is not certain in groups that were read before it could be seen, so no name is better than a wrong one
        let mut last = db.prepare_cached(
            "SELECT m.time, iif(m.person = ?6, ?7, coalesce(p.name, m.sender)), m.text, m.picture,
                 iif(m.person = ?6, '', m.person), m.reply
             FROM (SELECT * FROM messages WHERE chat_id = ?1 AND time BETWEEN ?2 AND ?3 ORDER BY time DESC, id DESC LIMIT ?4) m
             LEFT JOIN people p ON p.app = ?5 AND p.id = m.person AND m.person <> '' AND m.sender <> 'Me'
             ORDER BY m.time, m.id",
        )?;
        let rows = last.query_map(params![id, from, to, longest as i64, chat.network, UNSURE, SOMEONE], |r| {
            let sender: String = r.get(1)?;
            let picture: Option<String> = r.get(3)?;
            Ok(Said {
                time: r.get(0)?,
                who: if sender == ME { "You".into() } else { sender },
                text: account.with_you(&r.get::<_, String>(2)?),
                pictures: picture.into_iter().collect(),
                person: r.get(4)?,
                reply: account.with_you(&r.get::<_, String>(5)?),
            })
        })?;
        chat.lines = rows.collect::<rusqlite::Result<_>>()?;
        Ok(Some(chat))
    }

    /// The chats with messages that have a word which starts like one of these, each with only those messages.
    pub fn chats_about(&self, app: Option<&str>, topics: &[String]) -> Result<Vec<Recent>> {
        const LONGEST: usize = 400;
        let ids: Vec<String> = {
            let db = self.read();
            let mut query = db.prepare_cached(
                "SELECT DISTINCT c.id FROM talks c JOIN messages m ON m.chat_id = c.id
                 WHERE NOT c.never AND NOT c.quiet AND (?1 IS NULL OR c.app = ?1) AND m.text LIKE '%' || ?2 || '%'",
            )?;
            let first = topics.iter().max_by_key(|t| t.len()).map_or("", String::as_str);
            let rows = query.query_map(params![app, first], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut found = Vec::new();
        for id in ids {
            let Some(mut chat) = self.one_chat(&id, 0, i64::MAX, 5000)? else { continue };
            chat.lines.retain(|l| {
                let said = crate::search::words(cut(&l.text, LONGEST));
                topics.iter().all(|t| said.iter().any(|w| w.starts_with(t.as_str())))
            });
            if !chat.lines.is_empty() {
                found.push(chat);
            }
        }
        found.sort_by_key(|c| std::cmp::Reverse(c.lines.last().map(|l| l.time)));
        Ok(found)
    }

    /// The chats that have a stored picture.
    pub fn chats_with_pictures(&self, app: Option<&str>) -> Result<Vec<String>> {
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT DISTINCT c.id FROM talks c JOIN messages m ON m.chat_id = c.id
             WHERE NOT c.never AND m.picture IS NOT NULL AND (?1 IS NULL OR c.app = ?1)",
        )?;
        let rows = query.query_map([app], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every chat with its title, newest first.
    pub fn chat_titles(&self) -> Result<Vec<(String, String)>> {
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT c.id, c.title FROM talks c JOIN messages m ON m.chat_id = c.id WHERE NOT c.never
             AND c.app NOT IN ('Gmail', 'Outlook') GROUP BY c.id ORDER BY max(m.time) DESC",
        )?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A new version of the index starts empty, but the messages are still here.
    pub fn restore_chats(&self) -> Result<()> {
        let lost: Vec<String> = {
            let db = self.read();
            let mut query = db.prepare(
                "SELECT id FROM talks c WHERE NOT EXISTS (SELECT 1 FROM files WHERE path = ?1 || c.id)
                 AND EXISTS (SELECT 1 FROM messages WHERE chat_id = c.id)",
            )?;
            query.query_map([PREFIX], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        lost.iter().try_for_each(|chat| self.index_chat(chat))
    }

    /// Makes the stored messages of a chat searchable.
    pub(crate) fn index_chat(&self, chat: &str) -> Result<()> {
        let (name, lines) = {
            let db = self.read();
            let name: String =
                db.query_row("SELECT title || ' on ' || app FROM talks WHERE id = ?1", [chat], |r| r.get(0))?;
            let mut query =
                db.prepare_cached("SELECT time, sender, text FROM messages WHERE chat_id = ?1 ORDER BY time, id")?;
            let rows = query.query_map([chat], |r| Ok(Line { time: r.get(0)?, sender: r.get(1)?, text: r.get(2)? }))?;
            (name, rows.collect::<rusqlite::Result<Vec<_>>>()?)
        };
        let Some(last) = lines.last() else { return Ok(()) };
        self.save_file(&format!("{PREFIX}{chat}"), &name, last.time, lines.len() as i64, &Ok(conversations(&lines)))
    }

    /// Chats of the last two weeks where someone else wrote last, newest first.
    /// Nobody expects an answer from someone who only reads along in a group, so those groups are left out.
    pub fn waiting_chats(&self, most: usize) -> Result<Vec<Waiting>> {
        const WEEKS: i64 = 14 * 24 * 60 * 60 * 1000;
        let since = chrono::Utc::now().timestamp_millis() - WEEKS;
        let chats: Vec<(String, String)> = {
            let db = self.read();
            let mut query = db.prepare_cached(
                "SELECT c.id, c.title FROM talks c JOIN files f ON f.path = ?1 || c.id
                 WHERE f.modified > ?2 AND NOT c.quiet AND (c.direct OR EXISTS
                     (SELECT 1 FROM messages m WHERE m.chat_id = c.id AND m.sender = 'Me' AND m.time > ?2))
                 ORDER BY f.modified DESC",
            )?;
            let rows = query.query_map(params![PREFIX, since], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut waiting = Vec::new();
        for (id, title) in chats {
            let lines = self.since_answer(&id)?;
            if !lines.is_empty() {
                waiting.push(Waiting { title, lines });
            }
            if waiting.len() >= most {
                break;
            }
        }
        Ok(waiting)
    }

    /// Chats with their title, newest first.
    fn message_chats(&self) -> Result<Vec<(String, String)>> {
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT c.id, c.title FROM talks c JOIN files f ON f.path = ?1 || c.id ORDER BY f.modified DESC",
        )?;
        let rows = query.query_map([PREFIX], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The last few messages, oldest first, that came in after the user's own last one.
    fn since_answer(&self, chat: &str) -> Result<Vec<Unanswered>> {
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT time, sender, text FROM (
                 SELECT time, id, sender, text FROM messages WHERE chat_id = ?1 AND time >
                     (SELECT coalesce(max(time), 0) FROM messages WHERE chat_id = ?1 AND sender = 'Me')
                 ORDER BY time DESC, id DESC LIMIT 6
             ) ORDER BY time, id",
        )?;
        let rows = query.query_map([chat], |r| Ok(Unanswered { time: r.get(0)?, sender: r.get(1)?, text: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn last_passages(&self, chat: &str, count: usize) -> Result<Vec<i64>> {
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT id FROM chunks WHERE file_id = (SELECT id FROM files WHERE path = ?1) ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = query.query_map(params![format!("{PREFIX}{chat}"), count as i64], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::Key;
    use std::path::Path;

    #[test]
    fn a_long_silence_starts_a_new_conversation() {
        // Noon, so no midnight comes in between
        let noon = today_at(12);
        let line = |time: i64, text: &str| Line { time: noon + time, sender: "Me".into(), text: text.into() };
        let long = "x".repeat(800);
        let pieces = conversations(&[
            line(0, "a"),
            line(1000, "b"),
            line(PAUSE + 2000, "c"),
            line(PAUSE + 3000, &long),
            line(PAUSE + 4000, &long),
        ]);
        let texts: Vec<usize> = pieces.iter().map(|p| p.text.lines().count()).collect();
        assert_eq!(texts, [2, 2, 1]);
        assert!(pieces[0].text.starts_with("12:00 Me: a"));
        // The day stands over the piece
        let late = |time: i64, text: &str| Line { time: today_at(0) + time, sender: "Me".into(), text: text.into() };
        assert_eq!(conversations(&[late(-60_000, "gn"), late(60_000, "still up?")]).len(), 2);
    }

    fn today_at(hour: u32) -> i64 {
        Local::now().date_naive().and_hms_opt(hour, 0, 0).unwrap().and_local_timezone(Local).unwrap().timestamp_millis()
    }

    fn talk(title: &str) -> Talk {
        Talk { title: title.into(), app: "WhatsApp".into(), direct: true, ..Default::default() }
    }

    fn said(time: i64, sender: &str, text: &str) -> Message {
        Message { time, sender: sender.into(), text: text.into(), ..Default::default() }
    }

    #[test]
    fn the_same_messages_are_only_kept_once() {
        let db = Db::open(Path::new(":memory:"), &Key::for_tests()).unwrap();
        let now = chrono::Utc::now().timestamp_millis() / 60_000 * 60_000;
        let first = [said(now, "Raghunath K", "ok"), said(now + 1, "Raghunath K", "ok"), said(now + 2, ME, "sure")];
        assert_eq!(db.keep(&talk("Raghunath K"), &first).unwrap(), 3);
        assert_eq!(db.keep(&talk("Raghunath K"), &first).unwrap(), 0);
        // Another place knows the seconds
        assert_eq!(db.keep(&talk("Raghunath K"), &[said(now + 31_000, "Raghunath", "ok")]).unwrap(), 0);
        let more = [said(now + 2, ME, "sure"), said(now + 60_000, "Raghunath K", "ok")];
        assert_eq!(db.keep(&talk("Raghunath K"), &more).unwrap(), 1);
        assert_eq!(db.known_chats().unwrap()[0].messages, 4);
        // The list shows the start of a long one, and the whole of it comes later
        let long = "the meeting moved to Friday at nine, please bring\nthe ledger and the keys";
        let start = "the meeting moved to Friday at nine, please…";
        assert_eq!(db.keep(&talk("Raghunath K"), &[said(now + 120_000, "Raghunath K", start)]).unwrap(), 1);
        for _ in 0..2 {
            db.keep(&talk("Raghunath K"), &[said(now + 120_000, "Raghunath K", long)]).unwrap();
        }
        assert_eq!(db.known_chats().unwrap()[0].messages, 5);
        assert!(db.recent_chats(None, 1).unwrap()[0].lines.iter().any(|l| l.text == long));
        db.set_seen(&talk("Raghunath K"), now).unwrap();
        assert_eq!(db.seen(&talk("Raghunath K")).unwrap(), now);
    }

    #[test]
    fn people_and_chats_with_the_same_name_stay_apart() {
        let db = Db::open(Path::new(":memory:"), &Key::for_tests()).unwrap();
        let now = chrono::Utc::now().timestamp_millis() / 60_000 * 60_000 - 3_600_000;
        // The first of them was read before its id was known
        db.keep(&talk("Rahul"), &[said(now, "Rahul", "old one")]).unwrap();
        let with_id = |id: &str| Talk { id: id.into(), ..talk("Rahul") };
        db.keep(&with_id("D1"), &[said(now + 60_000, "Rahul", "from the first")]).unwrap();
        db.keep(&with_id("D2"), &[said(now + 120_000, "Rahul", "from the second")]).unwrap();
        let counts: Vec<i64> = db.known_chats().unwrap().iter().map(|c| c.messages).collect();
        assert_eq!(counts, [1, 2]);

        // No ids at all, but something else was said at the same time
        let one = [said(now, "Dev", "a"), said(now + 60_000, "Dev", "b"), said(now + 120_000, ME, "c")];
        let two = [said(now, "Dev", "x"), said(now + 60_000, "Dev", "y"), said(now + 120_000, ME, "z")];
        for _ in 0..2 {
            for messages in [&one, &two] {
                let mut dev = talk("Dev");
                assert!(db.tell_apart(&mut dev, messages, 1).unwrap());
                db.keep(&dev, messages).unwrap();
            }
        }
        assert_eq!(db.known_chats().unwrap().iter().filter(|c| c.title == "Dev" && c.messages == 3).count(), 2);
        // Nothing says which one it is
        assert!(!db.tell_apart(&mut talk("Dev"), &[said(now + 900_000, "Dev", "new")], 2).unwrap());
    }

    #[test]
    fn a_wrong_name_is_put_right() {
        let db = Db::open(Path::new(":memory:"), &Key::for_tests()).unwrap();
        let now = chrono::Utc::now().timestamp_millis() / 60_000 * 60_000;
        let who = || db.recent_chats(None, 1).unwrap()[0].lines.iter().map(|l| l.who.clone()).collect::<Vec<_>>();
        let group = Talk { direct: false, ..talk("Badminton") };
        let kiran = Message { person: "910000000001".into(), ..said(now, "Kiran", "is the court free") };
        db.keep(&group, &[said(now, SOMEONE, "is the court free")]).unwrap();
        db.keep(&group, std::slice::from_ref(&kiran)).unwrap();
        assert_eq!(who(), ["Kiran"]);
        db.keep(&group, &[said(now, SOMEONE, "is the court free")]).unwrap();
        assert_eq!(who(), ["Kiran"]);
        // Two people say the same in one minute, and only one of them can be seen the second time
        let ok = [said(now + 2, "Dev", "ok"), said(now + 3, "Tara", "ok")];
        db.keep(&group, &ok).unwrap();
        for one in &ok {
            db.keep(&group, std::slice::from_ref(one)).unwrap();
        }
        assert_eq!(who(), ["Kiran", "Dev", "Tara"]);
        // A new name, still the same person
        db.keep(&group, &[Message { time: now + 60_000, text: "ok".into(), sender: "Kiran R".into(), ..kiran }]).unwrap();
        assert_eq!(who(), ["Kiran R", "Dev", "Tara", "Kiran R"]);
    }

    #[test]
    fn a_photo_goes_with_its_chat() {
        let db = Db::open(Path::new(":memory:"), &Key::for_tests()).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        let photo = Message { photo: Some(Area::default()), ..said(now, "Tara", "(photo)") };
        let kept = db.keep_all(&talk("Tara"), std::slice::from_ref(&photo)).unwrap();
        let (_, name) = &kept.without_photo[0];
        db.keep_photo(&kept.chat, name, b"a photo").unwrap();
        assert!(db.keep_all(&talk("Tara"), std::slice::from_ref(&photo)).unwrap().without_photo.is_empty());
        let place = db.recent_chats(None, 1).unwrap()[0].lines[0].pictures[0].clone();
        assert!(db.is_picture(&place).unwrap() && db.picture_at(&place).unwrap() == b"a photo");
        db.forget_chat(&kept.chat, true).unwrap();
        assert!(!db.is_picture(&place).unwrap() && db.picture_at(&place).is_err());
    }

    #[test]
    fn chats_of_older_versions_are_taken_over() {
        let db = Db::open(Path::new(":memory:"), &Key::for_tests()).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        db.lock()
            .execute_batch(&format!(
                "CREATE TABLE beeper_chats (id TEXT PRIMARY KEY, title TEXT, network TEXT, activity TEXT, direct INTEGER, quiet INTEGER);
                 CREATE TABLE beeper_messages (chat_id TEXT, id TEXT, time INTEGER, sender TEXT, text TEXT);
                 INSERT INTO beeper_chats VALUES ('!a:x', 'Tara', 'WhatsApp', '', 1, 0), ('!b:x', 'Tara', 'WhatsApp', '', 1, 0),
                     ('!c:x', 'Help', 'Beeper', '', 1, 0);
                 INSERT INTO beeper_messages VALUES ('!a:x', '1', {now}, 'Tara', 'walrus'), ('!b:x', '1', {now}, 'Me', 'zebra'),
                     ('!c:x', '1', {now}, 'Help', 'welcome');
                 INSERT INTO files (path, name, modified, size) VALUES ('beeper:!a:x', 'Tara on WhatsApp', {now}, 1),
                     ('beeper:!c:x', 'Help on Beeper', {now}, 1);"
            ))
            .unwrap();
        take_over(&db.lock()).unwrap();
        take_over(&db.lock()).unwrap();
        db.restore_chats().unwrap();
        let known = db.known_chats().unwrap();
        assert_eq!((known.len(), db.networks().unwrap()), (2, vec!["WhatsApp".to_string()]));
        assert_eq!(db.message_chats().unwrap().len(), 2);
        assert_eq!(db.keep(&talk("Tara"), &[said(now, "Tara", "walrus")]).unwrap(), 0);
    }

    #[test]
    fn a_link_with_and_without_its_preview_is_one_message() {
        let db = Db::open(Path::new(":memory:"), &Key::for_tests()).unwrap();
        let now = chrono::Utc::now().timestamp() * 1000 + 7;
        let (bare, whole) = ("https://a.example/reel/1", "A reel about cats\nwww.a.example\nhttps://a.example/reel/1");
        assert_eq!(db.keep(&talk("Tara"), &[said(now, "Tara", bare)]).unwrap(), 1);
        db.keep(&talk("Tara"), &[said(now, "Tara", whole)]).unwrap();
        assert_eq!(db.keep(&talk("Tara"), &[said(now, "Tara", bare)]).unwrap(), 0);
        let texts = |db: &Db| -> Vec<String> {
            let id = &db.known_chats().unwrap()[0].id;
            db.one_chat(id, 0, i64::MAX, 9).unwrap().unwrap().lines.into_iter().map(|l| l.text).collect()
        };
        assert_eq!(texts(&db), [whole]);
        // Emojis with and without spaces, and two that are really two
        db.keep(&talk("Tara"), &[said(now, "Tara", "What a start to the week! \u{1f525} \u{1f680} go")]).unwrap();
        assert_eq!(db.keep(&talk("Tara"), &[said(now, "Tara", "What a start to the week! \u{1f525}\u{1f680} go")]).unwrap(), 0);
        db.keep(&talk("Tara"), &[said(now, "Tara", "ok"), said(now, "Tara", "ok")]).unwrap();
        // The same from the file of the app, which gives them names, and then from the window again
        let named = |id: &str, text: &str| Message { id: id.into(), ..said(now, "Tara", text) };
        db.keep(&talk("Tara"), &[named("71", bare), named("72", "ok"), named("73", "ok")]).unwrap();
        assert_eq!((texts(&db).len(), texts(&db).contains(&bare.to_string())), (4, true));
        assert_eq!(db.keep(&talk("Tara"), &[said(now, "Tara", whole), said(now, "Tara", "ok")]).unwrap(), 0);
        // What an older version left behind
        let chat = db.known_chats().unwrap()[0].id.clone();
        let sql = "INSERT INTO messages (chat_id, id, time, sender, text) VALUES (?1, ?2, ?3, 'Tara', ?4)";
        db.lock().execute(sql, params![chat, format!("{}-old-0", now / 60_000), now, whole]).unwrap();
        db.lock().execute(sql, params![chat, "9", now, bare]).unwrap();
        assert_eq!(texts(&db).len(), 6);
        assert_eq!((db.drop_doubles().unwrap(), texts(&db).len()), (2, 4));
        assert_eq!(db.drop_doubles().unwrap(), 0);
    }

    #[test]
    fn slack_messages_in_several_chats_are_dropped_from_all() {
        let db = Db::open(Path::new(":memory:"), &Key::for_tests()).unwrap();
        let slack = |title: &str| Talk { app: "Slack".into(), ..talk(title) };
        let at = 1_790_000_000_123;
        let stray = said(at, "Tara", "the walrus is late");
        for title in ["Tara", "Kiran", "design"] {
            let own = said(at + 5_000, title, &format!("only in {title}"));
            db.keep(&slack(title), &[stray.clone(), own]).unwrap();
            db.set_seen(&slack(title), at + 5_000).unwrap();
        }
        // The same words in two chats of WhatsApp were really sent twice, and one Slack chat is fine
        db.keep(&talk("Dev"), &[stray.clone()]).unwrap();
        db.keep(&talk("Sana"), &[stray]).unwrap();
        db.keep(&slack("Meera"), &[said(at, "Meera", "all good")]).unwrap();
        db.set_seen(&slack("Meera"), at).unwrap();
        assert_eq!((db.drop_strays().unwrap(), db.drop_strays().unwrap()), (3, 0));
        let count = |app: &str| -> usize {
            db.known_chats().unwrap().iter().filter(|k| k.app == app).map(|k| k.messages as usize).sum()
        };
        assert_eq!((count("Slack"), count("WhatsApp")), (4, 2));
        assert_eq!((db.seen(&slack("Kiran")).unwrap(), db.seen(&slack("Meera")).unwrap()), (0, at));
        // The window only opens after this, so it has to be quick with thousands of messages too
        db.save_setting("no strays", "").unwrap();
        for chat in 0..40 {
            let many: Vec<Message> =
                (0..500).map(|i| said(at + chat * 7_000_000 + i * 1_001, "Dev", &format!("number {i}"))).collect();
            db.keep(&slack(&format!("team {chat}")), &many).unwrap();
        }
        let start = std::time::Instant::now();
        assert_eq!(db.drop_strays().unwrap(), 0);
        assert!(start.elapsed() < std::time::Duration::from_secs(2), "{:?}", start.elapsed());
    }

    #[test]
    fn a_chat_can_be_forgotten_for_good() {
        let db = Db::open(Path::new(":memory:"), &Key::for_tests()).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        db.keep(&talk("Tara"), &[said(now, "Tara", "the walrus is late")]).unwrap();
        db.keep(&talk("Tarak"), &[said(now, "Tarak", "the zebra is early")]).unwrap();
        let id = db.known_chats().unwrap().into_iter().find(|c| c.title == "Tara").unwrap().id;
        db.forget_chat(&id, true).unwrap();
        assert!(db.by_words("\"walrus\"", 5).unwrap().is_empty());
        assert_eq!(db.by_words("\"zebra\"", 5).unwrap().len(), 1);
        assert_eq!(db.keep(&talk("Tara"), &[said(now, "Tara", "the walrus is late")]).unwrap(), 0);
        assert!(db.is_never("WhatsApp", "Tara").unwrap());
        db.forget_app("WhatsApp").unwrap();
        assert!(db.is_never("WhatsApp", "Tara").unwrap() && db.networks().unwrap().is_empty());
        db.allow_chat(&id).unwrap();
        assert_eq!(db.keep(&talk("Tara"), &[said(now, "Tara", "the walrus is late")]).unwrap(), 1);
        db.never_read("WhatsApp", "Bank").unwrap();
        assert_eq!(db.keep(&talk("Bank"), &[said(now, "Bank", "code 1234")]).unwrap(), 0);
    }
}
