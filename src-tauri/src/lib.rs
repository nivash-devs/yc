pub mod apps;
mod assistants;
pub mod browser;
pub mod calendar;
pub mod chat;
pub mod connect;
pub mod core;
pub mod db;
pub mod engine;
mod errand;
pub mod everywhere;
pub mod extract;
mod found;
pub mod library;
pub mod lock;
mod look_up;
#[cfg(target_os = "macos")]
mod mac;
mod magic;
pub mod memory;
mod memory_size;
pub mod messages;
pub mod models;
mod network;
mod ocr;
pub mod outside;
pub mod paths;
mod people;
mod recap;
mod permissions;
mod pictures;
mod ready;
mod replies;
pub mod search;
mod store;
mod tools;
mod update;
mod usage;
mod web;

use crate::apps::reader::{self, AppState, Pick};
use crate::messages::Known;
use crate::chat::{Chat, Turn};
use crate::core::{Core, Progress};
use crate::db::{Counts, Folder, Hit, Problem};
use crate::engine::State;
use crate::memory::Learning;
use crate::models::Mind;
use crate::usage::Used;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Emitter, Manager, State as Managed};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use tauri_plugin_opener::OpenerExt;

type Shared<'a> = Managed<'a, Arc<Core>>;
type Reply<T> = Result<T, String>;

fn say(error: impl std::fmt::Display) -> String {
    error.to_string()
}

struct Session {
    question: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    downloading: AtomicBool,
    /// What it downloads or switches to, for a page that was opened after it began
    coming: Mutex<Option<Coming>>,
    /// Wakes when the user wants the download to wait
    pause: tokio::sync::Notify,
    /// How many pictures are opened at the same time
    opening: tokio::sync::Semaphore,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    models_ready: bool,
    /// Which model writes
    mind: &'static str,
    /// The bigger AI that writes instead, if the user picked one
    brain: Option<outside::Mind>,
    /// What is left to download for each model, in bytes
    downloads: Downloads,
    folders: Vec<Folder>,
    /// Reads everything the user has, not only picked folders
    everything: bool,
    /// Folders it stays away from
    left_out: Vec<std::path::PathBuf>,
    counts: Counts,
    progress: Progress,
    learning: Learning,
    /// What is being read from an app right now
    reading: reader::Progress,
    /// How many chats are known
    people: i64,
    /// The user wants the files learned soon
    hurries: bool,
    coming: Option<Coming>,
    search_ready: bool,
    engine_failed: bool,
    /// What the user wants to be called
    name: String,
    /// The user went through the setup
    is_set_up: bool,
    /// If the shortcuts are on
    magic: bool,
    /// Starts by itself when the computer does
    at_login: bool,
    version: &'static str,
    /// The newer version that is ready to install
    update: Option<String>,
    /// If it looks for new versions by itself
    updates: bool,
    /// If it may count how often it is used: "on", "off", or "ask" while the user was not told yet
    usage: Option<&'static str>,
    /// Came from the Microsoft Store, which also brings the new versions
    from_store: bool,
}

#[derive(Serialize)]
struct Downloads {
    fast: u64,
    smart: u64,
    /// Without a model that writes, for users of a bigger AI
    search: u64,
}

#[derive(Serialize, Clone)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Answer {
    /// The message is saved. New chats get their id here.
    Started {
        chat: i64,
    },
    Sources {
        sources: Vec<Hit>,
    },
    /// It looks on the web and not in the files
    Web,
    /// What it is doing on a website
    Doing {
        text: String,
    },
    /// The big model has to load first, which takes a moment
    Loading,
    Text {
        text: String,
    },
    /// Chats to show with the answer
    Shown {
        shown: recap::Shown,
    },
    Done,
    Error {
        message: String,
    },
}

#[derive(Serialize, Clone)]
struct Coming {
    mind: String,
    done: u64,
    /// 0 while it looks what is missing, or waits for the internet
    total: u64,
}

#[derive(Serialize, Clone)]
struct Download {
    done: u64,
    total: u64,
}

#[tauri::command]
async fn status(app: AppHandle, core: Shared<'_>, session: Managed<'_, Session>) -> Reply<Status> {
    let counting = core.inner().clone();
    // Counting must not hold up the other pages
    let figures = tauri::async_runtime::spawn_blocking(move || counting.figures()).await.map_err(say)?.map_err(say)?;
    Ok(Status {
        models_ready: core.is_ready(),
        mind: core.mind().id,
        brain: core.brain(),
        downloads: Downloads {
            fast: models::left_to_download(&core.paths, Some(&models::FAST)),
            smart: models::left_to_download(&core.paths, Some(&models::SMART)),
            search: models::left_to_download(&core.paths, None),
        },
        folders: figures.folders,
        everything: everywhere::is_on(&core.db).map_err(say)?,
        left_out: everywhere::left_out(&core.db).map_err(say)?,
        counts: figures.counts,
        progress: core.progress(),
        hurries: core.is_hurrying(),
        coming: session.coming.lock().unwrap().clone(),
        learning: core.learner.progress(figures.learned),
        reading: core.reader.progress(),
        people: figures.people,
        search_ready: core.engine.embed_state() == State::Ready,
        engine_failed: core.engine.embed_state() == State::Failed || core.engine.chat_state() == State::Failed,
        name: core.db.setting("name").map_err(say)?,
        is_set_up: !core.db.setting(SET_UP).map_err(say)?.is_empty(),
        magic: magic::is_on(&core),
        at_login: if store::is_store() {
            store::starts_at_login()
        } else {
            app.autolaunch().is_enabled().unwrap_or(false)
        },
        version: env!("CARGO_PKG_VERSION"),
        update: update::found(&core),
        updates: update::is_on(&core),
        usage: usage::choice(&core.db),
        from_store: store::is_store(),
    })
}

async fn pick_folder(app: &AppHandle, title: &str) -> Reply<Option<std::path::PathBuf>> {
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog().file().set_title(title).pick_folder(move |folder| {
        let _ = send.send(folder);
    });
    receive.await.map_err(say)?.map(|folder| folder.into_path().map_err(say)).transpose()
}

#[tauri::command]
async fn add_folder(app: AppHandle, core: Shared<'_>) -> Reply<bool> {
    let Some(folder) = pick_folder(&app, "Pick a folder to search").await? else { return Ok(false) };
    everywhere::take_back(&core.db, &folder).map_err(say)?;
    core.db.add_folder(&folder).map_err(say)?;
    core.rescan();
    Ok(true)
}

/// Reads everything the user has from now on, without asking for folders.
#[tauri::command]
async fn read_everything(core: Shared<'_>) -> Reply<()> {
    everywhere::turn_on(&core.db).map_err(say)?;
    core.rescan();
    Ok(())
}

/// Lets the user pick a folder that is not to be read.
#[tauri::command]
async fn leave_out(app: AppHandle, core: Shared<'_>) -> Reply<bool> {
    let Some(folder) = pick_folder(&app, "Pick a folder to leave out").await? else { return Ok(false) };
    everywhere::leave_out(&core.db, folder).map_err(say)?;
    core.rescan();
    Ok(true)
}

#[tauri::command]
async fn take_back(core: Shared<'_>, path: String) -> Reply<()> {
    everywhere::take_back(&core.db, std::path::Path::new(&path)).map_err(say)?;
    core.rescan();
    Ok(())
}

#[tauri::command]
async fn remove_folder(core: Shared<'_>, path: String) -> Reply<()> {
    // Or it would come back by itself
    if everywhere::is_on(&core.db).map_err(say)? {
        everywhere::leave_out(&core.db, path.clone().into()).map_err(say)?;
    }
    core.db.remove_folder(&path).map_err(say)?;
    core.rescan();
    Ok(())
}

/// Learns the files with all the computer has, or in the background again.
#[tauri::command]
async fn hurry(app: AppHandle, core: Shared<'_>, on: bool) -> Reply<()> {
    core.set_hurry(on);
    app.emit("changed", ()).map_err(say)
}

#[tauri::command]
async fn rescan(core: Shared<'_>) -> Reply<()> {
    core.rescan();
    Ok(())
}

#[tauri::command]
async fn problems(core: Shared<'_>) -> Reply<Vec<Problem>> {
    core.db.problems().map_err(say)
}

/// Keeps what was written, however the answer ends. Also when the user stops it halfway.
struct Writing {
    core: Arc<Core>,
    turn: i64,
    text: String,
    sources: Vec<Hit>,
    shown: recap::Shown,
}

impl Drop for Writing {
    fn drop(&mut self) {
        if !self.text.is_empty() {
            let _ = self.core.db.save_answer(self.turn, &self.text, &self.sources, &self.shown);
        }
    }
}

/// Answers a message, in a new chat if `chat` is empty. A new message replaces the one being answered.
#[tauri::command]
async fn ask(
    core: Shared<'_>,
    session: Managed<'_, Session>,
    chat: Option<i64>,
    message: String,
    today: String,
    web: Option<bool>,
    channel: Channel<Answer>,
) -> Reply<()> {
    stop(&session);
    let core = core.inner().clone();
    let history = match chat {
        Some(id) => chat::may_go_along(&core, core.db.turns(id).map_err(say)?),
        None => Vec::new(),
    };
    let (chat, turn) = core.db.add_turn(chat, message.trim()).map_err(say)?;
    if let Some(brain) = core.brain() {
        core.db.set_writer(turn, brain.id()).map_err(say)?;
    }
    usage::count(&core.db, Used::Question);
    channel.send(Answer::Started { chat }).map_err(say)?;
    let task = tauri::async_runtime::spawn(async move {
        let _busy = core.start_asking();
        let mut writing = Writing { core: core.clone(), turn, text: String::new(), sources: Vec::new(), shown: Default::default() };
        let way = match web {
            Some(true) if errand::is_errand(&message) => web::Way::Errand,
            Some(true) => web::Way::Web,
            _ => web::way(&core, &history, &message).await,
        };
        let written = match way {
            web::Way::Web => write_from_web(&core, &history, &message, &today, &mut writing, &channel).await,
            web::Way::Errand => browse(&core, &message, &mut writing, &channel).await,
            web::Way::Own => write_answer(&core, &history, &message, &today, &mut writing, &channel).await,
        };
        let last = match written {
            Ok(()) => Answer::Done,
            Err(error) => {
                usage::count(&core.db, Used::Failed);
                Answer::Error { message: error.to_string() }
            }
        };
        drop(writing);
        let _ = channel.send(last);
    });
    *session.question.lock().unwrap() = Some(task);
    Ok(())
}

#[tauri::command]
async fn outside(core: Shared<'_>) -> Reply<outside::View> {
    Ok(outside::view(&core))
}

/// Comes back when the user is done on OpenAI's page.
#[tauri::command]
async fn connect_chatgpt(app: AppHandle, core: Shared<'_>) -> Reply<()> {
    let open = |page: &str| Ok(app.opener().open_url(page, None::<&str>)?);
    let done = core.outside.sign_in(&core.db, open).await;
    let _ = app.emit("outside", ());
    done.map_err(say)?;
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_focus();
    }
    Ok(())
}

#[tauri::command]
async fn stop_chatgpt(core: Shared<'_>) -> Reply<()> {
    core.outside.cancel();
    Ok(())
}

#[tauri::command]
async fn connect_key(app: AppHandle, core: Shared<'_>, mind: outside::Mind, key: String) -> Reply<()> {
    core.outside.add_key(&core.db, mind, &key).await.map_err(say)?;
    app.emit("outside", ()).map_err(say)
}

#[tauri::command]
async fn disconnect_outside(app: AppHandle, core: Shared<'_>, mind: outside::Mind) -> Reply<()> {
    outside::disconnect(&core, mind).await.map_err(say)?;
    let _ = app.emit("changed", ());
    app.emit("outside", ()).map_err(say)
}

/// Who writes from now on. Without a `mind` that is the AI on this computer.
#[tauri::command]
async fn pick_brain(app: AppHandle, core: Shared<'_>, mind: Option<outside::Mind>, leave_google: bool) -> Reply<()> {
    outside::pick(&core, mind, leave_google).await.map_err(say)?;
    warm_up(core.inner().clone());
    let _ = app.emit("changed", ());
    app.emit("outside", ()).map_err(say)
}

/// The question goes to the search engine of the user's browser. The answer is written on this computer.
async fn write_from_web(
    core: &Arc<Core>,
    history: &[Turn],
    message: &str,
    today: &str,
    writing: &mut Writing,
    channel: &Channel<Answer>,
) -> anyhow::Result<()> {
    channel.send(Answer::Web)?;
    let (text, sources) = look_up::answer(core, history, message, today, &|news| {
        let _ = channel.send(match news {
            look_up::News::Doing(text) => Answer::Doing { text: text.to_string() },
            look_up::News::Sources(sources) => Answer::Sources { sources: sources.to_vec() },
            look_up::News::Text(text) => Answer::Text { text: text.to_string() },
        });
    })
    .await?;
    writing.text = text;
    writing.sources = sources;
    read_ahead_later(core);
    Ok(())
}

/// Does something on a website and says what came of it.
async fn browse(core: &Arc<Core>, message: &str, writing: &mut Writing, channel: &Channel<Answer>) -> anyhow::Result<()> {
    let tab = core.browser.last(Duration::from_secs(600)).filter(|_| !errand::is_errand(message));
    let tell = |doing: &str| {
        let _ = channel.send(Answer::Doing { text: doing.to_string() });
    };
    tell("Opening the page");
    let came = errand::run(core, message, tab, &tell).await?;
    writing.sources = came
        .from
        .iter()
        .enumerate()
        .map(|(i, (url, title))| Hit { used: true, ..browser::hit(i, url, title, String::new()) })
        .collect();
    writing.text = came.text;
    channel.send(Answer::Sources { sources: writing.sources.clone() })?;
    channel.send(Answer::Text { text: writing.text.clone() })?;
    if came.thoughts > 0 {
        read_ahead_later(core);
    }
    Ok(())
}

async fn write_answer(
    core: &Arc<Core>,
    history: &[Turn],
    message: &str,
    today: &str,
    writing: &mut Writing,
    channel: &Channel<Answer>,
) -> anyhow::Result<()> {
    if let Some(fact) = chat::to_remember(message) {
        core.db.remember(fact)?;
        writing.text = "Got it, I'll remember that.".into();
        channel.send(Answer::Text { text: writing.text.clone() })?;
        return Ok(());
    }
    let full = chat::in_full(core, history, message);
    let message = full.as_deref().unwrap_or(message);
    let order = chat::as_order(message).filter(|o| messages::named_chat(&core.db, o).is_ok_and(|c| c.is_some()));
    let message = order.as_deref().unwrap_or(message);
    if chat::is_bare_reply(message)
        && let Some(found) = recap::nothing_to_answer(&core.db, message)?
    {
        writing.text = found.text.clone();
        writing.shown = found.shown.clone();
        channel.send(Answer::Text { text: found.text })?;
        channel.send(Answer::Shown { shown: found.shown })?;
        return Ok(());
    }
    if let Some((id, what)) = recap::to_tell(&core.db, message)? {
        wake(core, channel).await?;
        let (talk, said) = ready::place_of(&core.db, &id)?;
        (writing.text, _) = magic::answer_chat(core, talk.direct, said, &what).await?;
        channel.send(Answer::Text { text: writing.text.clone() })?;
        read_ahead_later(core);
        return Ok(());
    }
    // Who wrote what and when is looked up. A model would mix it up.
    if let Some(wish) = recap::wish(&core.db, message, history.last().map(|t| &t.shown))? {
        let sums_up = matches!(wish, recap::Wish::Chat(..)) && magic::orders::wants_summary(message);
        let mut found = recap::answer(&core.db, wish)?;
        if sums_up {
            wake(core, channel).await?;
            if let Some(text) = magic::sum_up_one(core, &found).await? {
                found.text = text;
            }
        }
        writing.text = found.text.clone();
        writing.shown = found.shown.clone();
        channel.send(Answer::Text { text: found.text.clone() })?;
        channel.send(Answer::Shown { shown: found.shown.clone() })?;
        let summed = magic::sum_up_chats(core, &found, |cards| {
            writing.shown.cards = cards.to_vec();
            let _ = channel.send(Answer::Shown { shown: writing.shown.clone() });
        });
        if let Err(error) = summed.await {
            eprintln!("No sentences for the chats: {error:#}");
        }
        return Ok(());
    }
    // "Any meetings this week?" is about the newest messages
    if let magic::orders::Order::AskChats(network) = magic::orders::order(message)
        && core.db.networks()?.iter().any(|known| network.is_none_or(|n| n == known))
        && calendar::am_i_free(&core.db, message)?.is_none()
    {
        wake(core, channel).await?;
        let mut sent = 0;
        let (text, cards) = magic::find_in_chats(core, network, message, |text| {
            // Nothing there can also mean that it is older, so that is not said yet
            if text.len() > magic::news::NOTHING.len() && !text.starts_with(magic::news::NOTHING) && text.is_char_boundary(sent) {
                let _ = channel.send(Answer::Text { text: text[sent..].to_string() });
                sent = text.len();
            }
        })
        .await?;
        let of_now = ["today", "tonight", "tomorrow", "week", "now", "yesterday", "weekend"];
        let is_nothing = text.starts_with(magic::news::NOTHING);
        if !is_nothing || message.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| of_now.contains(&w)) {
            if sent == 0 {
                channel.send(Answer::Text { text: text.clone() })?;
            }
            writing.text = text;
            if !cards.is_empty() {
                writing.shown = recap::Shown { view: "messages", cards };
                channel.send(Answer::Shown { shown: writing.shown.clone() })?;
            }
            read_ahead_later(core);
            return Ok(());
        }
    }
    let prepared = chat::prepare(core, history, message, today).await?;
    writing.sources = prepared.sources.clone();
    channel.send(Answer::Sources { sources: prepared.sources.clone() })?;
    if !prepared.is_ready() {
        wake(core, channel).await?;
    }
    // Nothing in the files is no answer yet, if the web can have one
    let may_look = web::is_on(core) && !prepared.is_draft() && !web::is_personal(message) && !library::is_about_files(message);
    let mut sent = 0;
    let used = chat::reply(core, &prepared, |text| {
        writing.text.push_str(text);
        if may_look && (web::MISSED.starts_with(writing.text.trim()) || writing.text.trim().starts_with(web::MISSED)) {
            return;
        }
        let _ = channel.send(Answer::Text { text: writing.text[sent..].to_string() });
        sent = writing.text.len();
    })
    .await?;
    if may_look && writing.text.trim().starts_with(web::MISSED) {
        writing.text.clear();
        return write_from_web(core, history, message, today, writing, channel).await;
    }
    if sent < writing.text.len() {
        channel.send(Answer::Text { text: writing.text[sent..].to_string() })?;
    }
    if !used.is_empty() {
        for place in used {
            writing.sources[place].used = true;
        }
        channel.send(Answer::Sources { sources: writing.sources.clone() })?;
    }
    if !prepared.is_draft() {
        // The messages themselves say more than their number
        let named: Vec<&Hit> = chat::named_sources(&writing.text, &writing.sources).collect();
        if !prepared.is_ready() && pictures::is_promise(&writing.text) {
            let found = pictures::promised(core, &writing.text, &named)?;
            if found.is_empty() {
                let text = "\n\nI have no picture of that to show though.".to_string();
                writing.text.push_str(&text);
                channel.send(Answer::Text { text })?;
            } else {
                writing.sources.extend(found);
                channel.send(Answer::Sources { sources: writing.sources.clone() })?;
            }
            return Ok(());
        }
        let told = if prepared.is_ready() { Vec::new() } else { pictures::told(core, message, &writing.text)? };
        if !told.is_empty() {
            writing.sources.extend(told);
            channel.send(Answer::Sources { sources: writing.sources.clone() })?;
            return Ok(());
        }
        let cards = recap::proof(&core.db, message, &writing.text, &named, &writing.sources)?;
        if !cards.is_empty() {
            writing.shown = recap::Shown { view: "messages", cards };
            channel.send(Answer::Shown { shown: writing.shown.clone() })?;
        }
    }
    if prepared.is_open_reply() {
        read_ahead_later(core);
    }
    Ok(())
}

async fn wake(core: &Arc<Core>, channel: &Channel<Answer>) -> anyhow::Result<()> {
    if !core.is_awake() {
        channel.send(Answer::Loading)?;
        // On its own task, so a newer question does not cancel the loading
        let loader = core.clone();
        tauri::async_runtime::spawn(async move { loader.wake().await }).await??;
    }
    Ok(())
}

/// It ran on instructions of its own, so the usual ones are read again before the next question.
fn read_ahead_later(core: &Arc<Core>) {
    let core = core.clone();
    tauri::async_runtime::spawn(async move {
        if core.browser.ready(None).is_some() {
            // Takes four seconds once, and nothing after that
            errand::read_ahead(&core).await?;
        }
        core.read_ahead().await
    });
}

/// How far the AI is with waking up, or nothing if it is awake or asleep.
#[tauri::command]
async fn waking(core: Shared<'_>) -> Reply<Option<serde_json::Value>> {
    Ok(core.engine.waking().borrow().map(|w| w.told()))
}

#[tauri::command]
async fn stop_answer(session: Managed<'_, Session>) -> Reply<()> {
    stop(&session);
    Ok(())
}

fn stop(session: &Session) {
    if let Some(task) = session.question.lock().unwrap().take() {
        task.abort();
    }
}

/// The page or picture behind a passage, as a JPEG.
#[tauri::command]
async fn page_picture(
    core: Shared<'_>,
    session: Managed<'_, Session>,
    path: String,
    page: Option<u32>,
    small: bool,
) -> Reply<Response> {
    if !connect::is_on_disk(&path) {
        return Err("This one is not on your computer, so there is no picture of it".into());
    }
    let path = indexed_path(&core, path)?;
    let library = core.paths.pdfium();
    let longest = if small { 900 } else { 2000 };
    // A dozen big photos at once would freeze a small laptop
    let _turn = session.opening.acquire().await.map_err(say)?;
    let picture =
        tokio::task::spawn_blocking(move || extract::page_picture(path.as_ref(), page, longest, &library)).await;
    Ok(Response::new(picture.map_err(say)?.map_err(say)?))
}

/// Only files in the index can be opened, whatever the window asks for.
fn indexed_path(core: &Core, path: String) -> Reply<String> {
    if !core.db.has_file(&path).map_err(say)? {
        return Err("That file is no longer in your folders".into());
    }
    if !std::path::Path::new(&path).exists() {
        return Err("That file was moved or deleted".into());
    }
    Ok(path)
}

#[tauri::command]
async fn open_file(app: AppHandle, core: Shared<'_>, path: String) -> Reply<()> {
    // A page an answer came from
    if browser::host_of(&path).is_some() {
        return app.opener().open_url(path, None::<&str>).map_err(say);
    }
    if let Some(page) = connect::page_of(&core.db, &path).filter(|_| core.db.has_file(&path).unwrap_or(false)) {
        return app.opener().open_url(page, None::<&str>).map_err(say);
    }
    app.opener().open_path(indexed_path(&core, path)?, None::<&str>).map_err(say)
}

#[tauri::command]
async fn show_in_folder(app: AppHandle, core: Shared<'_>, path: String) -> Reply<()> {
    app.opener().reveal_item_in_dir(indexed_path(&core, path)?).map_err(say)
}

#[tauri::command]
async fn chats(core: Shared<'_>) -> Reply<Vec<Chat>> {
    core.db.chats().map_err(say)
}

#[tauri::command]
async fn turns(core: Shared<'_>, chat: i64) -> Reply<Vec<Turn>> {
    core.db.turns(chat).map_err(say)
}

#[tauri::command]
async fn delete_chat(core: Shared<'_>, chat: i64) -> Reply<()> {
    core.db.delete_chat(chat).map_err(say)
}

#[tauri::command]
async fn memory(core: Shared<'_>, part: String) -> Reply<String> {
    core.db.memory(&part).map_err(say)
}

#[tauri::command]
async fn save_memory(core: Shared<'_>, part: String, text: String) -> Reply<()> {
    if !memory::PARTS.contains(&part.as_str()) {
        return Err("There is no such memory".into());
    }
    core.db.save_memory(&part, text.trim()).map_err(say)
}

#[tauri::command]
async fn save_name(core: Shared<'_>, name: String) -> Reply<()> {
    core.db.save_setting("name", chat::cut(name.trim(), 60)).map_err(say)
}

#[tauri::command]
async fn set_magic(core: Shared<'_>, on: bool) -> Reply<()> {
    core.db.save_setting("magic", if on { "on" } else { "off" }).map_err(say)
}

/// If it looks on the web by itself when that fits a question better than the user's files.
#[tauri::command]
async fn set_web(app: AppHandle, core: Shared<'_>, on: bool) -> Reply<()> {
    core.db.save_setting("web", if on { "on" } else { "off" }).map_err(say)?;
    app.emit("browser", ()).map_err(say)
}

#[tauri::command]
async fn set_at_login(app: AppHandle, on: bool) -> Reply<()> {
    if store::is_store() {
        return tokio::task::spawn_blocking(move || store::start_at_login(on)).await.map_err(say)?.map_err(say);
    }
    let starter = app.autolaunch();
    if on { starter.enable() } else { starter.disable() }.map_err(say)
}

#[tauri::command]
async fn permissions() -> Vec<permissions::Permission> {
    permissions::all()
}

/// Opens the settings page of the system if that is where it is given.
#[tauri::command]
async fn ask_permission(app: AppHandle, id: String) -> Reply<()> {
    match permissions::ask(&id) {
        Some(page) => app.opener().open_url(page, None::<&str>).map_err(say),
        None => Ok(()),
    }
}

#[tauri::command]
async fn learn(core: Shared<'_>, start: bool) -> Reply<()> {
    if start {
        core.learner.start()
    } else {
        core.learner.stop()
    }
    Ok(())
}

/// The chat and mail apps with their switches.
#[tauri::command]
async fn apps(core: Shared<'_>) -> Reply<Vec<AppState>> {
    let core = core.inner().clone();
    tokio::task::spawn_blocking(move || reader::apps(&core)).await.map_err(say)?.map_err(say)
}

/// The chats of an app, for the user to tick the ones to read.
#[tauri::command]
async fn app_chats(core: Shared<'_>, app: String, in_front: bool) -> Reply<Option<Vec<Pick>>> {
    reader::picks(&core, &app, in_front).await.map_err(say)
}

/// The user lets the app come to the front, to read there what doesn't work behind other windows.
#[tauri::command]
async fn read_in_front(core: Shared<'_>) -> Reply<()> {
    reader::go_on_in_front(&core);
    Ok(())
}

#[tauri::command]
async fn read_app(
    core: Shared<'_>,
    app: String,
    chats: Vec<String>,
    never: Vec<String>,
    unread_too: bool,
) -> Reply<()> {
    for title in never {
        core.db.never_read(&app, &title).map_err(say)?;
    }
    reader::read(&core, &app, chats, unread_too).map_err(say)?;
    usage::count(&core.db, Used::ChatsRead);
    Ok(())
}

#[tauri::command]
async fn stop_reading(core: Shared<'_>) -> Reply<()> {
    core.reader.stop();
    Ok(())
}

#[tauri::command]
async fn switch_app(core: Shared<'_>, app: String, on: bool) -> Reply<()> {
    reader::switch(&core, &app, on).map_err(say)
}

/// Who the user is in each app.
#[tauri::command]
async fn accounts(core: Shared<'_>) -> Reply<Vec<people::Shown>> {
    core.db.accounts().map_err(say)
}

#[tauri::command]
async fn set_account(core: Shared<'_>, app: String, names: Vec<String>) -> Reply<()> {
    let core = core.inner().clone();
    // Every chat with that name is put right, which can take a moment
    tokio::task::spawn_blocking(move || core.db.set_names(&app, &names)).await.map_err(say)?.map_err(say)
}

/// Every chat that is stored or left out.
#[tauri::command]
async fn known_chats(core: Shared<'_>) -> Reply<Vec<Known>> {
    core.db.known_chats().map_err(say)
}

#[tauri::command]
async fn forget_chat(core: Shared<'_>, id: String, never: bool) -> Reply<()> {
    core.db.forget_chat(&id, never).map_err(say)
}

#[tauri::command]
async fn allow_chat(core: Shared<'_>, id: String) -> Reply<()> {
    core.db.allow_chat(&id).map_err(say)
}

#[tauri::command]
async fn forget_app(core: Shared<'_>, app: String) -> Reply<()> {
    reader::forget_app(&core, &app).map_err(say)
}

/// Deletes everything the app knows. The files of the user are not touched.
#[tauri::command]
async fn forget_everything(app: AppHandle, core: Shared<'_>, session: Managed<'_, Session>) -> Reply<()> {
    stop(&session);
    core.reader.stop();
    core.learner.stop();
    connect::disconnect_google(&core).await.map_err(say)?;
    connect::disconnect_plan(&core).await.map_err(say)?;
    core.db.forget_everything().map_err(say)?;
    core.set_brain(None).await.map_err(say)?;
    core.rescan();
    let _ = app.emit("changed", ());
    Ok(())
}

/// People who wrote last and got no answer yet.
#[tauri::command]
async fn waiting(core: Shared<'_>) -> Reply<Vec<ready::Waiting>> {
    ready::waiting(&core.db, 12).map_err(say)
}

/// Writes the reply now. The notes are what the user wants to say, if they said it.
#[tauri::command]
async fn write_reply(core: Shared<'_>, id: String, notes: String) -> Reply<()> {
    if !core.can_write() {
        return Err("There is no AI to write with yet. Get one on the AI page".into());
    }
    ready::write_now(&core, &id, &notes).await.map_err(say)?;
    usage::count(&core.db, Used::Reply);
    Ok(())
}

#[tauri::command]
async fn change_reply(core: Shared<'_>, id: String, text: String) -> Reply<()> {
    ready::change(&core.db, &id, &text).map_err(say)
}

#[tauri::command]
async fn skip_reply(core: Shared<'_>, id: String) -> Reply<()> {
    ready::skip(&core.db, &id).map_err(say)
}

/// Puts the reply into its chat and says how that went.
#[tauri::command]
async fn put_reply(app: AppHandle, core: Shared<'_>, id: String, text: String) -> Reply<String> {
    magic::put(&app, &core, &id, &text).await.map_err(say)
}

/// What is left of today
#[tauri::command]
async fn today(core: Shared<'_>) -> Reply<Vec<calendar::Event>> {
    calendar::today(&core.db).map_err(say)
}

#[tauri::command]
async fn calendars(core: Shared<'_>) -> Reply<Vec<calendar::Calendar>> {
    core.db.calendars().map_err(say)
}

#[tauri::command]
async fn add_calendar(app: AppHandle, core: Shared<'_>, place: String) -> Reply<()> {
    calendar::add(&core, &place).await.map_err(say)?;
    let _ = app.emit("changed", ());
    Ok(())
}

#[tauri::command]
async fn forget_calendar(app: AppHandle, core: Shared<'_>, place: String) -> Reply<()> {
    core.db.forget_calendar(&place).map_err(say)?;
    connect::leave_out_calendar(&core.db, &place).map_err(say)?;
    let _ = app.emit("changed", ());
    Ok(())
}

/// The accounts that mails, meetings and documents come from.
#[tauri::command]
async fn connections(core: Shared<'_>) -> Reply<connect::View> {
    connect::view(&core).map_err(say)
}

/// Until this app has a permission of its own from Google, it takes the file from the user's own Google Cloud.
#[tauri::command]
async fn add_google_file(app: AppHandle, core: Shared<'_>) -> Reply<bool> {
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog().file().set_title("Pick the file from Google Cloud").add_filter("Google", &["json"]).pick_file(
        move |file| {
            let _ = send.send(file);
        },
    );
    let Some(file) = receive.await.map_err(say)? else { return Ok(false) };
    let text = std::fs::read_to_string(file.into_path().map_err(say)?).map_err(say)?;
    let client = connect::google::Client::from_file(&text).map_err(say)?;
    core.db.save_setting("google client", &serde_json::to_string(&client).map_err(say)?).map_err(say)?;
    Ok(true)
}

/// Waits until the user is done on Google's page.
#[tauri::command]
async fn connect_google(app: AppHandle, core: Shared<'_>, wanted: connect::Wanted) -> Reply<()> {
    let open = |page: &str| Ok(app.opener().open_url(page, None::<&str>)?);
    let done = connect::connect_google(&core, wanted, open).await;
    let _ = app.emit("changed", ());
    done.map_err(say)?;
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_focus();
    }
    Ok(())
}

#[tauri::command]
async fn stop_connecting(core: Shared<'_>) -> Reply<()> {
    core.connect.google.cancel();
    Ok(())
}

#[tauri::command]
async fn disconnect(app: AppHandle, core: Shared<'_>, google: bool) -> Reply<()> {
    let done = if google { connect::disconnect_google(&core).await } else { connect::disconnect_plan(&core).await };
    let _ = app.emit("changed", ());
    done.map_err(say)
}

/// If the Claude or ChatGPT of the user can be used.
#[tauri::command]
async fn look_for_plan(id: connect::plan::Which) -> Reply<connect::plan::Found> {
    Ok(connect::plan::look(id).await)
}

#[tauri::command]
async fn sign_in_plan(id: connect::plan::Which) -> Reply<()> {
    connect::plan::sign_in(id).await.map_err(say)
}

#[tauri::command]
async fn connect_plan(app: AppHandle, core: Shared<'_>, id: connect::plan::Which, wanted: connect::Wanted) -> Reply<()> {
    connect::connect_plan(&core, id, wanted).map_err(say)?;
    let _ = app.emit("changed", ());
    Ok(())
}

#[tauri::command]
async fn read_accounts(core: Shared<'_>) -> Reply<()> {
    core.connect.read_now();
    calendar::nudge(&core);
    Ok(())
}

/// The pages the setup sends the user to.
#[tauri::command]
async fn open_page(app: AppHandle, page: String) -> Reply<()> {
    let place = match page.as_str() {
        "report" => "https://nivash-devs.github.io/yc/report.html",
        "privacy" => "https://nivash-devs.github.io/yc/privacy.html",
        "google-cloud" => "https://console.cloud.google.com/auth/clients",
        "claude-code" => "https://code.claude.com/docs/en/setup",
        "codex" => "https://developers.openai.com/codex/cli",
        "claude-connectors" => "https://claude.ai/settings/connectors",
        "chatgpt-connectors" => "https://chatgpt.com/#settings/Connectors",
        "claude-key" => "https://platform.claude.com/keys/api-keys",
        "gemini-key" => "https://aistudio.google.com/apikey",
        "grok-key" => "https://console.x.ai/team/default/api-keys",
        "deepseek-key" => "https://platform.deepseek.com/api_keys",
        "kimi-key" => "https://platform.kimi.ai/console/api-keys",
        _ => return Err("There is no such page".into()),
    };
    app.opener().open_url(place, None::<&str>).map_err(say)
}

#[tauri::command]
async fn browser_state(core: Shared<'_>) -> Reply<browser::View> {
    Ok(browser::view(&core))
}

/// The user compared the number in Chrome with the one here.
#[tauri::command]
async fn allow_browser(core: Shared<'_>, code: String, yes: bool) -> Reply<()> {
    browser::agree(&core, &code, yes);
    Ok(())
}

#[tauri::command]
async fn forget_browser(core: Shared<'_>) -> Reply<()> {
    browser::disconnect(&core).map_err(say)
}

fn home(app: &AppHandle) -> anyhow::Result<assistants::Home> {
    Ok(assistants::Home { user: app.path().home_dir()?, roaming: app.path().config_dir()?, local: app.path().local_data_dir()? })
}

/// Claude, ChatGPT, Gemini and Grok, and which of them may use the browser.
#[tauri::command]
async fn assistants(app: AppHandle, core: Shared<'_>) -> Reply<Vec<assistants::View>> {
    let mut all = assistants::view(&home(&app).map_err(say)?);
    all.iter_mut().for_each(|a| a.is_on &= tools::is_on(&core));
    Ok(all)
}

#[tauri::command]
async fn connect_assistant(app: AppHandle, core: Shared<'_>, id: assistants::Assistant, on: bool) -> Reply<()> {
    let home = home(&app).map_err(say)?;
    if on {
        let start = assistants::Start::new(&core.paths.data).map_err(say)?;
        assistants::connect(id, &home, &start).map_err(say)?;
        return tools::turn_on(&core).map_err(say);
    }
    assistants::disconnect(id, &home).map_err(say)?;
    // The last one closes the door
    match assistants::view(&home).iter().any(|a| a.is_on) {
        true => Ok(()),
        false => tools::turn_off(&core).map_err(say),
    }
}

/// The setup for any other AI, and lets it in.
#[tauri::command]
async fn copy_setup(app: AppHandle, core: Shared<'_>) -> Reply<()> {
    let start = assistants::Start::new(&core.paths.data).map_err(say)?;
    tools::turn_on(&core).map_err(say)?;
    app.clipboard().write_text(start.to_copy()).map_err(say)
}

/// The folder Chrome wants, as long as the extension isn't in the Chrome Web Store.
#[tauri::command]
async fn show_extension(app: AppHandle) -> Reply<()> {
    let bundled = app.path().resource_dir().map_err(say)?.join("extension");
    if !bundled.join("manifest.json").exists() {
        return Err("The extension is missing here".into());
    }
    app.opener().reveal_item_in_dir(bundled).map_err(say)
}

#[tauri::command]
async fn finish_setup(core: Shared<'_>) -> Reply<()> {
    core.db.save_setting(SET_UP, "yes").map_err(say)
}

/// Gets the new version, closes the app and opens it again.
#[tauri::command]
async fn install_update(app: AppHandle, core: Shared<'_>, channel: Channel<Download>) -> Reply<()> {
    let last = Mutex::new(std::time::Instant::now());
    let tell = |done, total| {
        let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
        if last.elapsed() > Duration::from_millis(200) || done == total {
            *last = std::time::Instant::now();
            let _ = channel.send(Download { done, total });
        }
    };
    update::install(&core, tell).await.map_err(say)?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
async fn set_updates(core: Shared<'_>, on: bool) -> Reply<()> {
    core.db.save_setting("updates", if on { "on" } else { "off" }).map_err(say)
}

/// If it may count how often it is used.
#[tauri::command]
async fn set_usage(core: Shared<'_>, on: bool) -> Reply<()> {
    usage::choose(&core.db, on).map_err(say)
}

/// The button in the morning note
#[tauri::command]
fn show_app(app: AppHandle) {
    magic::close(&app);
    show_window(&app);
}

/// If a big download could cost the user money
#[tauri::command]
async fn is_metered() -> bool {
    tokio::task::spawn_blocking(network::is_metered).await.unwrap_or(false)
}

/// What is there already stays, so it goes on from there.
#[tauri::command]
fn pause_download(session: Managed<'_, Session>) {
    session.pause.notify_waiters();
}

/// Downloads what a model still needs, then lets it write. Without internet it waits for it. With `search` for a model it
/// gets only what finds things, for users of a bigger AI.
#[tauri::command]
async fn use_mind(
    core: Shared<'_>,
    session: Managed<'_, Session>,
    mind: String,
    channel: Channel<Download>,
) -> Reply<()> {
    let name = mind;
    let mind = match name.as_str() {
        "search" => None,
        id => Some(Mind::by_id(id).ok_or("There is no such model")?),
    };
    if session.downloading.swap(true, Ordering::SeqCst) {
        return Err("Already downloading".into());
    }
    let come = |done, total| {
        *session.coming.lock().unwrap() = Some(Coming { mind: name.clone(), done, total });
    };
    come(0, 0);
    let last = Mutex::new(std::time::Instant::now());
    let result = match reqwest::Client::builder().read_timeout(Duration::from_secs(60)).build() {
        Ok(http) => {
            let tell = |done, total| {
                let mut last = last.lock().unwrap();
                if last.elapsed() > Duration::from_millis(200) || done == total {
                    *last = std::time::Instant::now();
                    come(done, total);
                    let _ = channel.send(Download { done, total });
                }
            };
            let work = async {
                loop {
                    match models::download_missing(&http, &core.paths, mind, &tell).await {
                        Err(error) if models::is_offline(&error) => {
                            come(0, 0);
                            let _ = channel.send(Download { done: 0, total: 0 });
                            tokio::time::sleep(Duration::from_secs(10)).await;
                        }
                        done => break done,
                    }
                }
            };
            tokio::select! {
                done = work => done,
                () = session.pause.notified() => Err(anyhow::anyhow!("Paused")),
            }
        }
        Err(error) => Err(error.into()),
    };
    *session.coming.lock().unwrap() = None;
    session.downloading.store(false, Ordering::SeqCst);
    result.map_err(say)?;
    if let Some(mind) = mind {
        core.use_mind(mind).await.map_err(say)?;
    }
    core.rescan();
    warm_up(core.inner().clone());
    Ok(())
}

/// Loads what it needs in the background so the first question is quick.
fn warm_up(core: Arc<Core>) {
    if core.is_ready() {
        tauri::async_runtime::spawn(async move {
            let _ = core.engine.warm_embed().await;
            let _ = core.wake().await;
        });
    }
}

/// Drafts a reply to whatever the user copied last.
fn reply_to_copied(app: &AppHandle) {
    let copied = app.clipboard().read_text().unwrap_or_default();
    show_window(app);
    if !copied.trim().is_empty() {
        let _ = app.emit("reply-to", chat::cut(copied.trim(), 5000));
    }
}

fn show_window(app: &AppHandle) {
    if let Some(core) = app.try_state::<Arc<Core>>() {
        usage::count(&core.db, Used::Opened);
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        let _ = window.emit("focus-search", ());
    }
}

/// Old versions read chats through another app and kept its token. It is of no use anymore.
fn forget_old_token(data: &std::path::Path) {
    let place = data.to_string_lossy().into_owned();
    std::thread::spawn(move || {
        #[cfg(windows)]
        if let Ok(entry) = keyring::Entry::new("Local Search Beeper", &place) {
            let _ = entry.delete_credential();
        }
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("/usr/bin/security")
            .args(["delete-generic-password", "-s", "Local Search Beeper", "-a", &place])
            .output();
    });
}

/// The setting that says the user went through the setup
const SET_UP: &str = "set up";

/// Passed when the computer starts the app and not the user.
const QUIETLY: &str = "--quietly";

/// A Mac starts the app from the place it was in when the user switched that on, and an update can give it a new name.
#[cfg(target_os = "macos")]
fn keep_autostart(app: &tauri::AppHandle) {
    let Ok(home) = app.path().home_dir() else { return };
    let old = home.join("Library/LaunchAgents/Ardent.plist");
    let auto = app.autolaunch();
    if (old.exists() || auto.is_enabled().unwrap_or(false)) && auto.enable().is_ok() {
        let _ = std::fs::remove_file(old);
    }
}

/// The icon near the clock, or at the top on a Mac. The shortcuts work while the window is closed, so this is the way
/// out.
fn add_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    let open = MenuItem::with_id(app, "open", "Open", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let mut tray = TrayIconBuilder::new()
        .tooltip("Entopia")
        .menu(&Menu::with_items(app, &[&open, &quit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| if event.id() == "quit" { app.exit(0) } else { show_window(app) })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Runs without a window, for an AI that wants to use the browser.
pub fn serve_tools(data: Option<std::ffi::OsString>) {
    if let Some(data) = data {
        tools::serve(data.into());
    }
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show_window(app)))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_autostart::Builder::new().args([QUIETLY]).build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        if shortcut.key == Code::KeyR { reply_to_copied(app) } else { show_window(app) }
                    }
                })
                .build(),
        )
        .manage(Session {
            question: Mutex::default(),
            downloading: AtomicBool::default(),
            coming: Mutex::default(),
            pause: tokio::sync::Notify::new(),
            opening: tokio::sync::Semaphore::new(2),
        })
        .setup(|app| {
            let data = match std::env::var_os("ENTOPIA_DATA").or_else(|| std::env::var_os("ARDENT_DATA")) {
                Some(path) => path.into(),
                None if store::is_store() => store::data()?,
                None => app.path().app_local_data_dir()?,
            };
            let data: std::path::PathBuf = data;
            forget_old_token(&data);
            usage::watch_crashes(&data);
            let core = Core::new(paths::Paths::new(data, app.path().resource_dir().ok()))?;
            app.manage(core.clone());
            // Whoever used it before there were steps to go through does not need them
            if core.db.setting(SET_UP)?.is_empty()
                && core.is_ready()
                && !(core.db.folders()?.is_empty() && core.db.app_counts()?.is_empty())
            {
                core.db.save_setting(SET_UP, "yes")?;
            }

            // Another app may already own the shortcut, which is fine
            let main_key = if cfg!(target_os = "macos") { Modifiers::SUPER } else { Modifiers::CONTROL };
            let _ = app.global_shortcut().register(Shortcut::new(Some(main_key | Modifiers::SHIFT), Code::Space));
            let _ = app.global_shortcut().register(Shortcut::new(Some(main_key | Modifiers::ALT), Code::KeyR));

            let quietly =
                std::env::args().any(|a| a == QUIETLY) || (store::is_store() && store::was_started_by_windows());
            if !quietly {
                warm_up(core.clone());
                usage::count(&core.db, Used::Opened);
                if let Some(window) = app.get_webview_window("main") {
                    window.show()?;
                }
            }
            #[cfg(target_os = "macos")]
            keep_autostart(app.handle());
            app.manage(magic::Magic::default());
            add_tray(app)?;
            // Everything else works without it
            let _ = magic::listen(app.handle());
            let handle = app.handle().clone();
            let indexer = core.clone();
            tauri::async_runtime::spawn(async move {
                indexer
                    .index_forever(|| {
                        let _ = handle.emit("changed", ());
                    })
                    .await;
            });
            let handle = app.handle().clone();
            let watcher = core.clone();
            tauri::async_runtime::spawn(async move {
                reader::run(&watcher, move || {
                    let _ = handle.emit("changed", ());
                })
                .await;
            });
            let handle = app.handle().clone();
            let learner = core.clone();
            tauri::async_runtime::spawn(async move {
                memory::learn_forever(&learner, || {
                    let _ = handle.emit("changed", ());
                })
                .await;
            });
            let handle = app.handle().clone();
            let dates = core.clone();
            tauri::async_runtime::spawn(async move {
                calendar::run(&dates, || {
                    let _ = handle.emit("changed", ());
                })
                .await;
            });
            let handle = app.handle().clone();
            let accounts = core.clone();
            tauri::async_runtime::spawn(async move {
                connect::run(&accounts, || {
                    let _ = handle.emit("changed", ());
                })
                .await;
            });
            let handle = app.handle().clone();
            let mut waking = core.engine.waking();
            tauri::async_runtime::spawn(async move {
                while waking.changed().await.is_ok() {
                    let now = waking.borrow_and_update().map(|w| w.told());
                    let _ = handle.emit("waking", now);
                }
            });
            let handle = app.handle().clone();
            let browsers = core.clone();
            tauri::async_runtime::spawn(async move {
                browser::run(&browsers, move || {
                    let _ = handle.emit("browser", ());
                })
                .await;
            });
            let handle = app.handle().clone();
            let updater = core.clone();
            tauri::async_runtime::spawn(async move {
                update::run(&updater, || {
                    let _ = handle.emit("changed", ());
                })
                .await;
            });
            let counter = core.clone();
            tauri::async_runtime::spawn(async move { usage::run(&counter).await });
            let handle = app.handle().clone();
            let greeter = core.clone();
            tauri::async_runtime::spawn(async move { magic::greet(&handle, &greeter).await });
            // The model leaves the memory after a while. It comes back as soon as the user does.
            if let Some(window) = app.get_webview_window("main") {
                let waker = core.clone();
                let app = app.handle().clone();
                window.on_window_event(move |event| match event {
                    tauri::WindowEvent::Focused(true) if waker.is_asleep() => {
                        warm_up(waker.clone());
                    }
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        if magic::is_on(&waker) {
                            api.prevent_close();
                            magic::stay(&app);
                        } else {
                            app.exit(0);
                        }
                    }
                    _ => {}
                });
            }
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    core.engine.unload_chat_if_idle(Duration::from_secs(15 * 60)).await;
                    // Brings search by meaning back if the engine could not start earlier
                    if matches!(core.engine.embed_state(), State::Failed | State::Off)
                        && core.is_ready()
                    {
                        let _ = core.engine.warm_embed().await;
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            status,
            waking,
            outside,
            connect_chatgpt,
            stop_chatgpt,
            connect_key,
            disconnect_outside,
            pick_brain,
            connections,
            add_google_file,
            connect_google,
            stop_connecting,
            disconnect,
            look_for_plan,
            sign_in_plan,
            connect_plan,
            read_accounts,
            finish_setup,
            open_page,
            browser_state,
            allow_browser,
            forget_browser,
            show_extension,
            add_folder,
            remove_folder,
            read_everything,
            leave_out,
            take_back,
            rescan,
            hurry,
            problems,
            ask,
            stop_answer,
            chats,
            turns,
            delete_chat,
            memory,
            save_memory,
            learn,
            apps,
            app_chats,
            read_app,
            read_in_front,
            stop_reading,
            switch_app,
            known_chats,
            forget_chat,
            allow_chat,
            forget_app,
            forget_everything,
            page_picture,
            open_file,
            show_in_folder,
            waiting,
            write_reply,
            change_reply,
            skip_reply,
            put_reply,
            today,
            calendars,
            add_calendar,
            forget_calendar,
            show_app,
            install_update,
            set_updates,
            set_usage,
            use_mind,
            pause_download,
            is_metered,
            save_name,
            set_magic,
            set_web,
            assistants,
            connect_assistant,
            copy_setup,
            set_at_login,
            permissions,
            ask_permission,
            magic::magic_do,
            magic::magic_close,
            magic::magic_copy,
            magic::magic_size,
            magic::chat_picture,
            accounts,
            set_account,
            magic::magic_open
        ])
        .build(tauri::generate_context!())
        .expect("the app could not start")
        .run(|app, event| match event {
            tauri::RunEvent::Exit => {
                if let Some(core) = app.try_state::<Arc<Core>>() {
                    core.close();
                }
            }
            // A click on the icon in the dock
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { has_visible_windows: false, .. } => show_window(app),
            _ => {}
        });
}
