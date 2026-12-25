//! Reads the user's chats from Beeper, which joins WhatsApp, Discord, Instagram and others on this computer.
//! It only ever asks Beeper for messages. There is no code here that could send, change or delete one.
use crate::chat::cut;
use crate::core::Core;
use crate::db::Db;
use crate::extract::Section;
use crate::search::words;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local};
use reqwest::{StatusCode, Url};
use rusqlite::params;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::Notify;

/// Chats are stored next to the files. Their path starts with this, which no real path does.
pub const PREFIX: &str = "beeper:";

/// The chats that were used last. More would keep a laptop busy for hours.
const CHATS: usize = 100;
/// How far back the first read of a chat goes
const MESSAGES: usize = 500;
const PASSAGE: usize = 900;
/// A longer silence starts a new conversation
const PAUSE: i64 = 4 * 60 * 60 * 1000;
const EVERY: Duration = Duration::from_secs(120);

pub struct Beeper {
    http: reqwest::Client,
    connected: AtomicBool,
    syncing: AtomicBool,
    error: Mutex<Option<String>>,
    wake: Notify,
    /// Held while messages are read, so disconnecting can wait for the end
    busy: tokio::sync::Mutex<()>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Connection {
    connected: bool,
    syncing: bool,
    networks: Vec<String>,
    chats: i64,
    messages: i64,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Account {
    #[serde(default)]
    network: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page<T> {
    items: Vec<T>,
    #[serde(default)]
    has_more: bool,
    #[serde(default)]
    oldest_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Chat {
    id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    network: Option<String>,
    #[serde(default)]
    last_activity: Option<String>,
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    is_muted: Option<bool>,
    #[serde(default)]
    is_archived: Option<bool>,
    #[serde(default, rename = "imgURL")]
    picture: Option<String>,
    #[serde(default)]
    participants: Option<Participants>,
}

#[derive(Deserialize)]
struct Participants {
    #[serde(default)]
    items: Vec<Person>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Person {
    #[serde(default)]
    is_self: Option<bool>,
    #[serde(default, rename = "imgURL")]
    picture: Option<String>,
}

/// Someone who wrote last and got no answer yet.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Waiting {
    pub title: String,
    pub network: String,
    /// What they wrote since the user's last message, oldest first
    pub lines: Vec<String>,
    pub time: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    id: String,
    timestamp: String,
    #[serde(default)]
    sender_name: Option<String>,
    #[serde(default)]
    is_sender: Option<bool>,
    #[serde(default)]
    is_deleted: Option<bool>,
    #[serde(default)]
    is_hidden: Option<bool>,
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    attachments: Option<Vec<Attachment>>,
    #[serde(default)]
    links: Option<Vec<Link>>,
}

#[derive(Deserialize)]
struct Link {
    #[serde(default)]
    img: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attachment {
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    file_name: Option<String>,
    #[serde(default)]
    is_voice_note: Option<bool>,
    #[serde(default)]
    transcription: Option<Transcription>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default, rename = "srcURL")]
    source: Option<String>,
    #[serde(default)]
    poster_img: Option<String>,
    #[serde(default)]
    is_sticker: Option<bool>,
}

#[derive(Deserialize)]
struct Transcription {
    transcription: String,
}

/// A message the way it is stored.
struct Line {
    time: i64,
    sender: String,
    text: String,
}

impl Beeper {
    pub fn new() -> Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(30)).build()?,
            connected: AtomicBool::new(false),
            syncing: AtomicBool::new(false),
            error: Mutex::default(),
            wake: Notify::new(),
            busy: tokio::sync::Mutex::new(()),
        })
    }

    pub fn state(&self, db: &Db) -> Result<Connection> {
        let (networks, chats, messages) = db.message_counts()?;
        Ok(Connection {
            connected: self.connected.load(Ordering::SeqCst),
            syncing: self.syncing.load(Ordering::SeqCst),
            networks,
            chats,
            messages,
            error: self.error.lock().unwrap().clone(),
        })
    }

    async fn get<T: DeserializeOwned>(&self, token: &str, path: &[&str], query: &[(&str, &str)]) -> Result<T> {
        self.fetch(token, path, query).await?.json().await.context("Beeper sent something unexpected")
    }

    async fn fetch(&self, token: &str, path: &[&str], query: &[(&str, &str)]) -> Result<reqwest::Response> {
        let mut url = Url::parse(&address())?;
        url.path_segments_mut().ok().context("Bad address")?.extend(path);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let answer = match self.http.get(url).bearer_auth(token).send().await {
            Ok(answer) => answer,
            Err(error) if error.is_connect() => bail!("Beeper is not open, or its API is turned off in its settings"),
            Err(error) => return Err(error.without_url().into()),
        };
        match answer.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => bail!("Beeper did not accept the token"),
            status if !status.is_success() => bail!("Beeper answered with an error ({status})"),
            _ => Ok(answer),
        }
    }
}

fn address() -> String {
    // Lets tests bring their own Beeper
    let test = if cfg!(debug_assertions) { std::env::var("LOCAL_SEARCH_BEEPER").ok() } else { None };
    test.unwrap_or_else(|| "http://localhost:23373".into())
}

/// The token can also send messages, so it is kept in the password store of the system instead of our database.
fn keeper(core: &Core) -> Result<keyring::Entry> {
    Ok(keyring::Entry::new("Local Search Beeper", &core.paths.data.to_string_lossy())?)
}

pub async fn connect(core: &Core, token: &str) -> Result<()> {
    let token = token.trim();
    if token.is_empty() {
        bail!("Paste the token from Beeper first");
    }
    let accounts: Vec<Account> = core.beeper.get(token, &["v1", "accounts"], &[]).await?;
    // Beeper's own network is always there
    if !accounts.iter().any(|a| a.network.as_deref().is_some_and(|n| n != "Beeper")) {
        bail!("Beeper has no chat apps yet. Add WhatsApp or Discord there first");
    }
    keeper(core)?.set_password(token).context("The token could not be stored safely")?;
    *core.beeper.error.lock().unwrap() = None;
    core.beeper.connected.store(true, Ordering::SeqCst);
    core.beeper.wake.notify_one();
    Ok(())
}

/// Forgets the token and everything that came from Beeper.
pub async fn disconnect(core: &Core) -> Result<()> {
    core.beeper.connected.store(false, Ordering::SeqCst);
    match keeper(core)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(error) => return Err(error).context("The token could not be deleted"),
    }
    let _busy = core.beeper.busy.lock().await;
    *core.beeper.error.lock().unwrap() = None;
    core.db.forget_messages()
}

/// Looks for new messages for as long as the app is open.
pub async fn sync_forever(core: &Core, changed: impl Fn()) {
    let beeper = &core.beeper;
    beeper.connected.store(keeper(core).is_ok_and(|k| k.get_password().is_ok()), Ordering::SeqCst);
    loop {
        if beeper.connected.load(Ordering::SeqCst) {
            beeper.syncing.store(true, Ordering::SeqCst);
            changed();
            let result = match keeper(core).and_then(|k| Ok(k.get_password()?)) {
                Ok(token) => sync(core, &token, &changed).await,
                Err(error) => Err(error.context("The token could not be read")),
            };
            if beeper.connected.load(Ordering::SeqCst) {
                *beeper.error.lock().unwrap() = result.err().map(|e| e.to_string());
            }
            beeper.syncing.store(false, Ordering::SeqCst);
            changed();
        }
        let _ = tokio::time::timeout(EVERY, beeper.wake.notified()).await;
    }
}

async fn sync(core: &Core, token: &str, changed: &impl Fn()) -> Result<()> {
    let _busy = core.beeper.busy.lock().await;
    read_new(core, token, || core.beeper.connected.load(Ordering::SeqCst), changed).await
}

/// Reads every chat with new messages, until `wanted` says no.
pub async fn read_new(core: &Core, token: &str, wanted: impl Fn() -> bool, changed: &impl Fn()) -> Result<()> {
    let limit = CHATS.to_string();
    let chats: Page<Chat> = core.beeper.get(token, &["v1", "chats"], &[("limit", &limit)]).await?;
    for chat in chats.items.into_iter().take(CHATS) {
        let activity = chat.last_activity.clone().unwrap_or_default();
        let known = core.db.chat_activity(&chat.id)?;
        let title = chat.title.as_deref().map(str::trim).filter(|t| !t.is_empty()).unwrap_or("Someone");
        let network = chat.network.as_deref().unwrap_or("Beeper");
        let quiet = chat.is_muted == Some(true) || chat.is_archived == Some(true);
        core.db.save_chat(&chat.id, title, network, chat.kind.as_deref() == Some("single"), quiet)?;
        if known.as_ref().is_some_and(|k| !k.is_empty() && *k == activity) {
            continue;
        }
        // Without it the first read never finished, so older messages may still be missing
        let finished = known.is_some_and(|k| !k.is_empty());
        let mut cursor: Option<String> = None;
        let mut read = 0;
        loop {
            core.wait_for_questions().await;
            if !wanted() {
                return Ok(());
            }
            let query: Vec<(&str, &str)> =
                cursor.iter().flat_map(|c| [("cursor", c.as_str()), ("direction", "before")]).collect();
            let page: Page<Message> = core.beeper.get(token, &["v1", "chats", &chat.id, "messages"], &query).await?;
            if !wanted() {
                return Ok(());
            }
            read += page.items.len();
            let new = core.db.save_messages(&chat.id, &page.items)?;
            let next = page.oldest_cursor.filter(|c| Some(c) != cursor.as_ref());
            if !page.has_more || page.items.is_empty() || next.is_none() || read >= MESSAGES || (finished && new == 0) {
                break;
            }
            cursor = next;
        }
        core.db.index_chat(&chat.id)?;
        core.db.finish_chat(&chat.id, &activity)?;
        core.nudge();
        changed();
    }
    Ok(())
}

/// What a message says, or nothing if there is nothing to remember about it.
fn text_of(message: &Message) -> Option<String> {
    let gone = message.is_deleted == Some(true) || message.is_hidden == Some(true);
    if gone || message.kind.as_deref() == Some("REACTION") {
        return None;
    }
    let mut parts = vec![plain(message.text.as_deref().unwrap_or_default())];
    for attachment in message.attachments.iter().flatten() {
        let name = attachment.file_name.as_deref().unwrap_or_default();
        parts.push(match (&attachment.transcription, attachment.kind.as_deref()) {
            (Some(spoken), _) => format!("(voice note) {}", spoken.transcription),
            _ if attachment.is_voice_note == Some(true) => "(voice note)".into(),
            (_, Some("img")) => "(photo)".into(),
            (_, Some("video")) => "(video)".into(),
            _ => format!("(file {name})"),
        });
    }
    let text = parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then(|| cut(&text, 1500).to_string())
}

/// Some networks send formatted text with tags in it.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        let tag = rest[start + 1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
        match rest[start..].find('>') {
            Some(length) if tag => {
                out.push_str(&rest[..start]);
                if rest[start..].starts_with("<br") || rest[start..].starts_with("</p") {
                    out.push('\n');
                }
                rest = &rest[start + length + 1..];
            }
            _ => {
                out.push_str(&rest[..=start]);
                rest = &rest[start + 1..];
            }
        }
    }
    out.push_str(rest);
    // The last one must come last, or "&amp;lt;" would turn into a tag
    for (code, letter) in
        [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&nbsp;", " "), ("&amp;", "&")]
    {
        out = out.replace(code, letter);
    }
    out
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
    id: String,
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
    id: String,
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

/// Beeper keeps it on this computer or knows how to get it. Other addresses would tell a website that the user looked.
fn is_beepers(address: &&str) -> bool {
    ["mxc://", "localmxc://", "file://"].iter().any(|start| address.starts_with(start))
}

fn pictures_of(message: &Message) -> Vec<String> {
    let attached = message.attachments.iter().flatten().filter(|a| a.is_sticker != Some(true)).filter_map(|a| {
        let places = match a.kind.as_deref() {
            Some("img") => [a.source.as_deref(), a.id.as_deref()],
            Some("video") => [a.poster_img.as_deref(), None],
            _ => return None,
        };
        places.into_iter().flatten().find(is_beepers)
    });
    let linked = message.links.iter().flatten().filter_map(|l| l.img.as_deref()).filter(is_beepers);
    attached.chain(linked).map(String::from).collect()
}

/// Finds the pictures in these chats. They stay in Beeper and are only looked up, never stored.
pub async fn add_pictures(core: &Core, recent: &mut [Recent]) -> Result<()> {
    let token = keeper(core)?.get_password()?;
    find_pictures(core, &token, recent).await
}

pub async fn find_pictures(core: &Core, token: &str, recent: &mut [Recent]) -> Result<()> {
    let limit = CHATS.to_string();
    let query = [("limit", limit.as_str())];
    let list = core.beeper.get::<Page<Chat>>(token, &["v1", "chats"], &query);
    let read = async |id: &str| core.beeper.get::<Page<Message>>(token, &["v1", "chats", id, "messages"], &[]).await;
    let pages = futures_util::future::join_all(recent.iter().map(|chat| read(&chat.id)));
    let (list, pages) = tokio::join!(list, pages);
    for chat in list?.items {
        let Some(known) = recent.iter_mut().find(|r| r.id == chat.id) else { continue };
        let people = chat.participants.map(|p| p.items).unwrap_or_default();
        let other = people.into_iter().filter(|p| known.direct && p.is_self != Some(true)).find_map(|p| p.picture);
        let as_address = |place: String| match Url::from_file_path(&place) {
            Ok(url) => url.to_string(),
            Err(()) => place,
        };
        known.face = [chat.picture, other].into_iter().flatten().map(as_address).find(|p| is_beepers(&p.as_str()));
    }
    for (chat, page) in recent.iter_mut().zip(pages) {
        for message in page.map(|p| p.items).unwrap_or_default() {
            if let Some(said) = chat.lines.iter_mut().find(|l| l.id == message.id) {
                said.pictures = pictures_of(&message);
            }
        }
    }
    Ok(())
}

/// One of those pictures, small enough for the screen.
pub async fn picture(core: &Core, address: &str, longest: u32) -> Result<Vec<u8>> {
    let token = keeper(core)?.get_password()?;
    fetch_picture(core, &token, address, longest).await
}

pub async fn fetch_picture(core: &Core, token: &str, address: &str, longest: u32) -> Result<Vec<u8>> {
    const MOST: usize = 30_000_000;
    let mut answer = core.beeper.fetch(token, &["v1", "assets", "serve"], &[("url", address)]).await?;
    let mut bytes = Vec::new();
    while let Some(part) = answer.chunk().await? {
        bytes.extend_from_slice(&part);
        if bytes.len() > MOST {
            bail!("That picture is too big");
        }
    }
    tokio::task::spawn_blocking(move || crate::extract::smaller_picture(&bytes, longest)).await?
}

impl Beeper {
    /// Looks for new messages now, and waits a moment for them.
    pub async fn refresh(&self) {
        if !self.connected.load(Ordering::SeqCst) {
            return;
        }
        self.wake.notify_one();
        tokio::time::sleep(Duration::from_millis(300)).await;
        for _ in 0..25 {
            if !self.syncing.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

impl Db {
    /// The chats with the newest messages, of one app if it is named. Muted ones are left out.
    pub fn recent_chats(&self, network: Option<&str>, most: usize) -> Result<Vec<Recent>> {
        const DAYS: i64 = 3 * 24 * 60 * 60 * 1000;
        let db = self.lock();
        let mut query = db.prepare_cached(
            "SELECT c.id, c.title, c.network, c.direct, max(m.time) AS newest FROM beeper_chats c JOIN beeper_messages m ON m.chat_id = c.id
             WHERE NOT c.quiet AND c.network <> 'Beeper' AND (?1 IS NULL OR c.network = ?1)
             GROUP BY c.id HAVING newest > ?2 ORDER BY newest DESC LIMIT ?3",
        )?;
        let since = chrono::Utc::now().timestamp_millis() - DAYS;
        let rows = query.query_map(params![network, since, most as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        let chats: Vec<(String, String, String, bool)> = rows.collect::<rusqlite::Result<_>>()?;
        let mut last = db.prepare_cached(
            "SELECT id, time, sender, text FROM (SELECT time, id, sender, text FROM beeper_messages WHERE chat_id = ?1 AND time > ?2
             ORDER BY time DESC, id DESC LIMIT 12) ORDER BY time, id",
        )?;
        let mut recent = Vec::new();
        for (id, title, network, direct) in chats {
            let rows = last.query_map(params![id, since], |r| {
                let sender: String = r.get(2)?;
                let who = if sender == "Me" { "You".into() } else { sender };
                Ok(Said { id: r.get(0)?, time: r.get(1)?, who, text: r.get(3)?, pictures: Vec::new() })
            })?;
            let lines = rows.collect::<rusqlite::Result<_>>()?;
            recent.push(Recent { id, title, network, direct, lines, face: None });
        }
        Ok(recent)
    }

    fn message_counts(&self) -> Result<(Vec<String>, i64, i64)> {
        let db = self.lock();
        let mut query =
            db.prepare_cached("SELECT network, count(*) FROM beeper_chats GROUP BY network ORDER BY 2 DESC")?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let networks: Vec<(String, i64)> = rows.collect::<rusqlite::Result<_>>()?;
        let messages = db.query_row("SELECT count(*) FROM beeper_messages", [], |r| r.get(0))?;
        let chats = networks.iter().map(|(_, count)| count).sum();
        Ok((networks.into_iter().map(|(name, _)| name).collect(), chats, messages))
    }

    /// The connected chat apps, for the model.
    pub fn networks(&self) -> Result<Vec<String>> {
        Ok(self.message_counts()?.0)
    }

    /// The last activity that was fully read. Empty if the chat was never finished or its passages are gone.
    fn chat_activity(&self, chat: &str) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .lock()
            .query_row(
                "SELECT CASE WHEN EXISTS (SELECT 1 FROM files WHERE path = ?2)
                          OR NOT EXISTS (SELECT 1 FROM beeper_messages WHERE chat_id = ?1) THEN activity ELSE '' END
                 FROM beeper_chats WHERE id = ?1",
                params![chat, format!("{PREFIX}{chat}")],
                |r| r.get(0),
            )
            .optional()?)
    }

    fn save_chat(&self, id: &str, title: &str, network: &str, direct: bool, quiet: bool) -> Result<()> {
        self.lock().execute(
            "INSERT INTO beeper_chats (id, title, network, direct, quiet) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET title = ?2, network = ?3, direct = ?4, quiet = ?5",
            params![id, title, network, direct, quiet],
        )?;
        Ok(())
    }

    fn finish_chat(&self, id: &str, activity: &str) -> Result<()> {
        self.lock().execute("UPDATE beeper_chats SET activity = ?2 WHERE id = ?1", [id, activity])?;
        Ok(())
    }

    /// Returns how many of the messages were new or different.
    fn save_messages(&self, chat: &str, messages: &[Message]) -> Result<usize> {
        let mut db = self.lock();
        let change = db.transaction()?;
        let mut new = 0;
        for message in messages {
            let Ok(time) = DateTime::parse_from_rfc3339(&message.timestamp) else { continue };
            let Some(text) = text_of(message) else {
                new += change
                    .execute("DELETE FROM beeper_messages WHERE chat_id = ?1 AND id = ?2", [chat, &message.id])?;
                continue;
            };
            let sender = match (message.is_sender, message.sender_name.as_deref()) {
                (Some(true), _) => "Me",
                (_, Some(name)) if !name.trim().is_empty() => name.trim(),
                _ => "Someone",
            };
            new += change.execute(
                "INSERT INTO beeper_messages (chat_id, id, time, sender, text) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (chat_id, id) DO UPDATE SET sender = ?4, text = ?5 WHERE text <> ?5",
                params![chat, message.id, time.timestamp_millis(), sender, text],
            )?;
        }
        change.commit()?;
        Ok(new)
    }

    /// A new version of the index starts empty, but the messages are still here.
    pub fn restore_chats(&self) -> Result<()> {
        let lost: Vec<String> = {
            let db = self.lock();
            let mut query = db.prepare(
                "SELECT id FROM beeper_chats c WHERE NOT EXISTS (SELECT 1 FROM files WHERE path = ?1 || c.id)
                 AND EXISTS (SELECT 1 FROM beeper_messages WHERE chat_id = c.id)",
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
                db.query_row("SELECT title || ' on ' || network FROM beeper_chats WHERE id = ?1", [chat], |r| {
                    r.get(0)
                })?;
            let mut query = db.prepare_cached(
                "SELECT time, sender, text FROM beeper_messages WHERE chat_id = ?1 ORDER BY time, id",
            )?;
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
                "SELECT c.id, c.title, c.network, f.modified FROM beeper_chats c JOIN files f ON f.path = ?1 || c.id
                 WHERE f.modified > ?2 AND NOT c.quiet AND c.network <> 'Beeper' AND (c.direct OR EXISTS
                     (SELECT 1 FROM beeper_messages m WHERE m.chat_id = c.id AND m.sender = 'Me' AND m.time > ?2))
                 ORDER BY f.modified DESC",
            )?;
            let rows = query.query_map(params![PREFIX, since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut waiting = Vec::new();
        for (id, title, network, time) in chats {
            let lines = self.since_answer(&id)?;
            if !lines.is_empty() {
                waiting.push(Waiting { title, network, lines, time });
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
            "SELECT c.id, c.title FROM beeper_chats c JOIN files f ON f.path = ?1 || c.id ORDER BY f.modified DESC",
        )?;
        let rows = query.query_map([PREFIX], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The last few messages, oldest first, that came in after the user's own last one.
    fn since_answer(&self, chat: &str) -> Result<Vec<String>> {
        let db = self.lock();
        let mut query = db.prepare_cached(
            "SELECT sender || ': ' || text FROM (
                 SELECT time, id, sender, text FROM beeper_messages WHERE chat_id = ?1 AND time >
                     (SELECT coalesce(max(time), 0) FROM beeper_messages WHERE chat_id = ?1 AND sender = 'Me')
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

    /// Everything from Beeper goes, also what was learned from it.
    fn forget_messages(&self) -> Result<()> {
        self.forget(|path| !path.starts_with(PREFIX))?;
        let ids: Vec<i64> = {
            let db = self.lock();
            let mut query = db.prepare("SELECT id FROM files WHERE path LIKE ?1 || '%'")?;
            let rows = query.query_map([PREFIX], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for id in ids {
            self.remove_file(id)?;
        }
        self.lock().execute("DELETE FROM beeper_chats", [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_removed_but_hearts_stay() {
        assert_eq!(plain("<b>Hi</b> bro <3 a &lt; b<br/>bye"), "Hi bro <3 a < b\nbye");
        assert_eq!(plain("1 < 2 and 3 > 2"), "1 < 2 and 3 > 2");
    }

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
}
