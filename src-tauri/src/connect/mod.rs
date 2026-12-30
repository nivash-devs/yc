//! Mail, calendar and documents from the accounts of the user. They come from Google itself, or through the Claude or
//! ChatGPT the user pays for. What is read is stored locked on this computer, like everything else.
mod drive;
mod gmail;
pub mod google;
pub mod plan;

use crate::calendar;
use crate::core::Core;
use crate::db::Db;
use crate::messages::{ME, Message, Talk};
use anyhow::{Result, bail};
use google::{Account, Google, Places};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Documents that are not on this computer. Their path starts with this, which no real path does.
pub const FILE: &str = "drive:";
/// How the calendars from here are called next to the ones added by a link
pub const GOOGLE: &str = "google";
pub const PLAN: &str = "plan";
const GMAIL: &str = "Gmail";

const EVERY: Duration = Duration::from_secs(5 * 60);
/// Documents change less often than mails come in
const FILES_EVERY: Duration = Duration::from_secs(20 * 60);

/// What the user wants to be read, or what is allowed.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Wanted {
    pub mail: bool,
    pub calendar: bool,
    pub files: bool,
}

/// What goes on with one of the two ways.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Doing {
    /// `signing-in`, `reading` or empty
    pub state: &'static str,
    /// `mail`, `calendar` or `files`
    pub what: &'static str,
    pub done: usize,
    /// Zero if it is not known
    pub total: usize,
    pub error: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct View {
    google: GoogleView,
    plan: Option<PlanView>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct GoogleView {
    /// This version knows how to ask Google
    is_ready: bool,
    is_connected: bool,
    email: String,
    has: Wanted,
    /// Everything was read once
    is_read: bool,
    doing: Doing,
    mails: i64,
    files: i64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct PlanView {
    id: plan::Which,
    has: Wanted,
    is_read: bool,
    doing: Doing,
    mails: i64,
    files: i64,
}

pub struct Connect {
    pub google: Google,
    google_doing: Mutex<Doing>,
    plan_doing: Mutex<Doing>,
    wake: tokio::sync::Notify,
    pub calendar_wake: tokio::sync::Notify,
    files_read: Mutex<Option<Instant>>,
    /// Only one reading at a time, also when the user asks for one
    turn: tokio::sync::Mutex<()>,
}

impl Default for Connect {
    fn default() -> Self {
        Self {
            google: Google::new(Places::default()),
            google_doing: Mutex::default(),
            plan_doing: Mutex::default(),
            wake: Default::default(),
            calendar_wake: Default::default(),
            files_read: Mutex::default(),
            turn: Default::default(),
        }
    }
}

fn set(doing: &Mutex<Doing>, change: impl FnOnce(&mut Doing)) {
    change(&mut doing.lock().unwrap_or_else(|e| e.into_inner()));
}

impl Connect {
    pub fn read_now(&self) {
        *self.files_read.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.wake.notify_one();
    }

    pub fn is_reading_google(&self) -> bool {
        self.google_doing.lock().unwrap_or_else(|e| e.into_inner()).state == "reading"
    }
}

pub fn view(core: &Core) -> Result<View> {
    let of = |doing: &Mutex<Doing>| doing.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let account = Account::of(&core.db);
    let mails = core.db.app_counts()?.iter().find(|c| c.app == GMAIL).map_or(0, |c| c.chats);
    let files = core.db.file_times(FILE)?.len() as i64;
    let is_read = account.as_ref().is_some_and(|a| (a.mail_done || !a.has.mail) && (a.files_done || !a.has.files));
    let google = GoogleView {
        is_ready: google::Client::of(&core.db).is_some(),
        is_connected: account.is_some(),
        email: account.as_ref().map(|a| a.email.clone()).unwrap_or_default(),
        has: account.map(|a| a.has).unwrap_or_default(),
        is_read,
        doing: of(&core.connect.google_doing),
        mails,
        files,
    };
    let plan = plan::Plan::of(&core.db).map(|p| PlanView {
        is_read: p.is_read(),
        id: p.id,
        has: p.has,
        doing: of(&core.connect.plan_doing),
        mails,
        files,
    });
    Ok(View { google, plan })
}

/// If mails come from an account, so nobody has to look at the page in the browser.
pub fn has_mail(db: &Db) -> bool {
    Account::of(db).is_some_and(|a| a.has.mail) || plan::Plan::of(db).is_some_and(|p| p.has.mail)
}

/// A chat or a document from an account is not on this computer, so it can't be shown as a file.
pub fn is_on_disk(path: &str) -> bool {
    !path.starts_with(FILE) && !crate::browser::is_web(path) && !path.starts_with(crate::messages::PREFIX)
}

/// The page of a document on the web.
pub fn page_of(db: &Db, path: &str) -> Option<String> {
    let id = path.strip_prefix(FILE)?.split('.').next()?;
    let who = Account::of(db).map(|a| a.email).filter(|e| !e.is_empty());
    let mut page = reqwest::Url::parse("https://drive.google.com/open").ok()?;
    page.query_pairs_mut().append_pair("id", id).extend_pairs(who.map(|w| ("authuser", w)));
    Some(page.into())
}

/// If the user signed in to Google here.
pub fn is_google(db: &Db) -> bool {
    Account::of(db).is_some()
}

/// Google lets nobody pass on what came through its sign-in, so it only goes with the AI on this computer.
fn may_connect(core: &Core) -> Result<()> {
    if let Some(brain) = core.brain() {
        bail!("Google doesn't let apps pass your mails on to {}. Switch to Entopia's own AI first", brain.name());
    }
    Ok(())
}

/// Opens Google's page and waits until the user said yes there.
pub async fn connect_google(core: &Core, wanted: Wanted, open: impl FnOnce(&str) -> Result<()>) -> Result<()> {
    may_connect(core)?;
    let own = &core.connect;
    let before = Account::of(&core.db);
    set(&own.google_doing, |d| *d = Doing { state: "signing-in", ..Default::default() });
    let result = own.google.sign_in(&core.db, wanted, open).await;
    set(&own.google_doing, |d| *d = Doing::default());
    let account = result?;
    // It may have changed while the page was open
    if let Err(error) = may_connect(core) {
        disconnect_google(core).await?;
        return Err(error);
    }
    // Another account has other mails
    if let Some(before) = before.filter(|b| b.email != account.email) {
        forget_from_google(&core.db, before.has)?;
    }
    if account.has.calendar {
        calendar::add_account(&core.db, GOOGLE, "Google Calendar")?;
        calendar::nudge(core);
    } else {
        core.db.forget_calendar(GOOGLE)?;
    }
    own.read_now();
    Ok(())
}

/// Ends the connection and forgets what came through it.
pub async fn disconnect_google(core: &Core) -> Result<()> {
    let has = Account::of(&core.db).map(|a| a.has).unwrap_or_default();
    core.connect.google.sign_out(&core.db).await?;
    // A reading that still runs notices that the account is gone, and stops before it stores more
    let _turn = core.connect.turn.lock().await;
    forget_from_google(&core.db, has)?;
    set(&core.connect.google_doing, |d| *d = Doing::default());
    Ok(())
}

fn forget_from_google(db: &Db, has: Wanted) -> Result<()> {
    if has.mail {
        db.forget_app(GMAIL)?;
    }
    if has.files {
        db.forget_files(FILE)?;
    }
    db.forget_calendar(GOOGLE)
}

pub fn connect_plan(core: &Core, id: plan::Which, wanted: Wanted) -> Result<()> {
    plan::Plan::new(id, wanted).store(&core.db)?;
    if wanted.calendar {
        calendar::add_account(&core.db, PLAN, &format!("Google Calendar through {}", id.name()))?;
    }
    set(&core.connect.plan_doing, |d| *d = Doing::default());
    core.connect.read_now();
    Ok(())
}

pub async fn disconnect_plan(core: &Core) -> Result<()> {
    let has = plan::Plan::of(&core.db).map(|p| p.has).unwrap_or_default();
    core.db.save_setting("plan", "")?;
    let _turn = core.connect.turn.lock().await;
    let google = Account::of(&core.db).map(|a| a.has).unwrap_or_default();
    if has.mail && !google.mail {
        core.db.forget_app(GMAIL)?;
    }
    if has.files && !google.files {
        core.db.forget_files(FILE)?;
    }
    core.db.forget_calendar(PLAN)?;
    set(&core.connect.plan_doing, |d| *d = Doing::default());
    Ok(())
}

/// The user removed one of the calendars, so its account must not bring it back.
pub fn leave_out_calendar(db: &Db, place: &str) -> Result<()> {
    if place == GOOGLE
        && let Some(mut account) = Account::of(db)
    {
        account.has.calendar = false;
        account.save(db)?;
    } else if place == PLAN
        && let Some(mut plan) = plan::Plan::of(db)
    {
        plan.has.calendar = false;
        plan.store(db)?;
    }
    Ok(())
}

/// Reads what is new for as long as the app runs.
pub async fn run(core: &Core, changed: impl Fn()) {
    drive::clean_up(&core.paths.data);
    loop {
        read_google(core, &changed).await;
        plan::read(core, &changed).await;
        let _ = tokio::time::timeout(EVERY, core.connect.wake.notified()).await;
    }
}

pub async fn read_google(core: &Core, changed: &impl Fn()) {
    let own = &core.connect;
    let _turn = own.turn.lock().await;
    let Some(mut account) = Account::of(&core.db) else { return };
    let last = Mutex::new(Instant::now());
    let tell = |what: &'static str, done: usize, total: usize| {
        set(&own.google_doing, |d| (d.state, d.what, d.done, d.total) = ("reading", what, done, total));
        let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
        if last.elapsed() > Duration::from_millis(500) {
            *last = Instant::now();
            changed();
        }
    };
    let (mut errors, mut new) = (Vec::new(), 0);
    if account.has.mail {
        // The first time can take minutes, later it is over at once
        let is_first = !account.mail_done;
        if is_first {
            tell("mail", account.threads, 0);
        }
        let result = gmail::read(core, &own.google, &mut account, |done| {
            if is_first {
                tell("mail", done, 0)
            }
        });
        match result.await {
            Ok(count) => new += count,
            Err(error) => errors.push(format!("Mail: {error}")),
        }
        if new > 0 {
            core.nudge();
        }
    }
    let is_due = own.files_read.lock().unwrap_or_else(|e| e.into_inner()).is_none_or(|at| at.elapsed() >= FILES_EVERY);
    if account.has.files && is_due {
        match drive::read(core, &own.google, &mut account, |done, total| tell("files", done, total)).await {
            Ok(count) => {
                new += count;
                *own.files_read.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
            }
            Err(error) => errors.push(format!("Drive: {error}")),
        }
    }
    let was = Doing { error: once(errors), ..Default::default() };
    let is_other = own.google_doing.lock().unwrap_or_else(|e| e.into_inner()).clone() != was;
    set(&own.google_doing, |d| {
        // The user may be signing in again right now
        if d.state != "signing-in" {
            *d = if Account::of(&core.db).is_some() { was } else { Doing::default() };
        }
    });
    if new > 0 || is_other {
        changed();
    }
}

/// Being offline or signed out is the same for all of them, so it is said once.
fn once(errors: Vec<String>) -> String {
    let what = |e: &String| e.split_once(": ").map_or(e.clone(), |(_, rest)| rest.to_string());
    match errors.as_slice() {
        [] => String::new(),
        [first, rest @ ..] if rest.iter().all(|e| what(e) == what(first)) && !rest.is_empty() => what(first),
        all => all.join(". "),
    }
}

/// The meetings of the Google account, for the calendar.
pub async fn events(core: &Core, from: i64, to: i64) -> Result<Vec<calendar::Event>> {
    use anyhow::Context;
    let account = Account::of(&core.db).filter(|a| a.has.calendar).context("Connect Google again to see it")?;
    let google = &core.connect.google;
    let place = &google.places.calendar;
    let list = google.json(core, &account, &format!("{place}/users/me/calendarList"), &[("maxResults", "250")]).await?;
    let at = |time: i64| chrono::DateTime::from_timestamp_millis(time).unwrap_or_default().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let (from, to) = (at(from), at(to));
    let mut events = Vec::new();
    for calendar in list["items"].as_array().into_iter().flatten() {
        let id = calendar["id"].as_str().unwrap_or_default();
        // Holidays and birthdays are no meetings
        if calendar["selected"] != true || id.contains("#holiday@") || id.contains("#contacts@") {
            continue;
        }
        let mut url = reqwest::Url::parse(place)?;
        url.path_segments_mut().map_err(|()| anyhow::anyhow!("No address"))?.extend(["calendars", id, "events"]);
        let mut page = String::new();
        loop {
            let mut with = vec![("singleEvents", "true"), ("timeMin", &from), ("timeMax", &to), ("maxResults", "2500")];
            if !page.is_empty() {
                with.push(("pageToken", &page));
            }
            let found = google.json(core, &account, url.as_str(), &with).await?;
            events.extend(found["items"].as_array().into_iter().flatten().filter_map(calendar::from_google));
            page = found["nextPageToken"].as_str().unwrap_or_default().to_string();
            if page.is_empty() {
                break;
            }
        }
    }
    events.sort_by_key(|e| (e.start, e.end));
    Ok(events)
}

/// A conversation by the name Gmail has for it.
fn mail_talk(thread: &str, subject: &str) -> Talk {
    Talk { id: format!("thread:{thread}"), title: subject.into(), app: GMAIL.into(), quiet: true, ..Default::default() }
}

/// Stores a conversation. If it was read from the browser before, this one takes its place.
fn keep_mail(db: &Db, talk: &Talk, messages: &[Message]) -> Result<usize> {
    for from in messages.iter().take(1).flat_map(|m| [m.sender.as_str(), m.person.as_str()]).filter(|f| *f != ME) {
        let old = Talk { id: format!("{}\n{from}", talk.title), app: talk.app.clone(), ..Default::default() };
        match db.stored_as(&old)? {
            // The user doesn't want this one to be read
            Some((_, true)) => return Ok(0),
            Some((id, false)) => db.forget_chat(&id, false)?,
            None => {}
        }
    }
    db.keep(talk, messages)
}

/// The newest mails the way an inbox shows them, for questions about it.
pub fn inbox(db: &Db, most: usize) -> Result<String> {
    let mut out = String::from("Inbox\n");
    let rows: Vec<(String, String, String, i64)> = {
        let db = db.lock();
        let mut query = db.prepare_cached(
            "SELECT m.sender, t.title, m.text, max(m.time) FROM talks t JOIN messages m ON m.chat_id = t.id
             WHERE t.app = ?1 AND m.sender <> ?2 GROUP BY t.id ORDER BY 4 DESC LIMIT 40",
        )?;
        let rows = query.query_map(params![GMAIL, ME], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let now = chrono::Local::now();
    for (from, subject, text, time) in rows {
        let flat: Vec<&str> = text.split_whitespace().take(60).collect();
        let when = crate::recap::when(time, now);
        let row = format!("{from}\n{subject}\n-\n{}\n{when}\n", crate::chat::cut(&flat.join(" "), 260));
        if out.len() + row.len() > most {
            break;
        }
        out.push_str(&row);
    }
    Ok(out)
}

fn forget_file(db: &Db, id: &str) -> Result<()> {
    if id.is_empty() { Ok(()) } else { db.forget_files(&format!("{FILE}{id}.")) }
}

impl Db {
    /// When each document from an account was changed, by its path.
    fn file_times(&self, start: &str) -> Result<HashMap<String, i64>> {
        let db = self.lock();
        let mut query = db.prepare_cached("SELECT path, modified FROM files WHERE substr(path, 1, length(?1)) = ?1")?;
        let rows = query.query_map([start], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn forget_files(&self, start: &str) -> Result<()> {
        let ids: Vec<i64> = {
            let db = self.lock();
            let mut query = db.prepare_cached("SELECT id FROM files WHERE substr(path, 1, length(?1)) = ?1")?;
            query.query_map([start], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        ids.into_iter().try_for_each(|id| self.remove_file(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::Paths;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use serde_json::{Value, json};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    type Asked = Arc<Mutex<Vec<String>>>;

    /// A made-up Google. Gives the status and the answer for what is asked, and notes everything that was asked.
    async fn made_up(answer: impl Fn(&str, &str) -> (u16, Vec<u8>) + Send + Sync + 'static) -> (Places, Asked) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let home = format!("http://{}", listener.local_addr().unwrap());
        let asked = Asked::default();
        let (notes, answer) = (asked.clone(), Arc::new(answer));
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (notes, answer) = (notes.clone(), answer.clone());
                tokio::spawn(async move {
                    let (mut seen, mut part) = (Vec::new(), [0u8; 4096]);
                    let (head, body) = loop {
                        let count = stream.read(&mut part).await.unwrap_or(0);
                        seen.extend_from_slice(&part[..count]);
                        let text = String::from_utf8_lossy(&seen).into_owned();
                        if let Some((head, body)) = text.split_once("\r\n\r\n") {
                            let long = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length: ")?.parse().ok());
                            if body.len() >= long.unwrap_or(0) {
                                break (head.to_string(), body.to_string());
                            }
                        }
                        if count == 0 {
                            return;
                        }
                    };
                    let path = head.split(' ').nth(1).unwrap_or_default().to_string();
                    let token = head.lines().find(|l| l.to_lowercase().starts_with("authorization")).unwrap_or_default();
                    notes.lock().unwrap().push(format!("{path} {body}"));
                    let (status, said) = answer(&path, &format!("{body}{token}"));
                    let top = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", said.len());
                    let _ = stream.write_all(&[top.as_bytes(), &said].concat()).await;
                });
            }
        });
        let at = |path: &str| format!("{home}/{path}");
        let places = Places {
            sign_in: at("sign-in"),
            token: at("token"),
            revoke: at("revoke"),
            mail: at("mail"),
            calendar: at("calendar"),
            files: at("files-of"),
        };
        (places, asked)
    }

    fn core_with(places: Places, data: &std::path::Path) -> Core {
        let core = Core::new(Paths::without_models(data.into())).unwrap();
        let mut core = Arc::into_inner(core).unwrap();
        core.connect.google = Google::new(places);
        core.connect.google.pause = Duration::from_millis(5);
        core.db.save_setting("google client", r#"{"client_id":"made-up","client_secret":"shh"}"#).unwrap();
        core
    }

    const ALL: Wanted = Wanted { mail: true, calendar: true, files: true };

    /// The user says yes on the page, after the browser asked for an icon and someone tried a wrong state.
    fn says_yes(page: &str) -> Result<()> {
        let page = reqwest::Url::parse(page)?;
        let value = |name: &str| page.query_pairs().find(|p| p.0 == name).unwrap().1.into_owned();
        assert_eq!(value("code_challenge_method"), "S256");
        assert!(!value("scope").contains("gmail.modify") && value("scope").contains("gmail.readonly"));
        let (back, state) = (value("redirect_uri"), value("state"));
        tokio::spawn(async move {
            let _ = reqwest::get(format!("{back}/favicon.ico")).await;
            let wrong = reqwest::get(format!("{back}/?code=evil&state=guess")).await.unwrap();
            assert_eq!(wrong.status(), 404);
            let right = reqwest::get(format!("{back}/?state={state}&code=good%2Fcode")).await.unwrap();
            assert!(right.text().await.unwrap().contains("Google is connected"));
        });
        Ok(())
    }

    fn token(scopes: &str) -> Vec<u8> {
        let note = URL_SAFE_NO_PAD.encode(r#"{"email":"dev@falcon.example"}"#);
        json!({ "access_token": "a1", "refresh_token": "r1", "expires_in": 3600, "scope": scopes, "id_token": format!("a.{note}.c") })
            .to_string()
            .into()
    }

    fn mail(id: &str, thread: &str, from: &str, text: &str, time: i64) -> Value {
        json!({ "id": id, "threadId": thread, "labelIds": ["INBOX"], "internalDate": time.to_string(), "payload": {
            "mimeType": "text/plain", "body": { "data": URL_SAFE_NO_PAD.encode(text) },
            "headers": [{ "name": "From", "value": from }, { "name": "Subject", "value": format!("About {thread}") }] } })
    }

    const SCOPES: &str = "openid https://www.googleapis.com/auth/gmail.readonly \
        https://www.googleapis.com/auth/calendar.readonly https://www.googleapis.com/auth/drive.readonly";

    fn google(now: i64) -> impl Fn(&str, &str) -> (u16, Vec<u8>) + Send + Sync + 'static {
        let (busy, later) = (Mutex::new(true), Mutex::new(0));
        move |path, body| {
            let json = |value: Value| (200, value.to_string().into_bytes());
            if path == "/token" {
                return (200, token(SCOPES));
            }
            if path != "/revoke" && !body.contains("Bearer a1") {
                return (401, b"{}".to_vec());
            }
            let place = path.split('?').next().unwrap();
            match place {
                "/mail/profile" => json(json!({ "historyId": "100" })),
                "/mail/threads" if path.contains("pageToken=p2") => json(json!({ "threads": [{ "id": "t2" }] })),
                "/mail/threads" => json(json!({ "threads": [{ "id": "t1" }, { "id": "gone" }], "nextPageToken": "p2" })),
                // Too many questions at first, then it works
                "/mail/threads/t1" if std::mem::take(&mut *busy.lock().unwrap()) => {
                    (403, json!({ "error": { "errors": [{ "reason": "rateLimitExceeded" }] } }).to_string().into())
                }
                "/mail/threads/t1" => {
                    let mut mails = vec![mail("m1", "t1", "Tara Menon <tara@falcon.example>", "Can you send the lease?", now - 5000)];
                    if *later.lock().unwrap() > 1 {
                        mails.push(mail("m3", "t1", "Tara Menon <tara@falcon.example>", "Still waiting for the lease", now));
                    }
                    json(json!({ "id": "t1", "messages": mails }))
                }
                "/mail/threads/t2" => json(json!({ "id": "t2", "messages": [mail("m2", "t2", "Kiran <k@falcon.example>", "Lunch?", now - 9000)] })),
                "/mail/history" => {
                    let mut count = later.lock().unwrap();
                    *count += 1;
                    let news = json!([{ "messagesAdded": [{ "message": { "id": "m3", "threadId": "t1", "labelIds": ["INBOX"] } },
                        { "message": { "id": "ad", "threadId": "t9", "labelIds": ["CATEGORY_PROMOTIONS"] } }] }]);
                    json(if *count > 1 { json!({ "historyId": "120", "history": news }) } else { json!({ "historyId": "100" }) })
                }
                "/files-of/changes/startPageToken" => json(json!({ "startPageToken": "7" })),
                "/files-of/files" => json(json!({ "files": [
                    { "id": "d1", "name": "Lease notes.txt", "mimeType": "text/plain", "modifiedTime": "2026-12-20T10:00:00Z", "size": "30" },
                    { "id": "p1", "name": "beach.jpg", "mimeType": "image/jpeg", "modifiedTime": "2026-12-20T10:00:00Z" },
                    { "id": "locked", "name": "Plan.txt", "mimeType": "text/plain", "modifiedTime": "2026-12-20T10:00:00Z" }] })),
                "/files-of/files/d1" => (200, b"The office lease ends on 28 February 2027.".to_vec()),
                "/files-of/files/locked" => (403, json!({ "error": { "errors": [{ "reason": "cannotDownloadFile" }] } }).to_string().into()),
                "/files-of/changes" => json(json!({ "newStartPageToken": "8", "changes": [{ "fileId": "d1", "removed": true }] })),
                "/calendar/users/me/calendarList" => json(json!({ "items": [
                    { "id": "dev@falcon.example", "selected": true }, { "id": "en#holiday@group", "selected": true }, { "id": "off" }] })),
                "/calendar/calendars/dev@falcon.example/events" => json(json!({ "items": [
                    { "summary": "Call with Tara", "location": "Room 2", "start": { "dateTime": "2026-12-28T10:00:00+05:30" }, "end": { "dateTime": "2026-12-28T10:30:00+05:30" } },
                    { "summary": "Trip", "start": { "date": "2026-12-30" }, "end": { "date": "2027-01-02" } },
                    { "summary": "No thanks", "attendees": [{ "self": true, "responseStatus": "declined" }], "start": { "date": "2026-12-30" }, "end": { "date": "2026-12-31" } }] })),
                "/revoke" => json(json!({})),
                _ => (404, b"{}".to_vec()),
            }
        }
    }

    #[tokio::test]
    async fn reads_an_account_from_the_first_yes_to_the_goodbye() {
        let now = chrono::Utc::now().timestamp_millis();
        let (places, asked) = made_up(google(now)).await;
        let data = tempfile::tempdir().unwrap();
        let core = core_with(places, data.path());
        // Read from the browser before, so it must not be there twice
        let old = Talk { id: "About t1\nTara Menon".into(), title: "About t1".into(), app: GMAIL.into(), quiet: true, ..Default::default() };
        let message = Message { time: now - 5000, sender: "Tara Menon".into(), text: "Can you send the lease?".into(), ..Default::default() };
        core.db.keep(&old, &[message]).unwrap();

        connect_google(&core, ALL, says_yes).await.unwrap();
        let sent = asked.lock().unwrap().iter().find(|a| a.starts_with("/token")).unwrap().clone();
        assert!(sent.contains("code=good%2Fcode") && sent.contains("code_verifier="), "{sent}");
        let account = Account::of(&core.db).unwrap();
        assert_eq!((account.email.as_str(), account.has), ("dev@falcon.example", ALL));

        read_google(&core, &|| ()).await;
        let seen = view(&core).unwrap();
        assert_eq!((seen.google.doing.error.as_str(), seen.google.is_read), ("", true));
        let count = |core: &Core| core.db.known_chats().unwrap().iter().map(|c| c.messages).sum::<i64>();
        assert_eq!((core.db.known_chats().unwrap().len(), count(&core)), (2, 2));
        let hits = core.db.counts().unwrap();
        assert_eq!((hits.files, hits.problems), (1, 1));
        assert!(!data.path().join("reading/d1.txt").exists());
        assert!(page_of(&core.db, "drive:d1.txt").unwrap().ends_with("open?id=d1&authuser=dev%40falcon.example"));
        // The files on this computer are looked through, and what is from Drive stays
        assert!(core.db.stamps().unwrap().is_empty());
        assert!(inbox(&core.db, 3000).unwrap().contains("Tara Menon\nAbout t1\n-\nCan you send the lease?"));

        // Later only what is new is asked for
        core.connect.read_now();
        asked.lock().unwrap().clear();
        read_google(&core, &|| ()).await;
        assert_eq!(count(&core), 3);
        assert_eq!(core.db.file_times(FILE).unwrap().into_keys().collect::<Vec<_>>(), ["drive:locked.txt"]);
        let again = asked.lock().unwrap().clone();
        assert!(!again.iter().any(|a| a.contains("t9") || a.contains("/threads/t2") || a.contains("/files/")), "{again:?}");

        crate::calendar::refresh(&core).await.unwrap();
        let titles: Vec<_> = core.db.events(0, i64::MAX).unwrap().into_iter().map(|e| (e.title, e.all_day, e.place)).collect();
        assert_eq!(titles, [("Call with Tara".into(), false, "Room 2".into()), ("Trip".to_string(), true, String::new())]);

        disconnect_google(&core).await.unwrap();
        assert!(asked.lock().unwrap().iter().any(|a| a.starts_with("/revoke") && a.contains("r1")));
        assert!(core.db.known_chats().unwrap().is_empty() && core.db.file_times(FILE).unwrap().is_empty());
        assert!(core.db.events(0, i64::MAX).unwrap().is_empty() && core.db.setting("google").unwrap().is_empty());
    }

    #[tokio::test]
    async fn takes_only_what_the_user_allowed_and_says_when_it_ends() {
        let ended = Arc::new(Mutex::new(false));
        let over = ended.clone();
        let (places, asked) = made_up(move |path, _| match path {
            "/token" if *over.lock().unwrap() => (400, br#"{"error":"invalid_grant"}"#.to_vec()),
            "/token" => (200, token("https://www.googleapis.com/auth/gmail.readonly")),
            _ => (403, json!({ "error": { "details": [{ "reason": "SERVICE_DISABLED" }] } }).to_string().into()),
        })
        .await;
        let data = tempfile::tempdir().unwrap();
        let core = core_with(places, data.path());
        connect_google(&core, ALL, says_yes).await.unwrap();
        assert_eq!(Account::of(&core.db).unwrap().has, Wanted { mail: true, ..Default::default() });
        assert!(core.db.calendars().unwrap().is_empty());
        let error = |core: &Core| view(core).unwrap().google.doing.error;
        read_google(&core, &|| ()).await;
        assert!(error(&core).contains("still switched off"), "{}", error(&core));
        assert!(!asked.lock().unwrap().iter().any(|a| a.starts_with("/files-of")));

        *ended.lock().unwrap() = true;
        let core = core_with(core.connect.google.places.clone(), data.path());
        read_google(&core, &|| ()).await;
        assert!(error(&core).contains(google::SIGNED_OUT), "{}", error(&core));
    }

    #[tokio::test]
    async fn stops_waiting_when_the_user_does() {
        let (places, _) = made_up(|_, _| (200, token(SCOPES))).await;
        let data = tempfile::tempdir().unwrap();
        let core = core_with(places, data.path());
        let stop = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(view(&core).unwrap().google.doing.state, "signing-in");
            core.connect.google.cancel();
        };
        let (done, ()) = tokio::join!(connect_google(&core, ALL, |_| Ok(())), stop);
        assert_eq!(done.unwrap_err().to_string(), "Stopped");
        assert!(Account::of(&core.db).is_none() && view(&core).unwrap().google.doing.state.is_empty());
        let nothing = connect_google(&core, Wanted::default(), |_| Ok(())).await.unwrap_err().to_string();
        assert!(nothing.contains("at least one"), "{nothing}");
    }
}
