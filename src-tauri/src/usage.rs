//! Counts how often Entopia is used, so it is known if anyone uses it and what breaks. Each installation has a random
//! number instead of a name. What someone asks, reads or writes is never part of it. Nothing is counted or sent before
//! the user was told, and never if they said no.
use crate::core::Core;
use crate::db::Db;
use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::Notify;

/// Can only add counts and read nothing. Builds without it never send anything.
const KEY: Option<&str> = option_env!("ENTOPIA_USAGE_KEY");
const HOST: Option<&str> = option_env!("ENTOPIA_USAGE_HOST");
const IN_EUROPE: &str = "https://eu.i.posthog.com";

const CHOICE: &str = "usage";
const STATE: &str = "usage state";
const EVERY: Duration = Duration::from_secs(20 * 60);
/// Someone without internet for longer than this is not counted for the days before
const MOST_DAYS: usize = 30;
const MOST_CRASHES: usize = 20;

static STATE_LOCK: Mutex<()> = Mutex::new(());
static WAKE: Notify = Notify::const_new();

/// What can be counted. There is no way to add any text to it.
#[derive(Clone, Copy, Debug)]
pub enum Used {
    Opened,
    Question,
    Web,
    Website,
    Reply,
    Drawer,
    Voice,
    ChatsRead,
    Failed,
}

impl Used {
    fn name(self) -> &'static str {
        match self {
            Used::Opened => "opened",
            Used::Question => "questions",
            Used::Web => "web_answers",
            Used::Website => "website_tasks",
            Used::Reply => "replies",
            Used::Drawer => "drawer",
            Used::Voice => "voice",
            Used::ChatsRead => "chats_read",
            Used::Failed => "failed",
        }
    }
}

type Counts = BTreeMap<String, u32>;

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
struct State {
    /// Random, and gone when they say no
    id: String,
    installed: bool,
    set_up: bool,
    /// The last day it was told that the app runs
    ran: String,
    /// What was used on which day and not sent yet
    days: BTreeMap<String, Counts>,
}

fn key() -> Option<&'static str> {
    KEY.filter(|k| !k.is_empty())
}

fn is_on(db: &Db) -> bool {
    db.setting(CHOICE).is_ok_and(|s| s == "on")
}

/// "ask" until the user was told. Nothing if this build can't send anything.
pub fn choice(db: &Db) -> Option<&'static str> {
    key()?;
    Some(match db.setting(CHOICE).unwrap_or_default().as_str() {
        "on" => "on",
        "off" => "off",
        _ => "ask",
    })
}

fn lock() -> MutexGuard<'static, ()> {
    STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn state(db: &Db) -> Result<State> {
    Ok(serde_json::from_str(&db.setting(STATE)?).unwrap_or_default())
}

fn save(db: &Db, state: &State) -> Result<()> {
    db.save_setting(STATE, &serde_json::to_string(state)?)
}

pub fn choose(db: &Db, on: bool) -> Result<()> {
    let _one = lock();
    db.save_setting(CHOICE, if on { "on" } else { "off" })?;
    if !on {
        let old = state(db)?;
        // Without these two, saying yes again later would look like another installation
        save(db, &State { installed: old.installed, set_up: old.set_up, ..Default::default() })?;
    }
    WAKE.notify_one();
    Ok(())
}

/// Never gets in the way of what is being counted.
pub fn count(db: &Db, what: Used) {
    if key().is_some() {
        let _ = add(db, what, Utc::now());
    }
}

fn day_of(time: DateTime<Utc>) -> String {
    time.format("%Y-%m-%d").to_string()
}

fn add(db: &Db, what: Used, now: DateTime<Utc>) -> Result<()> {
    let _one = lock();
    if !is_on(db) {
        return Ok(());
    }
    let mut state = state(db)?;
    let count = state.days.entry(day_of(now)).or_default().entry(what.name().into()).or_default();
    *count = count.saturating_add(1);
    while state.days.len() > MOST_DAYS {
        state.days.pop_first();
    }
    save(db, &state)
}

fn crashes(data: &Path) -> PathBuf {
    data.join("crashes.txt")
}

/// Notes the version and the line of our code that broke. What went wrong there could name a file, so it is left out.
pub fn watch_crashes(data: &Path) {
    if key().is_none() {
        return;
    }
    let file = crashes(data);
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |broke| {
        if let Some(place) = broke.location()
            && std::fs::metadata(&file).map_or(0, |f| f.len()) < 4000
            && let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&file)
        {
            let _ = writeln!(file, "{} {}", env!("CARGO_PKG_VERSION"), line_of(place.file(), place.line()));
        }
        usual(broke);
    }));
}

fn line_of(file: &str, line: u32) -> String {
    // The folders before it are those of the computer it was built on
    format!("{}:{line}", file.rsplit(['/', '\\']).next().unwrap_or_default())
}

/// Sends the counts now and then for as long as the app runs.
pub async fn run(core: &Core) {
    // A version that is still being worked on only counts if it has a place of its own for that
    let Some(key) = key().filter(|_| !cfg!(debug_assertions) || HOST.is_some()) else { return };
    let Ok(http) = reqwest::Client::builder().timeout(Duration::from_secs(20)).build() else { return };
    let host = HOST.filter(|h| !h.is_empty()).unwrap_or(IN_EUROPE);
    tokio::time::sleep(Duration::from_secs(30)).await;
    loop {
        if let Err(error) = send(&core.db, &core.paths.data, &http, host, key, Utc::now()).await {
            eprintln!("The counts were not sent: {error:#}");
        }
        let _ = tokio::time::timeout(EVERY, WAKE.notified()).await;
    }
}

async fn send(db: &Db, data: &Path, http: &reqwest::Client, host: &str, key: &str, now: DateTime<Utc>) -> Result<()> {
    if !is_on(db) {
        let _ = std::fs::remove_file(crashes(data));
        return Ok(());
    }
    let is_set_up = !db.setting(crate::SET_UP)?.is_empty();
    // They are taken out first, because more can be counted while these are on their way
    let taken = {
        let _one = lock();
        let mut state = state(db)?;
        if state.id.is_empty() {
            state.id = new_id()?;
        }
        let taken = state.clone();
        state.days.clear();
        save(db, &state)?;
        taken
    };
    let broken = std::fs::read_to_string(crashes(data)).unwrap_or_default();
    let events = events(&taken, &broken, is_set_up, now);
    if events.is_empty() {
        return Ok(());
    }
    let body = json!({ "api_key": key, "batch": events });
    let sent = http.post(format!("{host}/batch/")).json(&body).send().await.and_then(|a| a.error_for_status());
    let _one = lock();
    // They may have said no in the meantime
    let mut state = state(db)?;
    if !is_on(db) || state.id != taken.id {
        return Ok(());
    }
    match sent {
        Ok(_) => {
            let _ = std::fs::remove_file(crashes(data));
            state.installed = true;
            state.set_up |= is_set_up;
            state.ran = day_of(now);
            save(db, &state)
        }
        Err(error) => {
            for (day, counts) in taken.days {
                let kept = state.days.entry(day).or_default();
                for (what, count) in counts {
                    let sum = kept.entry(what).or_default();
                    *sum = sum.saturating_add(count);
                }
            }
            save(db, &state)?;
            Err(error.without_url().into())
        }
    }
}

fn new_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("No random numbers ({e})"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Everything that is sent, and nothing else is.
fn events(state: &State, broken: &str, is_set_up: bool, now: DateTime<Utc>) -> Vec<Value> {
    let today = day_of(now);
    let mut events = Vec::new();
    let mut tell = |name: &str, day: &str, more: Value| {
        let mut about = json!({
            "distinct_id": state.id,
            "version": env!("CARGO_PKG_VERSION"),
            "system": if cfg!(target_os = "macos") { "Mac" } else { "Windows" },
            "from_store": crate::store::is_store(),
            // No profile of anyone, and neither their address nor where they are
            "$process_person_profile": false,
            "$geoip_disable": true,
            "$ip": "0.0.0.0",
        });
        if let (Value::Object(about), Value::Object(more)) = (&mut about, more) {
            about.extend(more);
        }
        let time = if day == today { now.to_rfc3339_opts(SecondsFormat::Secs, true) } else { format!("{day}T12:00:00Z") };
        events.push(json!({ "event": name, "properties": about, "timestamp": time }));
    };
    if !state.installed {
        tell("installed", &today, json!({}));
    }
    if is_set_up && !state.set_up {
        tell("set up", &today, json!({}));
    }
    if state.ran != today {
        tell("running", &today, json!({}));
    }
    for (day, counts) in &state.days {
        tell("used", day, json!(counts));
    }
    let mut places = BTreeMap::<&str, u32>::new();
    for line in broken.lines().filter(|l| !l.is_empty()) {
        *places.entry(line).or_default() += 1;
    }
    for (line, times) in places.into_iter().take(MOST_CRASHES) {
        let (version, place) = line.split_once(' ').unwrap_or(("", line));
        tell("crashed", &today, json!({ "version": version, "place": place, "times": times }));
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn db() -> (tempfile::TempDir, Db) {
        let place = tempfile::tempdir().unwrap();
        let db = Db::open(&place.path().join("index.db"), &crate::lock::Key::for_tests()).unwrap();
        (place, db)
    }

    fn at(time: &str) -> DateTime<Utc> {
        time.parse().unwrap()
    }

    /// Takes one request, answers with the status and hands over what came.
    async fn server(status: &'static str) -> (String, tokio::task::JoinHandle<Value>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        let came = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut got = Vec::new();
            let body = loop {
                let mut part = [0u8; 4096];
                let size = socket.read(&mut part).await.unwrap();
                got.extend_from_slice(&part[..size]);
                let text = String::from_utf8_lossy(&got).into_owned();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    assert!(head.starts_with("POST /batch/ "));
                    if let Ok(body) = serde_json::from_str::<Value>(body) {
                        break body;
                    }
                }
            };
            let answer = format!("HTTP/1.1 {status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}");
            socket.write_all(answer.as_bytes()).await.unwrap();
            body
        });
        (host, came)
    }

    fn names(body: &Value) -> Vec<&str> {
        body["batch"].as_array().unwrap().iter().map(|e| e["event"].as_str().unwrap()).collect()
    }

    #[tokio::test]
    async fn nothing_is_counted_before_a_yes() {
        let (place, db) = db();
        let now = at("2027-01-05T10:00:00Z");
        let http = reqwest::Client::new();
        let crash = crashes(place.path());
        for no in [None, Some(false)] {
            if let Some(on) = no {
                choose(&db, on).unwrap();
            }
            std::fs::write(&crash, "0.5.0 chat.rs:12\n").unwrap();
            add(&db, Used::Question, now).unwrap();
            assert!(state(&db).unwrap().days.is_empty());
            // Nobody listens there, so an attempt would be an error
            send(&db, place.path(), &http, "http://127.0.0.1:1", "key", now).await.unwrap();
            assert!(state(&db).unwrap().id.is_empty());
            assert!(!crash.exists());
        }
    }

    #[tokio::test]
    async fn counts_arrive_once() {
        let (place, db) = db();
        let http = reqwest::Client::new();
        choose(&db, true).unwrap();
        db.save_setting(crate::SET_UP, "yes").unwrap();
        add(&db, Used::Voice, at("2027-01-04T22:00:00Z")).unwrap();
        let now = at("2027-01-05T10:00:00Z");
        add(&db, Used::Question, now).unwrap();
        add(&db, Used::Question, now).unwrap();
        std::fs::write(crashes(place.path()), "0.5.0 chat.rs:12\n0.5.0 chat.rs:12\n").unwrap();

        // A failure loses nothing
        let (host, came) = server("503 Busy").await;
        assert!(send(&db, place.path(), &http, &host, "key", now).await.is_err());
        came.await.unwrap();
        add(&db, Used::Question, now).unwrap();

        let (host, came) = server("200 OK").await;
        send(&db, place.path(), &http, &host, "key", now).await.unwrap();
        let body = came.await.unwrap();
        assert_eq!(body["api_key"], "key");
        assert_eq!(names(&body), ["installed", "set up", "running", "used", "used", "crashed"]);
        let batch = body["batch"].as_array().unwrap();
        assert_eq!(batch[3]["properties"]["voice"], 1);
        assert_eq!(batch[3]["timestamp"], "2027-01-04T12:00:00Z");
        assert_eq!(batch[4]["properties"]["questions"], 3);
        assert_eq!(batch[4]["timestamp"], "2027-01-05T10:00:00Z");
        assert_eq!(batch[5]["properties"]["place"], "chat.rs:12");
        assert_eq!(batch[5]["properties"]["times"], 2);
        let id = batch[0]["properties"]["distinct_id"].as_str().unwrap().to_string();
        assert_eq!(id.len(), 32);

        // Nothing new, so nothing goes out
        send(&db, place.path(), &http, "http://127.0.0.1:1", "key", now).await.unwrap();
        // The next day it is the same installation
        let (host, came) = server("200 OK").await;
        send(&db, place.path(), &http, &host, "key", at("2027-01-06T08:00:00Z")).await.unwrap();
        let body = came.await.unwrap();
        assert_eq!(names(&body), ["running"]);
        assert_eq!(body["batch"][0]["properties"]["distinct_id"], id.as_str());

        // The number is gone after a no, and a later yes is no second installation
        choose(&db, false).unwrap();
        assert!(state(&db).unwrap().id.is_empty());
        choose(&db, true).unwrap();
        let (host, came) = server("200 OK").await;
        send(&db, place.path(), &http, &host, "key", at("2027-01-06T09:00:00Z")).await.unwrap();
        assert_eq!(names(&came.await.unwrap()), ["running"]);
        assert_ne!(state(&db).unwrap().id, id);
    }

    /// If this fails, the privacy page has to say more too.
    #[test]
    fn only_what_the_privacy_page_says_is_sent() {
        let counts = Counts::from([("questions".to_string(), 1)]);
        let state = State { id: "ab".into(), days: [("2027-01-05".to_string(), counts)].into(), ..Default::default() };
        let known = [
            "distinct_id", "version", "system", "from_store", "$process_person_profile", "$geoip_disable", "$ip",
            "questions", "place", "times",
        ];
        for event in events(&state, "0.5.0 chat.rs:12", true, at("2027-01-05T10:00:00Z")) {
            for name in event["properties"].as_object().unwrap().keys() {
                assert!(known.contains(&name.as_str()), "{name}");
            }
        }
    }

    #[test]
    fn a_place_has_no_folders() {
        assert_eq!(line_of(r"C:\Users\Riya\code\src\chat.rs", 7), "chat.rs:7");
        assert_eq!(line_of("/home/riya/code/src/chat.rs", 7), "chat.rs:7");
    }
}
