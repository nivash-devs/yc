//! On a Mac, WhatsApp and Messages keep every chat in a database that the user may read. So there is nothing to open or
//! to scroll, unread chats stay unread, and it works while the apps are closed. The databases are only ever read.
use crate::messages::{ME, Message, Talk};
use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Both count from 2001
const START_2001: i64 = 978_307_200_000;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    WhatsApp,
    Messages,
}

/// Where an app keeps its chats.
#[derive(Clone, Debug)]
pub struct Source {
    kind: Kind,
    database: PathBuf,
    /// The folder with the address books
    contacts: PathBuf,
}

/// A chat in one of them.
#[derive(Clone, Debug)]
pub struct Chat {
    pub talk: Talk,
    pub unread: bool,
    /// When the newest message came
    pub last: i64,
    row: i64,
}

pub struct Reading {
    kind: Kind,
    database: Connection,
    /// Where the pictures of the app are
    pictures: PathBuf,
    names: HashMap<String, String>,
    home: PathBuf,
}

impl Source {
    /// Nothing for apps that keep no such file, and on other systems.
    pub fn of(app: &str) -> Option<Self> {
        if !cfg!(target_os = "macos") {
            return None;
        }
        Self::in_home(app, &PathBuf::from(std::env::var_os("HOME")?))
    }

    fn in_home(app: &str, home: &Path) -> Option<Self> {
        let library = home.join("Library");
        let (kind, database) = match app {
            "WhatsApp" => {
                let group = library.join("Group Containers").join("group.net.whatsapp.WhatsApp.shared");
                (Kind::WhatsApp, group.join("ChatStorage.sqlite"))
            }
            "Messages" => (Kind::Messages, library.join("Messages").join("chat.db")),
            _ => return None,
        };
        let contacts = library.join("Application Support").join("AddressBook");
        Some(Self { kind, database, contacts })
    }

    /// If the app was ever used here. The file can be there without a permission to read it.
    pub fn exists(&self) -> bool {
        match self.database.symlink_metadata() {
            Ok(_) => true,
            Err(error) => error.kind() == std::io::ErrorKind::PermissionDenied,
        }
    }

    pub fn may_read(&self) -> bool {
        std::fs::File::open(&self.database).is_ok()
    }

    /// Changes whenever a message comes or goes.
    pub fn stamp(&self) -> i64 {
        let written = |path: PathBuf| {
            let time = path.metadata().and_then(|m| m.modified()).ok()?;
            Some(time.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64)
        };
        written(beside(&self.database, "-wal")).max(written(self.database.clone())).unwrap_or(0)
    }

    /// Takes a copy into the app's own folder first, so the app it belongs to is never held up.
    pub fn open(&self, scratch: &Path) -> Result<Reading> {
        let folder = scratch.join("reading");
        std::fs::create_dir_all(&folder)?;
        let copy = folder.join(if self.kind == Kind::WhatsApp { "whatsapp.db" } else { "messages.db" });
        let database = copied(&self.database, &copy)?;
        let mut names = HashMap::new();
        for book in address_books(&self.contacts) {
            let copy = folder.join("contacts.db");
            // Names are nice to have, the messages matter
            if let Ok(book) = copied(&book, &copy) {
                let _ = read_names(&book, &mut names);
            }
        }
        let group = self.database.parent().unwrap_or(Path::new("")).to_path_buf();
        let home = self.contacts.ancestors().nth(3).unwrap_or(Path::new("")).to_path_buf();
        Ok(Reading { kind: self.kind, database, pictures: group.join("Message"), names, home })
    }

    /// Nothing of the copies is left behind.
    pub fn close(reading: Reading, scratch: &Path) {
        drop(reading);
        let _ = std::fs::remove_dir_all(scratch.join("reading"));
    }
}

/// A link that opens a chat with one person with the text already in its box. Nothing for groups, and nothing on
/// Windows, where the apps don't say who has which number.
pub fn link_to(app: &str, title: &str, text: &str, scratch: &Path) -> Option<String> {
    let source = Source::of(app).filter(Source::may_read)?;
    let reading = source.open(scratch).ok()?;
    let chats = reading.chats();
    Source::close(reading, scratch);
    let mut same = chats.ok()?.into_iter().filter(|c| c.talk.direct && c.talk.title == title);
    let chat = same.next()?;
    // Two people with the same name, so it could be the wrong one
    if same.next().is_some() {
        return None;
    }
    link(&chat.talk, text)
}

fn link(talk: &Talk, text: &str) -> Option<String> {
    let text = encoded(text);
    if talk.app == "WhatsApp" {
        let number = talk.id.strip_suffix("@s.whatsapp.net")?;
        return Some(format!("whatsapp://send?phone={number}&text={text}"));
    }
    // "iMessage;-;+911234567890"
    let person = talk.id.rsplit(';').next().filter(|p| !p.is_empty())?;
    Some(format!("sms:{}&body={text}", encoded(person)))
}

/// For the end of a link.
pub fn encoded(text: &str) -> String {
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"-_.~".contains(&b);
    text.bytes().map(|b| if safe(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(end);
    name.into()
}

pub fn copied(from: &Path, to: &Path) -> Result<Connection> {
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(beside(to, end));
    }
    std::fs::copy(from, to).context("Your Mac doesn't let me read that yet")?;
    // What came in just now is still in here
    let log = beside(from, "-wal");
    if log.exists() {
        std::fs::copy(log, beside(to, "-wal"))?;
    }
    Ok(Connection::open_with_flags(to, OpenFlags::SQLITE_OPEN_READ_WRITE)?)
}

fn address_books(folder: &Path) -> Vec<PathBuf> {
    let name = "AddressBook-v22.abcddb";
    let sources = std::fs::read_dir(folder.join("Sources")).into_iter().flatten().flatten();
    let books = sources.map(|s| s.path().join(name)).chain([folder.join(name)]);
    books.filter(|b| b.exists()).collect()
}

/// The same number is written in many ways, so only its last digits count.
fn handle(text: &str) -> String {
    if text.contains('@') && !text.ends_with("whatsapp.net") {
        return text.trim().to_lowercase();
    }
    let number = text.split('@').next().unwrap_or("");
    let digits: String = number.chars().filter(char::is_ascii_digit).collect();
    digits[digits.len().saturating_sub(10)..].to_string()
}

fn read_names(book: &Connection, names: &mut HashMap<String, String>) -> Result<()> {
    for (table, column) in [("ZABCDPHONENUMBER", "ZFULLNUMBER"), ("ZABCDEMAILADDRESS", "ZADDRESS")] {
        let sql = format!(
            "SELECT h.{column}, coalesce(r.ZFIRSTNAME, ''), coalesce(r.ZLASTNAME, ''), coalesce(r.ZORGANIZATION, '')
             FROM {table} h JOIN ZABCDRECORD r ON r.Z_PK = h.ZOWNER WHERE h.{column} IS NOT NULL"
        );
        let mut query = book.prepare(&sql)?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let (at, first, last, company): (String, String, String, String) =
                (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
            let name = format!("{} {}", first.trim(), last.trim()).trim().to_string();
            let name = if name.is_empty() { company } else { name };
            if !name.is_empty() && handle(&at).len() > 4 {
                names.entry(handle(&at)).or_insert(name);
            }
        }
    }
    Ok(())
}

/// WhatsApp has numbers of its own for people, which say nothing to anyone.
fn is_name(text: &str) -> bool {
    let text = text.trim();
    let is_code = !text.contains(' ') && (text.len() > 30 || text.contains(['/', '=']) || text.contains("@lid"));
    !text.is_empty() && !is_code
}

impl Reading {
    /// Every chat, the newest first.
    pub fn chats(&self) -> Result<Vec<Chat>> {
        if self.kind == Kind::WhatsApp { self.whatsapp_chats() } else { self.messages_chats() }
    }

    /// The newest messages of a chat since then, oldest first.
    pub fn messages(&self, chat: &Chat, since: i64, most: usize) -> Result<Vec<Message>> {
        let mut messages = if self.kind == Kind::WhatsApp {
            self.whatsapp_messages(chat, since, most)?
        } else {
            self.messages_messages(chat, since, most)?
        };
        messages.reverse();
        Ok(messages)
    }

    /// The chat a window shows, found by the messages that can be seen in it. The list on the side shows the newest
    /// message of every chat, so one alone says nothing.
    pub fn shown(&self, texts: &[&str]) -> Result<Option<(Chat, Vec<Message>)>> {
        const RECENT: usize = 40;
        const NEWEST: usize = 14;
        let start = |text: &str| -> String { text.trim().chars().take(60).collect() };
        let mut best: Option<(usize, Chat, Vec<Message>)> = None;
        for chat in self.chats()?.into_iter().take(RECENT) {
            let messages = self.messages(&chat, 0, NEWEST)?;
            let is_there = |m: &&Message| {
                let first = start(m.text.lines().next().unwrap_or(""));
                first.chars().count() > 1 && texts.iter().any(|t| t.contains(&first))
            };
            let mut seen: Vec<&str> = messages.iter().filter(is_there).map(|m| m.text.as_str()).collect();
            seen.sort_unstable();
            seen.dedup();
            if seen.len() > 1 && best.as_ref().is_none_or(|(most, ..)| seen.len() > *most) {
                best = Some((seen.len(), chat, messages));
            }
        }
        Ok(best.map(|(_, chat, messages)| (chat, messages)))
    }

    fn has(&self, table: &str, column: &str) -> bool {
        let sql = "SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2";
        self.database.query_row(sql, [table, column], |_| Ok(())).optional().is_ok_and(|found| found.is_some())
    }

    fn whatsapp_chats(&self) -> Result<Vec<Chat>> {
        // 0 is one person and 1 is a group. Status updates and channels are something else.
        let mut query = self.database.prepare(
            "SELECT Z_PK, coalesce(ZCONTACTJID, ''), coalesce(ZPARTNERNAME, ''), ZSESSIONTYPE,
                    coalesce(ZUNREADCOUNT, 0), coalesce(ZLASTMESSAGEDATE, 0)
             FROM ZWACHATSESSION WHERE ZSESSIONTYPE IN (0, 1) AND coalesce(ZREMOVED, 0) = 0
             ORDER BY ZLASTMESSAGEDATE DESC",
        )?;
        let rows = query.query_map([], |r| {
            let direct = r.get::<_, i64>(3)? == 0;
            Ok((r.get(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, direct, r.get(4)?, r.get::<_, f64>(5)?))
        })?;
        let mut chats = Vec::new();
        for row in rows {
            let (row, jid, name, direct, unread, last): (i64, String, String, bool, i64, f64) = row?;
            let known = self.names.get(&handle(&jid)).filter(|_| direct).cloned();
            let name = Some(name).filter(|n| is_name(n)).or(known);
            let title = name.or_else(|| self.pushed_name(&jid)).unwrap_or_else(|| number(&jid));
            if title.is_empty() || jid.starts_with("status@") {
                continue;
            }
            let talk = Talk { id: jid, title, app: "WhatsApp".into(), direct, ..Default::default() };
            chats.push(Chat { talk, unread: unread != 0, last: START_2001 + (last * 1000.0) as i64, row });
        }
        Ok(chats)
    }

    /// How someone who is not saved calls themself.
    fn pushed_name(&self, jid: &str) -> Option<String> {
        let sql = "SELECT ZPUSHNAME FROM ZWAPROFILEPUSHNAME WHERE ZJID = ?1 AND ZPUSHNAME IS NOT NULL";
        let name: String = self.database.query_row(sql, [jid], |r| r.get(0)).optional().ok()??;
        Some(name).filter(|n| is_name(n))
    }

    fn whatsapp_messages(&self, chat: &Chat, since: i64, most: usize) -> Result<Vec<Message>> {
        let first = if self.has("ZWAGROUPMEMBER", "ZFIRSTNAME") { "g.ZFIRSTNAME" } else { "NULL" };
        let sql = format!(
            "SELECT m.Z_PK, coalesce(m.ZSTANZAID, ''), coalesce(m.ZISFROMME, 0), m.ZMESSAGEDATE, coalesce(m.ZTEXT, ''),
                    coalesce(m.ZMESSAGETYPE, 0), g.ZCONTACTNAME, {first}, g.ZMEMBERJID, i.ZMEDIALOCALPATH, i.ZTITLE
             FROM ZWAMESSAGE m LEFT JOIN ZWAGROUPMEMBER g ON g.Z_PK = m.ZGROUPMEMBER
                  LEFT JOIN ZWAMEDIAITEM i ON i.Z_PK = m.ZMEDIAITEM
             WHERE m.ZCHATSESSION = ?1 AND m.ZMESSAGEDATE > ?2 ORDER BY m.ZMESSAGEDATE DESC, m.Z_PK DESC LIMIT ?3"
        );
        let mut query = self.database.prepare(&sql)?;
        let after = (since - START_2001) as f64 / 1000.0;
        let mut rows = query.query(rusqlite::params![chat.row, after, most as i64])?;
        let mut messages = Vec::new();
        while let Some(r) = rows.next()? {
            let (row, stanza, own, date): (i64, String, i64, f64) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
            let (text, kind): (String, i64) = (r.get(4)?, r.get(5)?);
            let (contact, first, jid): (Option<String>, Option<String>, Option<String>) =
                (r.get(6)?, r.get(7)?, r.get(8)?);
            let (media, caption): (Option<String>, Option<String>) = (r.get(9)?, r.get(10)?);
            let file = media.map(|m| self.pictures.join(m.trim_start_matches('/')));
            let Some(text) = with_media(&text, caption.as_deref(), whatsapp_kind(kind)) else { continue };
            let person = jid.as_deref().filter(|_| own == 0).map(handle).unwrap_or_default();
            let sender = if own != 0 {
                ME.to_string()
            } else if chat.talk.direct {
                chat.talk.title.clone()
            } else {
                let jid = jid.unwrap_or_default();
                let saved = self.names.get(&handle(&jid)).cloned();
                let named = [contact, first].into_iter().flatten().find(|n| is_name(n));
                saved.or(named).or_else(|| self.pushed_name(&jid)).unwrap_or_else(|| number(&jid))
            };
            let id = if stanza.is_empty() { format!("row{row}") } else { stanza };
            let time = START_2001 + (date * 1000.0) as i64;
            let picture = file.and_then(picture);
            messages.push(Message { id, time, sender, person, text, picture, ..Default::default() });
        }
        Ok(messages)
    }

    fn messages_chats(&self) -> Result<Vec<Chat>> {
        // 43 is a group and 45 is one person
        let mut query = self.database.prepare(
            "SELECT c.ROWID, c.guid, coalesce(c.display_name, ''), coalesce(c.chat_identifier, ''), c.style,
                    max(m.date), sum(m.is_from_me = 0 AND m.is_read = 0 AND m.item_type = 0)
             FROM chat c JOIN chat_message_join j ON j.chat_id = c.ROWID JOIN message m ON m.ROWID = j.message_id
             GROUP BY c.ROWID ORDER BY max(m.date) DESC",
        )?;
        let rows = query.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)? != 43,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
            ))
        })?;
        let mut chats = Vec::new();
        for row in rows {
            let (row, id, name, identifier, direct, last, unread) = row?;
            let title = match (name.trim(), direct) {
                ("", true) => self.person(&identifier),
                ("", false) => self.members(row)?,
                (name, _) => name.to_string(),
            };
            let talk = Talk { id, title, app: "Messages".into(), direct, ..Default::default() };
            chats.push(Chat { talk, unread: unread > 0, last: from_2001(last), row });
        }
        Ok(chats)
    }

    fn person(&self, at: &str) -> String {
        self.names.get(&handle(at)).cloned().unwrap_or_else(|| at.to_string())
    }

    fn members(&self, chat: i64) -> Result<String> {
        let mut query = self.database.prepare_cached(
            "SELECT h.id FROM chat_handle_join j JOIN handle h ON h.ROWID = j.handle_id WHERE j.chat_id = ?1 LIMIT 4",
        )?;
        let people = query.query_map([chat], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let first = |name: String| name.split_whitespace().next().unwrap_or("").to_string();
        Ok(people.iter().map(|p| first(self.person(p))).collect::<Vec<_>>().join(", "))
    }

    fn messages_messages(&self, chat: &Chat, since: i64, most: usize) -> Result<Vec<Message>> {
        let mut query = self.database.prepare(
            "SELECT m.ROWID, m.guid, m.is_from_me, m.date, m.text, m.attributedBody, h.id,
                    (SELECT a.filename FROM message_attachment_join aj JOIN attachment a ON a.ROWID = aj.attachment_id
                     WHERE aj.message_id = m.ROWID ORDER BY a.ROWID LIMIT 1),
                    (SELECT coalesce(a.mime_type, '') FROM message_attachment_join aj
                     JOIN attachment a ON a.ROWID = aj.attachment_id
                     WHERE aj.message_id = m.ROWID ORDER BY a.ROWID LIMIT 1)
             FROM chat_message_join j JOIN message m ON m.ROWID = j.message_id LEFT JOIN handle h ON h.ROWID = m.handle_id
             WHERE j.chat_id = ?1 AND m.item_type = 0 AND coalesce(m.associated_message_type, 0) = 0
             ORDER BY m.date DESC, m.ROWID DESC LIMIT ?2",
        )?;
        let mut rows = query.query([chat.row, most as i64])?;
        let mut messages = Vec::new();
        while let Some(r) = rows.next()? {
            let time = from_2001(r.get(3)?);
            if time <= since {
                break;
            }
            let (id, own): (String, i64) = (r.get(1)?, r.get(2)?);
            let (text, body): (Option<String>, Option<Vec<u8>>) = (r.get(4)?, r.get(5)?);
            let (from, file, mime): (Option<String>, Option<String>, Option<String>) =
                (r.get(6)?, r.get(7)?, r.get(8)?);
            let text = text.filter(|t| !t.trim().is_empty()).or_else(|| body_text(&body?)).unwrap_or_default();
            // A picture stands in the text as one sign
            let text = text.replace('\u{fffc}', "");
            let media = mime.map(|m| match m.split('/').next() {
                Some("image") => "(photo)",
                Some("video") => "(video)",
                Some("audio") => "(voice note)",
                _ => "(file)",
            });
            let Some(text) = with_media(&text, None, media) else { continue };
            let person = from.clone().filter(|_| own == 0).unwrap_or_default();
            let sender = match (own != 0, chat.talk.direct) {
                (true, _) => ME.to_string(),
                (_, true) => chat.talk.title.clone(),
                _ => self.person(&from.unwrap_or_default()),
            };
            let file = file.map(|f| f.strip_prefix("~/").map_or_else(|| PathBuf::from(&f), |f| self.home.join(f)));
            let picture = file.and_then(picture);
            messages.push(Message { id, time, sender, person, text, picture, ..Default::default() });
        }
        Ok(messages)
    }
}

/// Newer systems count in billionths of a second, old ones in seconds.
fn from_2001(date: i64) -> i64 {
    START_2001 + if date > 100_000_000_000 { date / 1_000_000 } else { date * 1000 }
}

fn number(jid: &str) -> String {
    let number = jid.split('@').next().unwrap_or("");
    let is_number = number.len() > 6 && number.chars().all(|c| c.is_ascii_digit()) && !jid.ends_with("@lid");
    if is_number { format!("+{number}") } else { "Someone".into() }
}

fn picture(path: PathBuf) -> Option<String> {
    let kind = path.extension()?.to_string_lossy().to_lowercase();
    ["jpg", "jpeg", "png", "webp"].contains(&kind.as_str()).then(|| path.to_string_lossy().into_owned())
}

fn whatsapp_kind(kind: i64) -> Option<&'static str> {
    Some(match kind {
        1 => "(photo)",
        2 => "(video)",
        3 => "(voice note)",
        4 => "(contact)",
        5 => "(place)",
        8 => "(file)",
        11 => "(GIF)",
        15 => "(sticker)",
        // People joining, deleted messages and calls
        6 | 10 | 12 | 14 | 59 | 66 => "",
        _ => return None,
    })
}

/// The text with what comes with it. Nothing for notes of the app itself.
fn with_media(text: &str, caption: Option<&str>, media: Option<&str>) -> Option<String> {
    let said = if text.trim().is_empty() { caption.unwrap_or("").trim() } else { text.trim() };
    let whole = match media {
        Some("") => return None,
        Some(media) => format!("{said} {media}").trim().to_string(),
        None => said.to_string(),
    };
    (!whole.is_empty()).then_some(whole)
}

/// Newer versions of Messages store the text as part of a formatted one. The words come after the name of their class.
fn body_text(body: &[u8]) -> Option<String> {
    let at = |name: &[u8]| body.windows(name.len()).position(|w| w == name).map(|i| i + name.len());
    let start = at(b"NSMutableString").or_else(|| at(b"NSString"))? + 5;
    let (length, from) = match *body.get(start)? {
        0x81 => (u16::from_le_bytes(body.get(start + 1..start + 3)?.try_into().ok()?) as usize, start + 3),
        0x82 => (u32::from_le_bytes(body.get(start + 1..start + 5)?.try_into().ok()?) as usize, start + 5),
        length => (length as usize, start + 1),
    };
    let text = String::from_utf8_lossy(body.get(from..from.checked_add(length)?)?).into_owned();
    Some(text).filter(|t| !t.trim().is_empty())
}

#[cfg(test)]
const TABLES: &str = "CREATE TABLE ZWACHATSESSION (Z_PK INTEGER, ZCONTACTJID TEXT, ZPARTNERNAME TEXT, ZSESSIONTYPE INTEGER,
                ZUNREADCOUNT INTEGER, ZLASTMESSAGEDATE REAL, ZREMOVED INTEGER);
             CREATE TABLE ZWAMESSAGE (Z_PK INTEGER, ZCHATSESSION INTEGER, ZSTANZAID TEXT, ZISFROMME INTEGER,
                ZMESSAGEDATE REAL, ZTEXT TEXT, ZMESSAGETYPE INTEGER, ZGROUPMEMBER INTEGER, ZMEDIAITEM INTEGER);
             CREATE TABLE ZWAGROUPMEMBER (Z_PK INTEGER, ZCONTACTNAME TEXT, ZFIRSTNAME TEXT, ZMEMBERJID TEXT);
             CREATE TABLE ZWAMEDIAITEM (Z_PK INTEGER, ZMEDIALOCALPATH TEXT, ZTITLE TEXT);
             CREATE TABLE ZWAPROFILEPUSHNAME (ZJID TEXT, ZPUSHNAME TEXT);";

/// A WhatsApp with nothing in it, and a way to write into it.
#[cfg(test)]
pub fn made_up(home: &Path) -> (Source, impl Fn(&str) + use<>) {
    let source = Source::in_home("WhatsApp", home).unwrap();
    std::fs::create_dir_all(source.database.parent().unwrap()).unwrap();
    let database = source.database.clone();
    let write = move |sql: &str| Connection::open(&database).unwrap().execute_batch(sql).unwrap();
    write(TABLES);
    (source, write)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!("entopia-home-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        home
    }

    fn write(path: &Path, sql: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let db = Connection::open(path).unwrap();
        db.execute_batch("PRAGMA journal_mode = WAL").unwrap();
        db.execute_batch(sql).unwrap();
    }

    fn contacts(home: &Path) {
        write(
            &home.join("Library/Application Support/AddressBook/Sources/A1/AddressBook-v22.abcddb"),
            "CREATE TABLE ZABCDRECORD (Z_PK INTEGER, ZFIRSTNAME TEXT, ZLASTNAME TEXT, ZORGANIZATION TEXT);
             CREATE TABLE ZABCDPHONENUMBER (ZOWNER INTEGER, ZFULLNUMBER TEXT);
             CREATE TABLE ZABCDEMAILADDRESS (ZOWNER INTEGER, ZADDRESS TEXT);
             INSERT INTO ZABCDRECORD VALUES (1, 'Riya', 'Sen', NULL), (2, NULL, NULL, 'Corner Bakery');
             INSERT INTO ZABCDPHONENUMBER VALUES (1, '+91 (000) 000-1234'), (2, '0800 555 000');
             INSERT INTO ZABCDEMAILADDRESS VALUES (1, 'Riya@Example.com');",
        );
    }

    fn told(messages: &[Message]) -> Vec<String> {
        messages.iter().map(|m| format!("{}: {}", m.sender, m.text)).collect()
    }

    #[test]
    fn links_open_the_right_chat() {
        let talk = |app: &str, id: &str| Talk { app: app.into(), id: id.into(), ..Default::default() };
        let to = |app: &str, id: &str| link(&talk(app, id), "Yes, 5 & 6?");
        assert_eq!(
            to("WhatsApp", "919800000001@s.whatsapp.net").unwrap(),
            "whatsapp://send?phone=919800000001&text=Yes%2C%205%20%26%206%3F"
        );
        assert_eq!(to("WhatsApp", "77@lid"), None);
        assert_eq!(to("Messages", "iMessage;-;+15550001").unwrap(), "sms:%2B15550001&body=Yes%2C%205%20%26%206%3F");
    }

    #[test]
    fn whatsapp_is_read_from_its_file() {
        let home = home("whatsapp");
        contacts(&home);
        let source = Source::in_home("WhatsApp", &home).unwrap();
        assert!(!source.exists());
        write(
            &source.database,
            &format!("{TABLES}
             INSERT INTO ZWACHATSESSION VALUES
                (1, '910000001234@s.whatsapp.net', '', 0, 0, 700000200.5, 0),
                (2, '1-2@g.us', 'Badminton', 1, 3, 700000900, 0),
                (3, 'status@broadcast', 'Status', 3, 0, 700000999, 0),
                (4, '910000007777@s.whatsapp.net', 'Old', 0, 0, 1, 1);
             INSERT INTO ZWAGROUPMEMBER VALUES (1, 'AbC/12=', NULL, '777@lid'), (2, 'Tara', 'Tara', '910000005555@s.whatsapp.net');
             INSERT INTO ZWAPROFILEPUSHNAME VALUES ('777@lid', 'Kiran');
             INSERT INTO ZWAMEDIAITEM VALUES (1, '/Media/1-2@g.us/a/b/one.jpg', 'the new mat');
             INSERT INTO ZWAMESSAGE VALUES
                (1, 1, 'A1', 0, 700000100, 'key is with the guard', 0, NULL, NULL),
                (2, 1, 'A2', 1, 700000200.5, 'thanks', 0, NULL, NULL),
                (3, 2, 'B1', 0, 700000300, 'match on saturday?', 0, 1, NULL),
                (4, 2, 'B2', 0, 700000400, NULL, 1, 2, 1),
                (5, 2, 'B3', 0, 700000500, 'Tara', 6, 2, NULL);"),
        );
        assert!(source.exists() && source.may_read() && source.stamp() > 0);
        let scratch = home.join("scratch");
        let reading = source.open(&scratch).unwrap();
        let chats = reading.chats().unwrap();
        let seen: Vec<_> = chats.iter().map(|c| (c.talk.title.as_str(), c.talk.direct, c.unread)).collect();
        assert_eq!(seen, [("Badminton", false, true), ("Riya Sen", true, false)]);
        let group = reading.messages(&chats[0], 0, 99).unwrap();
        assert_eq!(told(&group), ["Kiran: match on saturday?", "Tara: the new mat (photo)"]);
        assert!(group[1].picture.as_ref().unwrap().ends_with("one.jpg"));
        let direct = reading.messages(&chats[1], 0, 99).unwrap();
        assert_eq!(told(&direct), ["Riya Sen: key is with the guard", "Me: thanks"]);
        assert_eq!(direct[0].time, 1_678_307_300_000);
        assert_eq!(reading.messages(&chats[1], direct[0].time, 99).unwrap().len(), 1);
        assert_eq!(told(&reading.messages(&chats[1], 0, 1).unwrap()), ["Me: thanks"]);
        let seen = |texts: &[&str]| reading.shown(texts).unwrap().map(|(chat, _)| chat.talk.title);
        let list = "Badminton, Tara, the new mat (photo)";
        assert_eq!(seen(&[list, "key is with the guard, 9:41", "thanks"]), Some("Riya Sen".into()));
        assert_eq!(seen(&[list, "thanks"]), None);
        Source::close(reading, &scratch);
        assert!(!scratch.join("reading").exists());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn messages_are_read_from_their_file() {
        let home = home("messages");
        contacts(&home);
        let source = Source::in_home("Messages", &home).unwrap();
        let body = |text: &str| {
            let mut body = b"\x04\x0bstreamtyped\x81\xe8\x03\x84\x01@\x84\x84\x84\x08NSString\x01\x94\x84\x01+".to_vec();
            match text.len() {
                short @ 0..=127 => body.push(short as u8),
                long => {
                    body.push(0x81);
                    body.extend((long as u16).to_le_bytes());
                }
            }
            body.extend(text.as_bytes());
            body.extend(b"\x86\x84");
            body.iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let long = "see you at the gate ".repeat(20);
        write(
            &source.database,
            &format!(
                "CREATE TABLE chat (guid TEXT, display_name TEXT, chat_identifier TEXT, style INTEGER);
                 CREATE TABLE handle (id TEXT);
                 CREATE TABLE message (guid TEXT, is_from_me INTEGER, is_read INTEGER, item_type INTEGER, date INTEGER,
                    text TEXT, attributedBody BLOB, handle_id INTEGER, associated_message_type INTEGER);
                 CREATE TABLE chat_message_join (chat_id INTEGER, message_id INTEGER);
                 CREATE TABLE chat_handle_join (chat_id INTEGER, handle_id INTEGER);
                 CREATE TABLE attachment (filename TEXT, mime_type TEXT);
                 CREATE TABLE message_attachment_join (message_id INTEGER, attachment_id INTEGER);
                 INSERT INTO chat VALUES ('iMessage;-;+910000001234', NULL, '+910000001234', 45),
                    ('iMessage;+;chat1', '', 'chat1', 43);
                 INSERT INTO handle VALUES ('+910000001234'), ('riya@example.com'), ('+0800555000');
                 INSERT INTO chat_handle_join VALUES (2, 2), (2, 3);
                 INSERT INTO message VALUES
                    ('g1', 0, 1, 0, 700000100000000000, NULL, x'{}', 1, 0),
                    ('g2', 1, 1, 0, 700000200000000000, NULL, x'{}', 0, 0),
                    ('g3', 0, 0, 0, 700000300000000000, 'who has the keys', NULL, 3, 0),
                    ('g4', 0, 0, 0, 700000400000000000, 'Liked it', NULL, 3, 2001),
                    ('g5', 0, 0, 0, 700000500000000000, '\u{fffc}', NULL, 2, 0);
                 INSERT INTO chat_message_join VALUES (1, 1), (1, 2), (2, 3), (2, 4), (2, 5);
                 INSERT INTO attachment VALUES ('~/Library/Messages/Attachments/a/two.png', 'image/png');
                 INSERT INTO message_attachment_join VALUES (5, 1);",
                body("the bus is late 🚌"),
                body(&long)
            ),
        );
        let scratch = home.join("scratch");
        let reading = source.open(&scratch).unwrap();
        let chats = reading.chats().unwrap();
        let seen: Vec<_> = chats.iter().map(|c| (c.talk.title.as_str(), c.talk.direct, c.unread)).collect();
        assert_eq!(seen, [("Riya, Corner", false, true), ("Riya Sen", true, false)]);
        let group = reading.messages(&chats[0], 0, 99).unwrap();
        assert_eq!(told(&group), ["Corner Bakery: who has the keys", "Riya Sen: (photo)"]);
        assert!(Path::new(group[1].picture.as_ref().unwrap()).starts_with(&home));
        let direct = reading.messages(&chats[1], 0, 99).unwrap();
        assert_eq!(direct[0].text, "the bus is late 🚌");
        assert_eq!((direct[1].sender.as_str(), direct[1].text.as_str()), (ME, long.trim()));
        Source::close(reading, &scratch);
        std::fs::remove_dir_all(home).unwrap();
    }
}
