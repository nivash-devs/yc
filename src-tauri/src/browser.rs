//! Entopia for Chrome. The extension in the browser looks things up on the web and uses a page without the user's mouse.
//! It talks to the app over this computer only. A web page can't get in, because the browser says who is calling, and
//! another program can't either, because both sides prove that they know a key the user agreed to.
use crate::core::Core;
use crate::db::Hit;
use crate::extract;
use crate::lock::new_key;
use crate::search::{self, words};
use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use crate::chat::Turn;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

/// Another program can have the first one
pub const PORTS: [u16; 3] = [47615, 47616, 47617];
/// Comes from the key in extension/manifest.json. The one from the Chrome Web Store has to use the same key.
const EXTENSION: &str = "bbpmpabmckhpkgpeegkbkhpephmaciap";
const KEYS: &str = "browsers";
/// A browser stops an extension that is quiet for 30 seconds
const BEAT: Duration = Duration::from_secs(20);
const TO_AGREE: Duration = Duration::from_secs(180);
const LARGEST: usize = 6 << 20;
/// Passages from the web handed to the model
const PAGES: usize = 3;
pub const LETTERS: usize = 1000;

type Socket = tokio_tungstenite::WebSocketStream<TcpStream>;

/// A browser the user connected.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Known {
    /// Which key it is, without giving it away
    id: String,
    key: String,
    name: String,
}

struct Link {
    number: u64,
    name: String,
    /// If the user let it use websites
    may_use_sites: bool,
    used: Instant,
    send: mpsc::UnboundedSender<Value>,
}

/// A browser that wants to be connected.
struct Asking {
    number: u64,
    code: String,
    name: String,
    answer: oneshot::Sender<bool>,
}

#[derive(Default)]
pub struct Browser {
    links: Mutex<Vec<Link>>,
    asking: Mutex<Option<Asking>>,
    waits: Mutex<HashMap<u64, (u64, oneshot::Sender<Value>)>>,
    next: AtomicU64,
    /// The user took a browser away
    dropped: Notify,
    /// The other AIs may not use it anymore
    tools_dropped: Notify,
    /// The tab it worked in last, so "now go to the docs" means that one
    last: Mutex<Option<(Tab, Instant)>>,
}

/// What the app shows about it.
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// Browsers that are connected and running
    pub open: Vec<String>,
    /// Browsers the user agreed to, also closed ones
    pub known: Vec<String>,
    pub may_use_sites: bool,
    /// Looks on the web by itself
    pub by_itself: bool,
    /// A browser that asks to be let in, with the number it shows
    pub asking: Option<(String, String)>,
}

/// One thing on a page, the way the extension tells it.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Item {
    pub kind: String,
    pub name: String,
    pub id: String,
    pub state: String,
    pub secret: bool,
    pub at: i32,
}

/// A tab in one of the browsers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tab {
    link: u64,
    id: i64,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Page {
    #[serde(skip)]
    pub at: Tab,
    tab: i64,
    /// What went wrong with the last step
    pub problem: String,
    pub title: String,
    pub url: String,
    pub items: Vec<Item>,
    pub more: bool,
    /// Why nothing can be done there before a person did something
    pub gate: String,
    /// Where the site's own search goes, with {q} for the words
    pub search: String,
}

impl Tab {
    pub fn link(self) -> u64 {
        self.link
    }

    pub fn id(self) -> i64 {
        self.id
    }

    pub fn new(link: u64, id: i64) -> Self {
        Self { link, id }
    }
}

/// Something a search brought up.
#[derive(Clone, Debug, Default)]
pub struct Result_ {
    pub url: String,
    pub title: String,
    pub about: String,
}

pub const NOT_CONNECTED: &str = "That needs Entopia for Chrome. You can add it under Apps, or open your browser if it's there already";

fn lock<T>(what: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

fn known(core: &Core) -> Vec<Known> {
    core.db.setting(KEYS).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn save(core: &Core, all: &[Known]) -> Result<()> {
    core.db.save_setting(KEYS, &serde_json::to_string(all)?)
}

pub fn view(core: &Core) -> View {
    let links = lock(&core.browser.links);
    View {
        open: links.iter().map(|l| l.name.clone()).collect(),
        known: known(core).into_iter().map(|k| k.name).collect(),
        may_use_sites: links.iter().any(|l| l.may_use_sites),
        by_itself: core.db.setting("web").is_ok_and(|s| s != "off"),
        asking: lock(&core.browser.asking).as_ref().map(|a| (a.name.clone(), a.code.clone())),
    }
}

/// The user looked at the number and decided.
pub fn agree(core: &Core, code: &str, yes: bool) {
    let mut asking = lock(&core.browser.asking);
    // It can have changed while the user was looking
    if asking.as_ref().is_some_and(|a| a.code == code)
        && let Some(asked) = asking.take()
    {
        let _ = asked.answer.send(yes);
    }
}

pub fn disconnect(core: &Core) -> Result<()> {
    save(core, &[])?;
    lock(&core.browser.links).clear();
    core.browser.dropped.notify_waiters();
    Ok(())
}

impl Browser {
    /// The browser that may use websites, the one the user had in front last. `name` is the one they want, if they said one.
    pub fn ready(&self, name: Option<&str>) -> Option<u64> {
        let links = lock(&self.links);
        let fitting = links.iter().filter(|l| l.may_use_sites && name.is_none_or(|n| n == l.name));
        fitting.max_by_key(|l| l.used).map(|l| l.number)
    }

    pub fn drop_tools(&self) {
        self.tools_dropped.notify_waiters();
    }

    pub async fn tools_dropped(&self) {
        self.tools_dropped.notified().await;
    }

    pub fn keep(&self, tab: Option<Tab>) {
        *lock(&self.last) = tab.map(|t| (t, Instant::now()));
    }

    pub fn last(&self, within: Duration) -> Option<Tab> {
        lock(&self.last).filter(|(_, at)| at.elapsed() < within).map(|(tab, _)| tab)
    }

    /// Asks the browser to do something and waits for what came of it.
    async fn call(&self, link: u64, what: &str, mut with: Value, patience: Duration) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (send, answer) = oneshot::channel();
        {
            let links = lock(&self.links);
            let link = links.iter().find(|l| l.number == link).context("The browser was closed")?;
            lock(&self.waits).insert(id, (link.number, send));
            with["type"] = "do".into();
            with["id"] = id.into();
            with["what"] = what.into();
            let _ = link.send.send(with);
        }
        let answer = tokio::time::timeout(patience, answer).await;
        lock(&self.waits).remove(&id);
        let answer = answer.context("The browser took too long")?.context("The browser was closed")?;
        match answer["error"].as_str() {
            Some(error) => bail!("{}", crate::chat::cut(error, 200)),
            None => Ok(answer["result"].clone()),
        }
    }

    fn leave(&self, number: u64) {
        lock(&self.links).retain(|l| l.number != number);
        // Whoever still waits for this browser hears about it
        lock(&self.waits).retain(|_, (link, _)| *link != number);
        let mut asking = lock(&self.asking);
        if asking.as_ref().is_some_and(|a| a.number == number) {
            *asking = None;
        }
    }
}

/// HMAC, so the key itself never has to be sent again.
pub fn proof(key: &str, side: &str, theirs: &str, ours: &str) -> String {
    let mut block = [0u8; 64];
    let key = key.as_bytes();
    match key.len() {
        0..=64 => block[..key.len()].copy_from_slice(key),
        _ => block[..32].copy_from_slice(&Sha256::digest(key)),
    }
    let pad = |with: u8| block.map(|b| b ^ with);
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(format!("{side}|{theirs}|{ours}")).finalize();
    hex(&Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn id_of(key: &str) -> String {
    hex(&Sha256::digest(format!("id|{key}")))[..16].to_string()
}

/// Says nothing about where they differ.
pub fn is_same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |all, (a, b)| all | (a ^ b)) == 0
}

/// Listens as long as the app runs.
pub async fn run(core: &Arc<Core>, changed: impl Fn() + Clone + Send + Sync + 'static) {
    let mut listener = None;
    for port in PORTS {
        if let Ok(found) = TcpListener::bind(("127.0.0.1", port)).await {
            listener = Some(found);
            break;
        }
    }
    let Some(listener) = listener else { return eprintln!("No port is free for the browser") };
    // A page in the browser could try to open very many
    let seats = Arc::new(tokio::sync::Semaphore::new(12));
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        };
        let Ok(seat) = seats.clone().try_acquire_owned() else { continue };
        let (core, changed) = (core.clone(), changed.clone());
        tauri::async_runtime::spawn(async move {
            let _seat = seat;
            let number = core.browser.next.fetch_add(1, Ordering::SeqCst) + 1;
            if let Err(error) = talk(&core, stream, number, &changed).await {
                eprintln!("The browser left: {error:#}");
            }
            core.browser.leave(number);
            changed();
        });
    }
}

/// Only the extension may call. The browser fills in the origin itself, a page can't change that.
#[allow(clippy::result_large_err)]
fn may_come_in(request: &Request, response: Response) -> std::result::Result<Response, ErrorResponse> {
    let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let is_here = PORTS.iter().any(|port| header("host") == format!("127.0.0.1:{port}"));
    // Programs on this computer have a door of their own. A browser always says which page it is, so no page gets in there
    let is_tools = request.uri().path() == crate::tools::DOOR && request.headers().get("origin").is_none();
    if is_here && (is_tools || header("origin") == format!("chrome-extension://{EXTENSION}")) {
        return Ok(response);
    }
    let mut refused = ErrorResponse::new(None);
    *refused.status_mut() = StatusCode::FORBIDDEN;
    Err(refused)
}

pub async fn say(socket: &mut Socket, what: Value) -> Result<()> {
    Ok(socket.send(Message::text(what.to_string())).await?)
}

pub async fn hear(socket: &mut Socket) -> Result<Value> {
    loop {
        match socket.next().await.context("closed")?? {
            Message::Text(text) => return Ok(serde_json::from_str(&text)?),
            Message::Close(_) => bail!("closed"),
            _ => {}
        }
    }
}

pub async fn hear_soon(socket: &mut Socket) -> Result<Value> {
    tokio::time::timeout(Duration::from_secs(10), hear(socket)).await?
}

async fn talk(core: &Arc<Core>, stream: TcpStream, number: u64, changed: &(impl Fn() + Sync)) -> Result<()> {
    let limits = WebSocketConfig::default().max_message_size(Some(LARGEST)).max_frame_size(Some(LARGEST));
    let mut is_tools = false;
    #[allow(clippy::result_large_err)]
    let door = |request: &Request, response: Response| {
        is_tools = request.headers().get("origin").is_none();
        may_come_in(request, response)
    };
    let coming = tokio_tungstenite::accept_hdr_async_with_config(stream, door, Some(limits));
    let mut socket = tokio::time::timeout(Duration::from_secs(5), coming).await??;
    if is_tools {
        return crate::tools::talk(core, socket).await;
    }
    let first = hear_soon(&mut socket).await?;
    let text = |name: &str| first[name].as_str().unwrap_or_default().to_string();
    let name = crate::chat::cut(&text("name"), 40).to_string();
    let friend = match first["type"].as_str() {
        Some("hello") => {
            let Some(friend) = known(core).into_iter().find(|k| k.id == text("key")) else {
                return say(&mut socket, json!({ "type": "unknown" })).await;
            };
            let ours = new_key()?;
            let theirs = text("nonce");
            let shown = proof(&friend.key, "app", &theirs, &ours);
            say(&mut socket, json!({ "type": "challenge", "nonce": ours, "proof": shown })).await?;
            let answer = hear_soon(&mut socket).await?;
            if !is_same(answer["proof"].as_str().unwrap_or_default(), &proof(&friend.key, "browser", &theirs, &ours)) {
                bail!("wrong key");
            }
            friend
        }
        Some("pair") => {
            let (key, code) = (text("key"), text("code"));
            let is_fine = key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit());
            if !is_fine || code.len() != 4 || !code.bytes().all(|b| b.is_ascii_digit()) {
                bail!("not a real request");
            }
            let (answer, agreed) = oneshot::channel();
            *lock(&core.browser.asking) = Some(Asking { number, code, name: name.clone(), answer });
            changed();
            let agreed = tokio::select! {
                agreed = agreed => agreed.unwrap_or(false),
                _ = tokio::time::sleep(TO_AGREE) => false,
                // Closed on the other side. It says nothing else while it waits
                gone = hear(&mut socket) => return gone.map(|_| ()),
            };
            if !agreed {
                return say(&mut socket, json!({ "type": "refused" })).await;
            }
            let friend = Known { id: id_of(&key), key, name: name.clone() };
            let mut all = known(core);
            // The same browser again, set up from new
            all.retain(|k| k.name != friend.name);
            all.push(friend.clone());
            save(core, &all)?;
            friend
        }
        _ => bail!("not a real request"),
    };
    say(&mut socket, json!({ "type": "ready" })).await?;
    let (send, mut orders) = mpsc::unbounded_channel();
    let may_use_sites = first["sites"].as_bool().unwrap_or(false);
    lock(&core.browser.links).push(Link {
        number,
        name: friend.name.clone(),
        may_use_sites,
        used: Instant::now(),
        send: send.clone(),
    });
    changed();
    let mut beat = tokio::time::interval(BEAT);
    let mut answering: Option<tauri::async_runtime::JoinHandle<()>> = None;
    let mut waking = core.engine.waking();
    waking.mark_changed();
    let gone = core.browser.dropped.notified();
    tokio::pin!(gone);
    let end = loop {
        tokio::select! {
            order = orders.recv() => {
                let Some(order) = order else { break Ok(()) };
                if let Err(error) = say(&mut socket, order).await { break Err(error) }
            }
            Ok(()) = waking.changed() => {
                let now = waking.borrow_and_update().map(|w| w.told());
                if let Err(error) = say(&mut socket, json!({ "type": "waking", "waking": now })).await { break Err(error) }
            }
            _ = beat.tick() => {
                if let Err(error) = say(&mut socket, json!({ "type": "beat" })).await { break Err(error) }
            }
            _ = &mut gone => {
                let _ = say(&mut socket, json!({ "type": "unknown" })).await;
                break Ok(());
            }
            heard = hear(&mut socket) => {
                let heard = match heard { Ok(heard) => heard, Err(_) => break Ok(()) };
                match heard["type"].as_str() {
                    Some("did") => {
                        let wait = heard["id"].as_u64().and_then(|id| {
                            let mut waits = lock(&core.browser.waits);
                            // Only from the browser that was asked
                            if waits.get(&id).is_some_and(|w| w.0 == number) { waits.remove(&id) } else { None }
                        });
                        if let Some((_, wait)) = wait { let _ = wait.send(heard); }
                    }
                    Some("state") => {
                        for link in lock(&core.browser.links).iter_mut().filter(|l| l.number == number) {
                            link.may_use_sites = heard["sites"].as_bool().unwrap_or(link.may_use_sites);
                            link.used = Instant::now();
                        }
                        changed();
                    }
                    Some("ask") => {
                        if let Some(old) = answering.take() { old.abort(); }
                        let (core, send) = (core.clone(), send.clone());
                        answering = Some(tauri::async_runtime::spawn(async move { answer(&core, heard, number, &send).await }));
                    }
                    // The panel just opened, so a question comes soon. Loading takes longer than answering
                    Some("soon") => {
                        waking.mark_changed();
                        if !core.is_awake() { read_ahead_later(core) }
                    }
                    Some("stop") => if let Some(old) = answering.take() { old.abort(); },
                    _ => {}
                }
            }
        }
    };
    if let Some(old) = answering {
        old.abort();
    }
    end
}

/// A question from the panel beside a page, about that page or for the web.
async fn answer(core: &Arc<Core>, asked: Value, link: u64, send: &mpsc::UnboundedSender<Value>) {
    let id = asked["id"].clone();
    let tell = |what: Value| {
        let mut what = what;
        what["type"] = "answer".into();
        what["id"] = id.clone();
        let _ = send.send(what);
    };
    let done = write(core, &asked, link, &tell).await;
    match done {
        Ok(()) => tell(json!({ "done": true })),
        Err(error) => tell(json!({ "done": true, "error": error.to_string() })),
    }
}

async fn write(core: &Arc<Core>, asked: &Value, link: u64, tell: &(impl Fn(Value) + Sync)) -> Result<()> {
    let question = crate::chat::cut(asked["question"].as_str().unwrap_or_default().trim(), 2000).to_string();
    if question.is_empty() {
        bail!("Ask something first");
    }
    crate::usage::count(&core.db, crate::usage::Used::Question);
    let _busy = core.start_asking();
    let history: Vec<Turn> = asked["before"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let text = |name: &str| crate::chat::cut(t[name].as_str().unwrap_or_default(), 1200).to_string();
            Turn { question: text("question"), answer: text("answer"), ..Turn::default() }
        })
        .collect();
    let page = &asked["page"];
    let today = chrono::Local::now().format("%A, %-d %B %Y").to_string();
    let doing = |what: &str| tell(json!({ "doing": what }));
    if let Some(text) = crate::look_up::clock(&question, chrono::Utc::now()) {
        tell(json!({ "text": text }));
        return Ok(());
    }
    match place(core, &question, page) {
        Place::Errand(is_here) => {
            doing(if is_here { "Looking at the page" } else { "Opening the page" });
            let here = page["tab"].as_i64().filter(|_| is_here).map(|id| Tab { link, id });
            let came = crate::errand::run(core, &question, here, &doing).await?;
            tell(json!({ "text": came.text }));
            let list: Vec<Value> = came.from.iter().map(|(url, title)| json!({ "name": title, "url": if is_web(url) { url.as_str() } else { "" } })).collect();
            tell(json!({ "sources": list }));
            read_ahead_later(core);
            return Ok(());
        }
        Place::Web => {}
        Place::Page => {
            doing("Reading this page");
            let mut sources = vec![from_page(page, &question).context("There is no text on this page that I can read")?];
            // "Does this job fit me" needs the user's own files too
            let is_mine = words(&question).iter().any(|w| ["my", "me", "i", "im", "mine", "our", "we"].contains(&w.as_str()));
            if is_mine {
                sources.extend(search::find(core, &question).await?.into_iter().take(2));
            }
            let prepared = crate::chat::prepare_from(core, &history, &question, &today, sources.clone())?;
            if !core.is_awake() {
                doing("Waking up the AI");
                core.wake().await?;
            }
            let mut text = String::new();
            // What isn't on the page can still be on the web, so that is not said yet
            let may_look = may_look(core, &question) && !is_about_page(&question);
            const MISSED: &str = "I couldn't find that there";
            let is_missed = |text: &str| may_look && text.trim().starts_with(MISSED);
            let mut sent = 0;
            crate::chat::reply_from_pages(core, &prepared, |more| {
                text.push_str(more);
                if !is_missed(&text) && !(may_look && MISSED.starts_with(text.trim())) {
                    tell(json!({ "text": text[sent..] }));
                    sent = text.len();
                }
            })
            .await?;
            if !is_missed(&text) {
                if sent < text.len() {
                    tell(json!({ "text": text[sent..] }));
                }
                tell(json!({ "sources": as_list(&sources) }));
                return Ok(());
            }
            doing("It isn't on this page, so I look on the web");
        }
    }
    use crate::look_up::{self, News};
    look_up::answer(core, &history, &question, &today, &|news| {
        tell(match news {
            News::Doing(text) => json!({ "doing": text }),
            News::Sources(sources) => json!({ "sources": as_list(sources) }),
            News::Text(text) => json!({ "text": text }),
        })
    })
    .await?;
    read_ahead_later(core);
    Ok(())
}

fn as_list(sources: &[Hit]) -> Vec<Value> {
    sources.iter().map(|s| json!({ "name": s.name, "url": if is_web(&s.path) { s.path.as_str() } else { "" } })).collect()
}

/// Reads the rules for all it can be asked next, which takes a few seconds once and nothing after that.
fn read_ahead_later(core: &Arc<Core>) {
    let core = core.clone();
    tauri::async_runtime::spawn(async move {
        crate::errand::read_ahead(&core).await?;
        core.read_ahead().await
    });
}

#[derive(Debug, PartialEq)]
enum Place {
    /// The page the user has open
    Page,
    Web,
    /// Something to do, on the page that is open or wherever they say
    Errand(bool),
}

fn may_look(core: &Core, question: &str) -> bool {
    crate::web::is_on(core) && !crate::web::is_personal(question)
}

/// Where a question from the panel goes. The page is only there if the user left it switched on.
fn place(core: &Core, question: &str, page: &Value) -> Place {
    let text = page["text"].as_str().unwrap_or_default();
    // "Play a song on YouTube" is something to do, whichever page is open beside it
    if crate::errand::is_errand(question) {
        return Place::Errand(false);
    }
    let has_page = !text.trim().is_empty();
    if page["tab"].as_i64().is_some() && host_of(page["url"].as_str().unwrap_or_default()).is_some() && crate::errand::is_for_page(question) {
        return Place::Errand(true);
    }
    if !has_page {
        return Place::Web;
    }
    if is_about_page(question) || crate::chat::is_writing(question) || crate::chat::search_words(question).is_none() && !may_look(core, question) {
        return Place::Page;
    }
    if crate::chat::search_words(question).is_some() {
        return Place::Web;
    }
    let title = page["title"].as_str().unwrap_or_default();
    let is_there = crate::errand::says_it(title, text, question);
    let could_be = crate::errand::could_say(&format!("{title}\n{text}"), question);
    if is_there || could_be && !crate::web::is_public(question) { Place::Page } else { Place::Web }
}

/// "What does this cost" is about what the user looks at.
fn is_about_page(question: &str) -> bool {
    const HERE: &[&str] = &[
        "this", "here", "page", "article", "site", "it", "these", "video", "summarize", "summarise", "summary", "tldr", "gist", "above", "below",
        "author", "comments", "reviews",
    ];
    let mut said = words(question);
    // "What time is it in Oslo" and "is it raining there" are about no page
    let is_empty_word = said.windows(2).any(|w| w[0] == "is" && w[1] == "it")
        && said.iter().any(|w| ["time", "day", "date", "raining", "snowing", "sunny", "hot", "cold", "warm", "true"].contains(&w.as_str()));
    if is_empty_word {
        said.retain(|w| w != "it");
    }
    HERE.iter().any(|w| said.iter().any(|s| s == w)) || question.to_lowercase().contains("sum up")
}

fn from_page(page: &Value, question: &str) -> Option<Hit> {
    let text = page["text"].as_str().unwrap_or_default();
    let said = words(question);
    // For the gist the start of it counts, and more of it
    let is_all = ["summarize", "summarise", "summary", "tldr", "gist"].iter().any(|w| said.iter().any(|s| s == w))
        || question.to_lowercase().contains("sum up")
        || question.to_lowercase().contains("sum this up");
    // Every thousand letters take a second to read
    let part = if is_all {
        crate::chat::cut(without_marks(text).trim(), 5000).to_string()
    } else {
        best_part(text, question, if crate::errand::is_one_thing(question) { 1600 } else { 3200 })
    };
    (!part.trim().is_empty()).then(|| hit(0, page["url"].as_str().unwrap_or_default(), page["title"].as_str().unwrap_or_default(), part))
}

pub fn hit(at: usize, url: &str, title: &str, text: String) -> Hit {
    let host = host_of(url).unwrap_or_default();
    let title = crate::chat::cut(title.trim(), 90).trim();
    Hit {
        // Never the number of a passage from a file
        chunk_id: -1 - at as i64,
        file_id: -1,
        name: if title.is_empty() { host.clone() } else { title.into() },
        path: url.into(),
        label: host,
        text,
        modified: chrono::Utc::now().timestamp_millis(),
        ..Hit::default()
    }
}

pub fn is_web(path: &str) -> bool {
    path.starts_with("https://") || path.starts_with("http://")
}

/// The name of a website, if it is one that is open to everybody and not something in the user's own network.
pub fn host_of(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok().filter(|u| ["http", "https"].contains(&u.scheme()))?;
    let host = url.host_str()?.trim_end_matches('.').to_lowercase();
    let is_own = ["localhost", "local", "internal", "lan", "home", "localdomain", "test"].iter().any(|end| host.ends_with(end) && {
        let before = &host[..host.len() - end.len()];
        before.is_empty() || before.ends_with('.')
    });
    let is_number = host.starts_with('[') || host.split('.').next_back().is_some_and(|p| p.chars().all(|c| c.is_ascii_digit()));
    (host.contains('.') && !is_own && !is_number).then(|| host.strip_prefix("www.").unwrap_or(&host).to_string())
}

fn squeezed(line: &str) -> String {
    without_marks(&line.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Without the footnotes of the page itself, like [12]. They would look like numbers of our own sources.
fn without_marks(text: &str) -> String {
    let mut bare = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('[') {
        let (before, from) = rest.split_at(at);
        bare.push_str(before);
        let inside = from[1..].split(']').next().unwrap_or_default();
        let is_mark = from.len() > inside.len() + 1
            && (1..=8).contains(&inside.len())
            && (inside.bytes().all(|b| b.is_ascii_digit()) || inside.len() == 1 || ["edit", "note"].iter().any(|w| inside.starts_with(w)));
        let taken = if is_mark { inside.len() + 2 } else { 1 };
        if !is_mark {
            bare.push('[');
        }
        rest = &from[taken..];
    }
    bare.push_str(rest);
    bare
}

/// What a page calls itself.
fn title_of(html: &str) -> Option<String> {
    let at = html.find("<title")?;
    let inside = html[at..].split_once('>')?.1.split_once("</title")?.0;
    let title = extract::html(crate::chat::cut(inside, 300)).split_whitespace().collect::<Vec<_>>().join(" ");
    (title.len() > 2).then_some(title)
}

/// A long line in its sentences, because half of one can say something else.
fn sentences(line: &str) -> Vec<String> {
    const LONG: usize = 280;
    let mut all: Vec<String> = Vec::new();
    for part in line.split_inclusive(". ") {
        match all.last_mut() {
            // "St. Peter" is no end, and short ones belong together
            Some(last) if last.len() < 60 || line.len() <= LONG => last.push_str(part),
            _ => all.push(part.into()),
        }
    }
    all.into_iter().map(|s| s.trim_end().to_string()).collect()
}

/// The lines of a long text that are most about the question, in the order they stand there.
pub fn best_part(text: &str, question: &str, most: usize) -> String {
    const SMALL: [&str; 38] = [
        "the", "a", "an", "is", "are", "was", "what", "how", "who", "when", "where", "which", "this", "that", "of", "to", "in", "on",
        "for", "and", "do", "does", "page", "it", "many", "much", "get", "gets", "did", "there", "can", "you", "find", "out", "tell", "me", "look", "up",
    ];
    let asked = words(question);
    let wants_number = asked.iter().any(|w| ["many", "much", "when", "old", "tall", "long", "big", "far", "price", "cost"].contains(&w.as_str()));
    let wants_price = asked.iter().any(|w| ["much", "price", "prices", "cost", "costs"].contains(&w.as_str()));
    let wants_score = asked.iter().any(|w| ["score", "rating", "rated", "reviews", "percent"].contains(&w.as_str()));
    let wanted: Vec<&String> = asked.iter().filter(|w| !SMALL.contains(&w.as_str())).collect();
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines().map(squeezed).flat_map(|line| sentences(&line)) {
        let is_new = !line.is_empty() && lines.iter().rev().take(8).all(|l| *l != line);
        if is_new {
            lines.push(crate::chat::cut(&line, most.min(1400) / 2).to_string());
        }
    }
    // A word that stands everywhere tells nothing
    let all: Vec<Vec<String>> = lines.iter().map(|l| words(l)).collect();
    let rare: Vec<(&String, usize)> = wanted
        .into_iter()
        .map(|w| (w, all.iter().filter(|l| l.contains(w)).count()))
        .filter(|(_, count)| *count > 0)
        .map(|(w, count)| (w, 4 + 40 / count))
        .collect();
    let mut ranked: Vec<(usize, usize)> = Vec::new();
    let mut names: Vec<Option<usize>> = vec![None; lines.len()];
    for (at, said) in all.iter().enumerate() {
        let fits: usize = rare.iter().filter(|(w, _)| said.contains(w)).map(|(_, worth)| worth).sum();
        // "73%" and "8.7/10" don't say that they are a score
        let is_score = wants_score && lines[at].len() < 80 && (lines[at].contains('%') || lines[at].contains("/10") || lines[at].contains("/5"));
        let fits = fits + if is_score { 20 } else { 0 };
        // The price of a plan stands below its name
        let is_money = lines[at].len() < 120 && lines[at].contains(['$', '₹', '€', '£']) && lines[at].contains(|c: char| c.is_ascii_digit());
        let is_name = |l: &Vec<String>| l.len() < 8 && rare.iter().any(|(w, _)| l.contains(w));
        let name = (at.saturating_sub(4)..at).rev().find(|i| wants_price && is_money && is_name(&all[*i]));
        let is_its_price = name.is_some();
        names[at] = name;
        let fits = fits + if is_its_price { 25 } else { 0 };
        let is_sentence = lines[at].len() > 60;
        let has_number = wants_number && lines[at].contains(|c: char| c.is_ascii_digit());
        // The start of a page sums it up, a menu has the words but no sentences
        let is_early = is_sentence && at < all.len() / 6;
        let worth = match fits {
            0 => usize::from(is_early),
            _ => fits * (2 + 3 * usize::from(is_sentence) + 2 * usize::from(has_number) + 3 * usize::from(is_early)),
        };
        ranked.push((worth, at));
    }
    if is_how_to(question)
        && let Some(steps) = steps_in(&lines, most)
    {
        return steps;
    }
    ranked.sort_by_key(|(worth, at)| (std::cmp::Reverse(*worth), *at));
    let mut taken = vec![false; lines.len()];
    let mut left = most;
    for (_, at) in ranked {
        // "Weight" and "4.2 kg" can stand below each other
        let is_short = lines[at].len() <= 60;
        let beside = is_short.then_some([at + 1, at.wrapping_sub(1)]).into_iter().flatten();
        // A price without its name could be anybody's
        for i in [at].into_iter().chain(names[at]).chain(beside).filter(|i| *i < lines.len()) {
            if !taken[i] && lines[i].len() < left {
                taken[i] = true;
                left -= lines[i].len() + 1;
            }
        }
        if left < 80 {
            break;
        }
    }
    lines.iter().zip(taken).filter(|(_, is_in)| *is_in).map(|(l, _)| l.as_str()).collect::<Vec<_>>().join("\n")
}

/// "How do I tie a tie" wants to hear what to do.
pub fn is_how_to(question: &str) -> bool {
    let said = words(question);
    said.windows(2).any(|w| w[0] == "how" && ["do", "to", "can", "should", "would"].contains(&w[1].as_str())) || said.iter().any(|w| w == "steps" || w == "recipe")
}

/// The place where one step comes after the other. Single lines from all over the page would be no help.
fn steps_in(lines: &[String], most: usize) -> Option<String> {
    const DO: &[&str] = &[
        "add", "allow", "apply", "attach", "bake", "begin", "boil", "bring", "check", "choose", "click", "close", "connect", "cook", "cover", "cross",
        "cut", "download", "drag", "enter", "fill", "find", "flip", "fold", "go", "heat", "hold", "insert", "install", "keep", "leave", "let", "lift",
        "locate", "loop", "make", "measure", "mix", "move", "open", "place", "pour", "press", "pull", "push", "put", "remove", "repeat", "restart",
        "rinse", "roll", "run", "save", "select", "serve", "set", "slide", "start", "step", "stir", "switch", "take", "tap", "tie", "tighten", "turn",
        "type", "unplug", "use", "wait", "wash", "whisk", "wrap", "write",
    ];
    let is_step = |line: &String| {
        let said = words(line);
        let first = said.iter().find(|w| !w.chars().all(|c| c.is_ascii_digit()));
        line.len() > 18 && said.len() > 3 && first.is_some_and(|w| DO.contains(&w.as_str()))
    };
    let worth: Vec<bool> = lines.iter().map(is_step).collect();
    let mut best = (0, 0..0);
    for start in (0..lines.len()).filter(|i| worth[*i]) {
        let (mut end, mut letters, mut count) = (start, 0, 0);
        while end < lines.len() && letters + lines[end].len() < most {
            letters += lines[end].len() + 1;
            count += usize::from(worth[end]);
            end += 1;
        }
        if count > best.0 {
            best = (count, start..end);
        }
    }
    (best.0 > 2).then(|| lines[best.1].join("\n"))
}

/// What the search engine of that browser finds. Only these words leave the computer.
pub async fn results(core: &Core, link: u64, what: &str) -> Result<Vec<Result_>> {
    let asked = crate::chat::cut(what.trim(), 200).trim();
    let found = core.browser.call(link, "search", json!({ "text": asked }), Duration::from_secs(100)).await?;
    let all = found.as_array().into_iter().flatten().filter_map(|r| {
        let text = |name: &str| r[name].as_str().unwrap_or_default().to_string();
        host_of(r["url"].as_str()?).map(|_| Result_ { url: text("url"), title: text("title"), about: text("about") })
    });
    let mut results: Vec<Result_> = all.take(9).collect();
    // Licenses and other small print are links on that page, too
    let is_about = |r: &Result_| crate::errand::shared(&format!("{} {} {}", r.title, r.about, r.url), asked) > 0;
    if results.iter().filter(|r| is_about(r)).count() > 2 {
        results.retain(is_about);
    }
    results.truncate(6);
    if results.is_empty() {
        bail!("The search brought nothing back. Try it in other words");
    }
    Ok(results)
}

/// Looks something up on the web and gives back the best part of a few pages. Only the question leaves the computer.
pub async fn look_up(core: &Core, question: &str) -> Result<Vec<Hit>> {
    let link = core.browser.ready(None).context(NOT_CONNECTED)?;
    let hits = search_and_read(core, link, question, 620).await?;
    if hits.is_empty() {
        bail!("I found pages, but couldn't read any of them");
    }
    Ok(hits)
}

/// The best part of the first pages the search engine finds.
pub async fn search_and_read(core: &Core, link: u64, question: &str, letters: usize) -> Result<Vec<Hit>> {
    let results = results(core, link, question).await?;
    Ok(read_results(core, link, &results, question, letters).await)
}

/// Every letter has to be read before the first word comes, so only the lines that fit best are taken.
pub async fn read_results(core: &Core, link: u64, results: &[Result_], question: &str, letters: usize) -> Vec<Hit> {
    let urls: Vec<&str> = results.iter().map(|r| r.url.as_str()).collect();
    let pages = core.browser.call(link, "read", json!({ "urls": urls }), Duration::from_secs(15)).await.unwrap_or_default();
    let mut hits = Vec::new();
    for (at, Result_ { url, title, about }) in results.iter().enumerate() {
        let source = pages.as_array().into_iter().flatten().find(|p| p["url"].as_str() == Some(url));
        let source = source.and_then(|p| p["html"].as_str()).unwrap_or_default().to_string();
        let title = title_of(&source).unwrap_or_else(|| title.clone());
        let text = tokio::task::spawn_blocking(move || extract::html(&source)).await.unwrap_or_default();
        let part = best_part(&text, question, letters);
        // Many pages are empty until their scripts ran. What the search engine says about them is still there
        let about = crate::chat::cut(about, 260);
        let part = if part.len() < 200 { about.to_string() } else { format!("{about}\n{part}") };
        if part.trim().len() > 30 {
            hits.push(hit(at, url, &title, part));
        }
    }
    // One that could be read is worth more than one that only has a line
    hits.sort_by_key(|h| h.text.len() < 400);
    hits.truncate(PAGES);
    hits
}

/// Opens a page behind what the user looks at.
pub async fn open(core: &Core, link: u64, url: &str) -> Result<Page> {
    page(link, core.browser.call(link, "open", json!({ "url": url }), Duration::from_secs(30)).await?)
}

/// The page the user has in front, if it is a website.
pub async fn active(core: &Core, link: u64) -> Result<Option<Tab>> {
    let told = page(link, core.browser.call(link, "active", json!({}), Duration::from_secs(5)).await?)?;
    Ok(host_of(&told.url).map(|_| told.at))
}

/// Another page in the same tab.
pub async fn go(core: &Core, tab: Tab, url: &str) -> Result<Page> {
    page(tab.link, in_tab(core, tab, "go", json!({ "url": url })).await?)
}

pub async fn look(core: &Core, tab: Tab) -> Result<Page> {
    page(tab.link, in_tab(core, tab, "look", json!({})).await?)
}

pub async fn text(core: &Core, tab: Tab) -> Result<String> {
    Ok(in_tab(core, tab, "text", json!({})).await?["text"].as_str().unwrap_or_default().to_string())
}

/// Clicks, types, scrolls or goes back, and tells what the page shows then.
pub async fn act(core: &Core, tab: Tab, what: &str, with: Value) -> Result<Page> {
    page(tab.link, in_tab(core, tab, what, with).await?)
}

/// What is for sale on the page.
pub async fn goods(core: &Core, tab: Tab) -> Result<Vec<crate::errand::Good>> {
    Ok(serde_json::from_value(in_tab(core, tab, "goods", json!({})).await?)?)
}

/// A link by its name, also in a menu that is closed. Its name and where it goes.
pub async fn seek(core: &Core, tab: Tab, want: &[String]) -> Result<Option<(String, String)>> {
    let found = in_tab(core, tab, "seek", json!({ "want": want })).await?;
    let text = |name: &str| found[name].as_str().map(String::from);
    Ok(text("name").zip(text("url")).filter(|(_, url)| host_of(url).is_some()))
}

pub async fn close(core: &Core, tab: Tab) -> Result<()> {
    in_tab(core, tab, "close", json!({})).await.map(|_| ())
}

pub async fn to_front(core: &Core, tab: Tab) -> Result<()> {
    in_tab(core, tab, "front", json!({})).await.map(|_| ())
}

async fn in_tab(core: &Core, tab: Tab, what: &str, mut with: Value) -> Result<Value> {
    with["tab"] = tab.id.into();
    core.browser.call(tab.link, what, with, Duration::from_secs(25)).await
}

fn page(link: u64, told: Value) -> Result<Page> {
    let mut page: Page = serde_json::from_value(told).context("I can't read that page")?;
    page.at = Tab { link, id: page.tab };
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proofs_are_the_usual_ones() {
        // The same as in the extension, worked out with crypto.subtle
        assert_eq!(proof("k", "app", "a", "b"), "88d421599d421547c164f94d9515f96ab152977ad5af9ca3f9af4ba6287a0a31");
        assert_ne!(proof("k", "app", "a", "b"), proof("k", "browser", "a", "b"));
        assert!(is_same("ab", "ab") && !is_same("ab", "ac") && !is_same("ab", "abc"));
    }

    #[test]
    fn only_open_websites_are_read() {
        assert_eq!(host_of("https://www.example.com/a"), Some("example.com".into()));
        for own in ["http://localhost/", "http://127.0.0.1:47615/", "http://192.168.1.1/", "http://[::1]/", "http://router.local/", "http://2130706433/", "file:///c:/a", "javascript:alert(1)", "http://intranet/"] {
            assert_eq!(host_of(own), None, "{own}");
        }
    }

    #[test]
    fn only_the_extension_gets_in() {
        let ask = |origin: &str, host: &str| {
            let request = Request::builder().uri("/").header("origin", origin).header("host", host).body(()).unwrap();
            may_come_in(&request, Response::new(())).is_ok()
        };
        let own = format!("chrome-extension://{EXTENSION}");
        assert!(ask(&own, "127.0.0.1:47615"));
        assert!(!ask("https://evil.example", "127.0.0.1:47615"));
        assert!(!ask("chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "127.0.0.1:47615"));
        assert!(!ask(&own, "evil.example:47615") && !ask("", "127.0.0.1:47615"));
    }

    #[test]
    fn a_page_is_named_as_it_names_itself() {
        assert_eq!(title_of("<head><title lang=\"en\">Tea &amp;\n coffee</title>").as_deref(), Some("Tea & coffee"));
        assert_eq!(title_of("<p>No title"), None);
    }

    #[test]
    fn footnotes_of_a_page_are_left_out() {
        assert_eq!(without_marks("It is 330 m tall.[3][note 1] It was [sic] red[a] [x"), "It is 330 m tall. It was [sic] red [x");
    }

    #[test]
    fn the_part_about_the_question_is_taken() {
        let menu = "Home\nPrices\nFalcon X2\nContact\n".repeat(3);
        let filler = "This sentence is about something else and only takes up room on the page.\n".to_string();
        let mut text = menu;
        for i in 0..60 {
            text.push_str(&format!("{i} {filler}"));
        }
        text.push_str("The Falcon X2 printer weighs 4.2 kg and prints 30 pages in a minute.\n");
        let part = best_part(&text, "how much does the Falcon X2 weigh", 400);
        assert!(part.contains("4.2 kg"), "{part}");
        assert!(part.len() <= 420);
        let part = best_part("Menu\nWeight\n4.2 kg\nColour\nRed\n", "what is the weight", 14);
        assert!(part.contains("4.2 kg"), "{part}");
    }
}
