//! Keeps the messages that were read from the chat apps on this computer, and finds them again.
//! Nothing in the whole app can send, change or delete a message in one of those apps.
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
    /// `ME` for the user
    pub sender: String,
    pub text: String,
    /// Where its picture is on this computer
    pub picture: Option<String>,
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
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Waiting {
    pub id: String,
    pub title: String,
    pub network: String,
    /// What they wrote since the user's last message, oldest first
    pub lines: Vec<String>,
    pub time: i64,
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

fn short_hash(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().take(9).map(|b| format!("{b:02x}")).collect()
}

/// A stored message while new ones are compared with it.
struct Same {
    id: String,
    minute: i64,
    text: String,
    length: usize,
    taken: bool,
}

fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The same words, or one is how the other starts.
fn is_same(a: &str, b: &str) -> bool {
    let start = |long: &str, short: &str| {
        let short = short.trim_end_matches(['\u{2026}', '.', ' ']);
        short.chars().count() > 20 && long.starts_with(short)
    };
    a == b || start(a, b) || start(b, a)
}

/// The name a chat is stored under.
fn key_of(talk: &Talk) -> String {
    let name = if talk.id.is_empty() { &talk.title } else { &talk.id };
    format!("{}/{}", talk.app, short_hash(name))
}

/// Splits a chat into conversations. The same messages always give the same pieces, so old ones keep their embedding.
fn conversations(lines: &[Line]) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    let mut before: Option<i64> = None;
    for line in lines {
        let entry = format!("{}: {}", line.sender, line.text);
        let fits = sections.last().is_some_and(|s| s.text.len() + entry.len() < PASSAGE);
        if fits && before.is_some_and(|time| line.time - time < PAUSE) {
            let last = sections.last_mut().expect("it fits into one");
            last.text.push('\n');
            last.text.push_str(&entry);
        } else {
            let label = DateTime::from_timestamp_millis(line.time)
                .map(|t| t.with_timezone(&Local).format("%-d %B %Y, %H:%M").to_string());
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
        let lines: Vec<&str> = person.lines.iter().map(|l| cut(l, 300)).collect();
        list.push_str(&format!("- In the chat \"{}\"\n  {}\n", person.title, lines.join("\n  ")));
    }
    Ok((!list.is_empty()).then_some(list))
}

/// What the person the user names wrote since the user last answered them.
pub fn unanswered(db: &Db, message: &str) -> Result<Option<String>> {
    let Some(chat) = named(&db.message_chats()?, message) else { return Ok(None) };
    let lines = db.since_answer(&chat)?;
    Ok((!lines.is_empty()).then(|| lines.join("\n")))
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
#[derive(Debug, Default)]
pub struct Recent {
    pub title: String,
    pub network: String,
    /// With one person, not a group
    pub direct: bool,
    pub lines: Vec<Said>,
    /// Where the picture of the person or group is
    pub face: Option<String>,
}

#[derive(Debug, Default)]
pub struct Said {
    pub who: String,
    pub text: String,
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
        let Some(id) = self.chat_for(talk)? else { return Ok(0) };
        let new = {
            let mut db = self.lock();
            let change = db.transaction()?;
            let mut new = 0;
            // Without a name of its own a message is known by its minute and its words
            let unnamed = messages.iter().filter(|m| m.id.is_empty() && m.time > 0).map(|m| m.time);
            let (first, last) = unnamed.fold((i64::MAX, 0), |(first, last), t| (first.min(t), last.max(t)));
            let mut known: Vec<Same> = Vec::new();
            if last > 0 {
                let mut query = change.prepare_cached(
                    "SELECT id, time, text FROM messages WHERE chat_id = ?1 AND time BETWEEN ?2 - 60000 AND ?3 + 60000
                     ORDER BY time, id",
                )?;
                let rows = query.query_map(params![id, first, last], |r| {
                    let (id, time, text): (String, i64, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
                    Ok(Same {
                        id,
                        minute: time.div_euclid(60_000),
                        length: text.len(),
                        text: plain(&text),
                        taken: false,
                    })
                })?;
                known = rows.collect::<rusqlite::Result<_>>()?;
            }
            for message in messages {
                let text = cut(message.text.trim(), LONGEST);
                let minute = message.time.div_euclid(60_000);
                if text.is_empty() || message.time <= 0 {
                    continue;
                }
                let sender = Some(message.sender.trim()).filter(|s| !s.is_empty()).unwrap_or("Someone");
                if !message.id.is_empty() {
                    new += change.execute(
                        "INSERT INTO messages (chat_id, id, time, sender, text, picture) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                         ON CONFLICT (chat_id, id) DO UPDATE SET sender = ?4, text = ?5, picture = ?6 WHERE text <> ?5",
                        params![id, message.id, message.time, sender, text, message.picture],
                    )?;
                    continue;
                }
                let words = plain(text);
                let same = known.iter_mut().find(|k| !k.taken && k.minute == minute && is_same(&k.text, &words));
                if let Some(same) = same {
                    same.taken = true;
                    // A list only shows how a long message starts
                    if text.len() > same.length + 3 {
                        new += change.execute(
                            "UPDATE messages SET text = ?3, sender = ?4 WHERE chat_id = ?1 AND id = ?2",
                            params![id, same.id, text, sender],
                        )?;
                    }
                    continue;
                }
                let count = known.iter().filter(|k| k.minute == minute && k.text == words).count();
                let name = format!("{minute}-{}-{count}", short_hash(&words));
                new += change.execute(
                    "INSERT OR IGNORE INTO messages (chat_id, id, time, sender, text, picture) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, name, message.time, sender, text, message.picture],
                )?;
                known.push(Same { id: name, minute, length: text.len(), text: words, taken: true });
            }
            change.commit()?;
            new
        };
        if new > 0 {
            self.index_chat(&id)?;
        }
        Ok(new)
    }

    /// Where this chat is kept. Nothing if the user does not want it to be read.
    fn chat_for(&self, talk: &Talk) -> Result<Option<String>> {
        let db = self.lock();
        let own = key_of(talk);
        // A chat can be known by its title only, from a place that did not show more
        let known: Option<(String, bool)> = db
            .query_row(
                "SELECT id, never FROM talks WHERE id = ?1 OR (app = ?2 AND title = ?3 AND (?4 OR id = ?5))
                 ORDER BY never DESC, id = ?1 DESC LIMIT 1",
                params![
                    own,
                    talk.app,
                    talk.title,
                    talk.id.is_empty(),
                    key_of(&Talk { id: String::new(), ..talk.clone() })
                ],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let id = match known {
            Some((_, true)) => return Ok(None),
            Some((id, false)) => id,
            None => own,
        };
        db.execute(
            "INSERT INTO talks (id, title, app, direct, quiet, face) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (id) DO UPDATE SET title = ?2, direct = ?4, quiet = ?5, face = coalesce(?6, face)",
            params![id, talk.title, talk.app, talk.direct, talk.quiet, talk.face],
        )?;
        Ok(Some(id))
    }

    /// Up to when the chat was read without a gap. Zero if it never was.
    pub fn seen(&self, talk: &Talk) -> Result<i64> {
        let Some(id) = self.chat_for(talk)? else { return Ok(0) };
        Ok(self.lock().query_row("SELECT seen FROM talks WHERE id = ?1", [id], |r| r.get(0))?)
    }

    pub fn set_seen(&self, talk: &Talk, time: i64) -> Result<()> {
        if let Some(id) = self.chat_for(talk)? {
            self.lock().execute("UPDATE talks SET seen = max(seen, ?2) WHERE id = ?1", params![id, time])?;
        }
        Ok(())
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
        let db = self.lock();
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
        db.execute("DELETE FROM talks WHERE app = ?1 AND NOT never", [app])?;
        Ok(())
    }

    /// Removes what the search and the memory know about a chat, or about all that start like this.
    fn forget_from(&self, start: &str, whole: bool) -> Result<()> {
        let is_it = |path: &str| if whole { path == start } else { path.starts_with(start) };
        self.forget(|path| !is_it(path))?;
        let ids: Vec<i64> = {
            let db = self.lock();
            let mut query = db.prepare("SELECT id, path FROM files WHERE substr(path, 1, length(?1)) = ?1")?;
            let rows = query.query_map([start], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?;
            let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            rows.into_iter().filter(|(_, path)| is_it(path)).map(|(id, _)| id).collect()
        };
        ids.into_iter().try_for_each(|id| self.remove_file(id))
    }

    pub fn app_counts(&self) -> Result<Vec<AppCount>> {
        let db = self.lock();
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
        Ok(self.lock().query_row(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE picture = ?1) OR EXISTS (SELECT 1 FROM talks WHERE face = ?1)",
            [place],
            |r| r.get(0),
        )?)
    }

    /// The chats with the newest messages, of one app if it is named. Muted ones are left out.
    pub fn recent_chats(&self, network: Option<&str>, most: usize) -> Result<Vec<Recent>> {
        const DAYS: i64 = 3 * 24 * 60 * 60 * 1000;
        let db = self.lock();
        let mut query = db.prepare_cached(
            "SELECT c.id, c.title, c.app, c.direct, c.face, max(m.time) AS newest FROM talks c JOIN messages m ON m.chat_id = c.id
             WHERE NOT c.quiet AND (?1 IS NULL OR c.app = ?1)
             GROUP BY c.id HAVING newest > ?2 ORDER BY newest DESC LIMIT ?3",
        )?;
        let since = chrono::Utc::now().timestamp_millis() - DAYS;
        let rows = query.query_map(params![network, since, most as i64], |r| {
            let chat =
                Recent { title: r.get(1)?, network: r.get(2)?, direct: r.get(3)?, face: r.get(4)?, lines: vec![] };
            Ok((r.get::<_, String>(0)?, chat))
        })?;
        let chats = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut last = db.prepare_cached(
            "SELECT time, sender, text, picture FROM (SELECT time, id, sender, text, picture FROM messages
             WHERE chat_id = ?1 AND time > ?2 ORDER BY time DESC, id DESC LIMIT 12) ORDER BY time, id",
        )?;
        let mut recent = Vec::new();
        for (id, mut chat) in chats {
            let rows = last.query_map(params![id, since], |r| {
                let sender: String = r.get(1)?;
                let who = if sender == ME { "You".into() } else { sender };
                let picture: Option<String> = r.get(3)?;
                Ok(Said { time: r.get(0)?, who, text: r.get(2)?, pictures: picture.into_iter().collect() })
            })?;
            chat.lines = rows.collect::<rusqlite::Result<_>>()?;
            recent.push(chat);
        }
        Ok(recent)
    }

    /// A new version of the index starts empty, but the messages are still here.
    pub fn restore_chats(&self) -> Result<()> {
        let lost: Vec<String> = {
            let db = self.lock();
            let mut query = db.prepare(
                "SELECT id FROM talks c WHERE NOT EXISTS (SELECT 1 FROM files WHERE path = ?1 || c.id)
                 AND EXISTS (SELECT 1 FROM messages WHERE chat_id = c.id)",
            )?;
            query.query_map([PREFIX], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        lost.iter().try_for_each(|chat| self.index_chat(chat))
    }

    /// Makes the stored messages of a chat searchable.
    fn index_chat(&self, chat: &str) -> Result<()> {
        let (name, lines) = {
            let db = self.lock();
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
        let chats: Vec<(String, String, String, i64)> = {
            let db = self.lock();
            let mut query = db.prepare_cached(
                "SELECT c.id, c.title, c.app, f.modified FROM talks c JOIN files f ON f.path = ?1 || c.id
                 WHERE f.modified > ?2 AND NOT c.quiet AND (c.direct OR EXISTS
                     (SELECT 1 FROM messages m WHERE m.chat_id = c.id AND m.sender = 'Me' AND m.time > ?2))
                 ORDER BY f.modified DESC",
            )?;
            let rows = query.query_map(params![PREFIX, since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut waiting = Vec::new();
        for (id, title, network, time) in chats {
            let lines = self.since_answer(&id)?;
            if !lines.is_empty() {
                waiting.push(Waiting { id, title, network, lines, time });
            }
            if waiting.len() >= most {
                break;
            }
        }
        Ok(waiting)
    }

    /// Chats with their title, newest first.
    fn message_chats(&self) -> Result<Vec<(String, String)>> {
        let db = self.lock();
        let mut query = db.prepare_cached(
            "SELECT c.id, c.title FROM talks c JOIN files f ON f.path = ?1 || c.id ORDER BY f.modified DESC",
        )?;
        let rows = query.query_map([PREFIX], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The last few messages, oldest first, that came in after the user's own last one.
    fn since_answer(&self, chat: &str) -> Result<Vec<String>> {
        let db = self.lock();
        let mut query = db.prepare_cached(
            "SELECT sender || ': ' || text FROM (
                 SELECT time, id, sender, text FROM messages WHERE chat_id = ?1 AND time >
                     (SELECT coalesce(max(time), 0) FROM messages WHERE chat_id = ?1 AND sender = 'Me')
                 ORDER BY time DESC, id DESC LIMIT 6
             ) ORDER BY time, id",
        )?;
        let rows = query.query_map([chat], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn last_passages(&self, chat: &str, count: usize) -> Result<Vec<i64>> {
        let db = self.lock();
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
        let line = |time, text: &str| Line { time, sender: "Me".into(), text: text.into() };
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
