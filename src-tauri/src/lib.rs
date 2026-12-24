pub mod core;
pub mod db;
pub mod engine;
pub mod extract;
pub mod models;
mod ocr;
pub mod paths;
pub mod search;

use crate::core::{Core, Progress};
use crate::db::{Counts, Folder, Hit, Problem};
use crate::engine::State;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Emitter, Manager, State as Managed};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use tauri_plugin_opener::OpenerExt;

type Shared<'a> = Managed<'a, Arc<Core>>;
type Reply<T> = Result<T, String>;

fn say(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[derive(Default)]
struct Session {
    question: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    downloading: AtomicBool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    models_ready: bool,
    folders: Vec<Folder>,
    counts: Counts,
    progress: Progress,
    search_ready: bool,
    engine_failed: bool,
}

#[derive(Serialize, Clone)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Answer {
    Hits { hits: Vec<Hit> },
    /// The big model has to load first, which takes a moment
    Loading,
    Text { text: String },
    Done,
    Error { message: String },
}

#[derive(Serialize, Clone)]
struct Download {
    done: u64,
    total: u64,
}

#[tauri::command]
async fn status(core: Shared<'_>) -> Reply<Status> {
    Ok(Status {
        models_ready: models::all_present(&core.paths),
        folders: core.db.folder_list(&core.missing_folders()).map_err(say)?,
        counts: core.db.counts().map_err(say)?,
        progress: core.progress(),
        search_ready: core.engine.embed_state() == State::Ready,
        engine_failed: core.engine.embed_state() == State::Failed || core.engine.chat_state() == State::Failed,
    })
}

#[tauri::command]
async fn add_folder(app: AppHandle, core: Shared<'_>) -> Reply<bool> {
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog().file().set_title("Pick a folder to search").pick_folder(move |folder| {
        let _ = send.send(folder);
    });
    let Some(folder) = receive.await.map_err(say)? else { return Ok(false) };
    core.db.add_folder(&folder.into_path().map_err(say)?).map_err(say)?;
    core.rescan();
    Ok(true)
}

#[tauri::command]
async fn remove_folder(core: Shared<'_>, path: String) -> Reply<()> {
    core.db.remove_folder(&path).map_err(say)?;
    core.rescan();
    Ok(())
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

/// Sends matching passages first, then the answer as it is written. A new question replaces the old one.
#[tauri::command]
async fn ask(core: Shared<'_>, session: Managed<'_, Session>, question: String, channel: Channel<Answer>) -> Reply<()> {
    stop(&session);
    let core = core.inner().clone();
    let task = tauri::async_runtime::spawn(async move {
        let _busy = core.start_asking();
        let result = async {
            let hits = search::find(&core, &question).await?;
            channel.send(Answer::Hits { hits: hits.clone() })?;
            if !hits.is_empty() {
                if core.engine.chat_state() != State::Ready {
                    channel.send(Answer::Loading)?;
                    // On its own task, so a newer question does not cancel the loading
                    let loader = core.clone();
                    tauri::async_runtime::spawn(async move { loader.engine.warm_chat(search::SYSTEM).await }).await??;
                }
                search::answer(&core, &question, &hits, |text| {
                    let _ = channel.send(Answer::Text { text: text.to_string() });
                })
                .await?;
            }
            anyhow::Ok(())
        };
        let last = match result.await {
            Ok(()) => Answer::Done,
            Err(error) => Answer::Error { message: error.to_string() },
        };
        let _ = channel.send(last);
    });
    *session.question.lock().unwrap() = Some(task);
    Ok(())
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
async fn page_picture(core: Shared<'_>, file_id: i64, page: Option<u32>) -> Reply<Response> {
    let path = indexed_path(&core, file_id)?;
    let library = core.paths.pdfium();
    let picture = tokio::task::spawn_blocking(move || extract::page_picture(path.as_ref(), page, &library)).await;
    Ok(Response::new(picture.map_err(say)?.map_err(say)?))
}

/// Only files in the index can be opened, whatever the window asks for.
fn indexed_path(core: &Core, file_id: i64) -> Reply<String> {
    let path = core.db.file_path(file_id).map_err(say)?.ok_or("That file is no longer in your folders")?;
    if !path.exists() {
        return Err("That file was moved or deleted".into());
    }
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
async fn open_file(app: AppHandle, core: Shared<'_>, file_id: i64) -> Reply<()> {
    app.opener().open_path(indexed_path(&core, file_id)?, None::<&str>).map_err(say)
}

#[tauri::command]
async fn show_in_folder(app: AppHandle, core: Shared<'_>, file_id: i64) -> Reply<()> {
    app.opener().reveal_item_in_dir(indexed_path(&core, file_id)?).map_err(say)
}

#[tauri::command]
async fn download_models(core: Shared<'_>, session: Managed<'_, Session>, channel: Channel<Download>) -> Reply<()> {
    if session.downloading.swap(true, Ordering::SeqCst) {
        return Err("Already downloading".into());
    }
    let last = Mutex::new(std::time::Instant::now());
    let result = match reqwest::Client::builder().read_timeout(Duration::from_secs(60)).build() {
        Ok(http) => {
            models::download_missing(&http, &core.paths, |done, total| {
                let mut last = last.lock().unwrap();
                if last.elapsed() > Duration::from_millis(200) || done == total {
                    *last = std::time::Instant::now();
                    let _ = channel.send(Download { done, total });
                }
            })
            .await
        }
        Err(error) => Err(error.into()),
    };
    session.downloading.store(false, Ordering::SeqCst);
    result.map_err(say)?;
    core.rescan();
    warm_up(core.inner().clone());
    Ok(())
}

/// Loads both models in the background so the first question is quick.
fn warm_up(core: Arc<Core>) {
    if models::all_present(&core.paths) {
        tauri::async_runtime::spawn(async move {
            let _ = core.engine.warm_embed().await;
            let _ = core.engine.warm_chat(search::SYSTEM).await;
        });
    }
}

fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        let _ = window.emit("focus-search", ());
    }
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show_window(app)))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _, event| {
                    if event.state() == ShortcutState::Pressed {
                        show_window(app);
                    }
                })
                .build(),
        )
        .manage(Session::default())
        .setup(|app| {
            let data = match std::env::var_os("LOCAL_SEARCH_DATA") {
                Some(path) => path.into(),
                None => app.path().app_local_data_dir()?,
            };
            let core = Core::new(paths::Paths::new(data, app.path().resource_dir().ok()))?;
            app.manage(core.clone());

            // Another app may already own the shortcut, which is fine
            let main_key = if cfg!(target_os = "macos") { Modifiers::SUPER } else { Modifiers::CONTROL };
            let _ = app.global_shortcut().register(Shortcut::new(Some(main_key | Modifiers::SHIFT), Code::Space));

            warm_up(core.clone());
            let handle = app.handle().clone();
            let indexer = core.clone();
            tauri::async_runtime::spawn(async move {
                indexer
                    .index_forever(|| {
                        let _ = handle.emit("changed", ());
                    })
                    .await;
            });
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    core.engine.unload_chat_if_idle(Duration::from_secs(15 * 60)).await;
                    // Brings search by meaning back if the engine could not start earlier
                    if matches!(core.engine.embed_state(), State::Failed | State::Off) && models::all_present(&core.paths) {
                        let _ = core.engine.warm_embed().await;
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            status,
            add_folder,
            remove_folder,
            rescan,
            problems,
            ask,
            stop_answer,
            page_picture,
            open_file,
            show_in_folder,
            download_models
        ])
        .build(tauri::generate_context!())
        .expect("the app could not start")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(core) = app.try_state::<Arc<Core>>() {
                    core.close();
                }
            }
        });
}
