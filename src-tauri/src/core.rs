use crate::apps::reader::Reader;
use crate::connect::Connect;
use crate::db::{CRASHED, Counts, Db, Folder};
use crate::engine::{Engine, Pace, State};
use crate::{everywhere, extract, memory};
use crate::memory::Learner;
use crate::models::Mind;
use crate::paths::Paths;
use anyhow::Result;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::sync::Notify;

/// Everything the app does, without the window around it.
pub struct Core {
    pub paths: Paths,
    pub db: Db,
    pub engine: Engine,
    pub learner: Learner,
    pub reader: Reader,
    /// Accounts that mails, meetings and documents come from
    pub connect: Connect,
    /// ChatGPT, Claude and the other big ones, if the user connected one
    pub outside: crate::outside::Outside,
    /// The extension in Chrome, once the user connected it
    pub browser: crate::browser::Browser,
    /// The model that writes
    mind: Mutex<&'static Mind>,
    /// The bigger AI that writes instead, if the user picked one
    brain: Mutex<Option<crate::outside::Mind>>,
    progress: Mutex<Progress>,
    /// Goes up whenever folders change, so a running pass knows it is out of date
    generation: AtomicU64,
    wake: Notify,
    /// How often someone asked to try unreadable files again, and which of those asks has been handled.
    /// Trying them on every pass would never let the computer rest.
    retry: AtomicU64,
    retried: AtomicU64,
    /// The file being read right now
    current: Mutex<Option<String>>,
    /// Folders the last pass could not find
    missing: Mutex<Vec<PathBuf>>,
    /// Questions being answered right now. Indexing waits for them.
    asking: AtomicUsize,
    /// The user wants the files learned soon, also while they work
    hurry: AtomicBool,
    /// When they were counted, how long that took, and what the database was like
    figures: Mutex<Option<(Instant, Duration, u64, Figures)>>,
    /// A newer version, if there is one
    pub update: Mutex<Option<crate::update::Release>>,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub reading: Option<String>,
    pub done: usize,
    pub total: usize,
    pub online_only: usize,
    /// Folders the system would not let us open
    pub blocked: usize,
    pub error: Option<String>,
}

struct Found {
    modified: i64,
    size: i64,
}

#[derive(Default)]
struct Scan {
    files: HashMap<PathBuf, Found>,
    /// Cloud files that are not on this computer right now
    online_only: HashSet<PathBuf>,
    /// Places that could not be listed
    blocked: Vec<PathBuf>,
}

pub struct AskGuard<'a>(&'a Core);

impl Drop for AskGuard<'_> {
    fn drop(&mut self) {
        self.0.asking.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Core {
    pub fn new(paths: Paths) -> Result<Arc<Self>> {
        let db = Db::open(&paths.database(), &paths.key)?;
        db.restore_chats()?;
        if let Err(error) = db.drop_doubles() {
            eprintln!("Doubled messages stay: {error:#}");
        }
        if let Err(error) = db.drop_strays() {
            eprintln!("Messages in the wrong chat stay: {error:#}");
        }
        let mind = Mind::chosen(&db.setting("mind")?, &paths);
        let brain = crate::outside::Mind::by_id(&db.setting("brain")?);
        Ok(Arc::new(Self {
            db,
            engine: Engine::new(paths.clone(), mind)?,
            mind: Mutex::new(mind),
            brain: Mutex::new(brain),
            paths,
            learner: Learner::default(),
            reader: Reader::default(),
            connect: Connect::default(),
            outside: Default::default(),
            browser: Default::default(),
            progress: Mutex::default(),
            generation: AtomicU64::new(0),
            wake: Notify::new(),
            retry: AtomicU64::new(1),
            retried: AtomicU64::new(0),
            current: Mutex::default(),
            missing: Mutex::default(),
            asking: AtomicUsize::new(0),
            hurry: AtomicBool::new(false),
            figures: Mutex::default(),
            update: Mutex::default(),
        }))
    }

    pub fn mind(&self) -> &'static Mind {
        *self.mind.lock().unwrap()
    }

    pub async fn use_mind(&self, mind: &'static Mind) -> Result<()> {
        self.db.save_setting("mind", mind.id)?;
        *self.mind.lock().unwrap() = mind;
        self.engine.use_mind(mind).await;
        Ok(())
    }

    pub fn brain(&self) -> Option<crate::outside::Mind> {
        *self.brain.lock().unwrap()
    }

    /// Only for `outside::pick`, which first makes sure that nothing from Google goes along.
    pub async fn set_brain(&self, brain: Option<crate::outside::Mind>) -> Result<()> {
        self.db.save_setting("brain", brain.map_or("", |b| b.id()))?;
        *self.brain.lock().unwrap() = brain;
        if brain.is_some() {
            // Gigabytes of memory that nobody needs now
            self.engine.unload_chat_if_idle(Duration::ZERO).await;
        }
        Ok(())
    }

    /// If everything it needs is there. A bigger AI writes elsewhere, only the search has to be on this computer.
    pub fn is_ready(&self) -> bool {
        match self.brain() {
            Some(_) => crate::models::EMBED.path(&self.paths).is_some(),
            None => self.mind().is_present(&self.paths),
        }
    }

    /// If there is an AI that can write.
    pub fn can_write(&self) -> bool {
        match self.brain() {
            Some(brain) => crate::outside::is_connected(&self.db, brain),
            None => self.mind().is_present(&self.paths),
        }
    }

    /// If it can write at once, without loading first.
    pub fn is_awake(&self) -> bool {
        self.brain().is_some() || self.engine.chat_state() == State::Ready
    }

    /// If it was not even asked to load.
    pub fn is_asleep(&self) -> bool {
        self.brain().is_none() && self.engine.chat_state() == State::Off
    }

    pub async fn wake(&self) -> Result<()> {
        if self.brain().is_some() {
            return Ok(());
        }
        self.engine.warm_chat(&crate::chat::system(self)?).await
    }

    /// Reads the usual rules before the next question comes, which only the AI on this computer needs.
    pub async fn read_ahead(&self) -> Result<()> {
        if self.brain().is_some() {
            return Ok(());
        }
        self.engine.read_ahead(&crate::chat::system(self)?).await
    }

    /// Streams what the AI of the user writes next. With a `schema` the text is JSON of that shape, or fits the grammar in it.
    pub async fn generate(
        &self,
        messages: &serde_json::Value,
        max_tokens: u32,
        schema: Option<&serde_json::Value>,
        on_text: impl FnMut(&str),
    ) -> Result<()> {
        const SHORT: u32 = 300;
        match self.brain() {
            Some(brain) => {
                let is_short = max_tokens <= SHORT || schema.is_some();
                self.outside.write(&self.db, brain, messages, is_short, schema, on_text).await
            }
            None => self.engine.generate(messages, max_tokens, schema, on_text).await,
        }
    }

    pub fn progress(&self) -> Progress {
        self.progress.lock().unwrap().clone()
    }

    /// The numbers every page shows.
    pub fn figures(&self) -> Result<Figures> {
        /// In a big index counting takes a while, and the pages ask several times a second
        const EVERY: u32 = 12;
        // Whoever comes second waits for the first one and takes the same numbers
        let mut last = self.figures.lock().unwrap_or_else(|e| e.into_inner());
        let state = self.db.state();
        if let Some((counted, took, before, figures)) = &*last
            && (*before == state || counted.elapsed() < *took * EVERY)
        {
            let mut figures = figures.clone();
            let missing = self.missing_folders();
            figures.folders.iter_mut().for_each(|f| f.missing = missing.iter().any(|m| *m == Path::new(&f.path)));
            return Ok(figures);
        }
        let start = Instant::now();
        let learned = self.db.learning_counts()?;
        let figures = Figures {
            folders: self.db.folder_list(&self.missing_folders())?,
            counts: self.db.counts()?,
            learned,
            people: self.db.app_counts()?.iter().map(|c| c.chats).sum(),
        };
        *last = Some((Instant::now(), start.elapsed(), state, figures.clone()));
        Ok(figures)
    }

    pub fn start_asking(&self) -> AskGuard<'_> {
        self.asking.fetch_add(1, Ordering::SeqCst);
        AskGuard(self)
    }

    pub fn missing_folders(&self) -> Vec<PathBuf> {
        self.missing.lock().unwrap().clone()
    }

    /// Stops the engine, and notes that a file being read now did nothing wrong.
    pub fn close(&self) {
        self.engine.shutdown();
        if let Some(path) = self.current.lock().unwrap().take() {
            let _ = self.db.end_reading(&path);
        }
    }

    /// Tells the indexer that something new is waiting.
    pub fn nudge(&self) {
        self.wake.notify_one();
    }

    /// Asks the indexer to look at the folders again.
    pub fn rescan(&self) {
        self.retry.fetch_add(1, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.wake.notify_one();
    }

    /// Runs for as long as the app is open.
    pub async fn index_forever(&self, changed: impl Fn()) {
        loop {
            let error = self.index_once(&changed).await.err().map(|e| e.to_string());
            {
                let mut progress = self.progress.lock().unwrap();
                let (online_only, blocked) = (progress.online_only, progress.blocked);
                *progress = Progress { online_only, blocked, error, ..Default::default() };
            }
            changed();
            // Also picks up files that changed while the app was open
            let _ = tokio::time::timeout(Duration::from_secs(180), self.wake.notified()).await;
        }
    }

    /// Brings the index up to date, starting over if the folders change halfway.
    pub async fn index_once(&self, changed: &impl Fn()) -> Result<()> {
        loop {
            let generation = self.generation.load(Ordering::SeqCst);
            if self.read_files(generation, changed).await? && self.embed_waiting(generation, changed).await? {
                return Ok(());
            }
        }
    }

    fn outdated(&self, generation: u64) -> bool {
        self.generation.load(Ordering::SeqCst) != generation
    }

    async fn read_files(&self, generation: u64, changed: &impl Fn()) -> Result<bool> {
        everywhere::look(&self.db)?;
        let (folders, left_out) = (self.db.folders()?, everywhere::left_out(&self.db)?);
        let everything = everywhere::is_on(&self.db)?;
        // A folder that is gone may be an unplugged drive, so its files stay
        let (scan, absent) = tokio::task::spawn_blocking(move || {
            let (present, absent): (Vec<_>, Vec<_>) = folders.into_iter().partition(|f| f.is_dir());
            (scan(&present, &left_out, everything), absent)
        })
        .await?;
        *self.missing.lock().unwrap() = absent.clone();
        {
            let mut progress = self.progress.lock().unwrap();
            progress.online_only = scan.online_only.len();
            progress.blocked = scan.blocked.len();
        }

        let asked = self.retry.load(Ordering::SeqCst);
        let retry = asked != self.retried.load(Ordering::SeqCst);
        let mut known = self.db.stamps()?;
        let mut stale = Vec::new();
        for (path, file) in scan.files {
            let key = path.to_string_lossy().into_owned();
            let same = known
                .remove(&key)
                .is_some_and(|s| s.modified == file.modified && s.size == file.size && !(s.failed && retry));
            if !same {
                stale.push((key, path, file));
            }
        }
        // Not seeing a file only means it was deleted if we could really look
        let unsure: Vec<&PathBuf> = absent.iter().chain(&scan.blocked).collect();
        for (path, stamp) in known {
            let path = Path::new(&path);
            if !scan.online_only.contains(path) && !unsure.iter().any(|place| path.starts_with(place)) {
                self.db.remove_file(stamp.id)?;
            }
        }
        // Reading a picture takes longer and it rarely has the answer, so those come last
        let is_picture = |path: &Path| extract::kind_of(path) == Some(extract::Kind::Image);
        stale.sort_by_key(|(_, path, f)| (is_picture(path), std::cmp::Reverse(f.modified)));
        changed();

        let total = stale.len();
        for (done, (key, path, file)) in stale.into_iter().enumerate() {
            self.wait_for_questions().await;
            if self.outdated(generation) {
                return Ok(false);
            }
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            {
                let mut progress = self.progress.lock().unwrap();
                progress.reading = Some(name.clone());
                progress.done = done;
                progress.total = total;
            }
            changed();
            let start = Instant::now();
            *self.current.lock().unwrap() = Some(key.clone());
            // A crash inside a file reader cannot be caught, only noticed on the next start
            let content = if self.db.begin_reading(&key, file.modified)? >= 2 {
                Err(CRASHED.to_string())
            } else {
                let pdfium = self.paths.pdfium();
                let is_picture = extract::kind_of(&path) == Some(extract::Kind::Image);
                let path = path.clone();
                let read = move || {
                    let _low = memory::Background::begin();
                    extract::passages(&path, &pdfium)
                };
                match tokio::task::spawn_blocking(read).await {
                    // Photos rarely have text in them and can still be shown
                    Ok(Ok(sections)) if sections.is_empty() && !is_picture => Err(NO_TEXT.to_string()),
                    Ok(result) => result.map_err(|e| e.to_string()),
                    Err(_) => Err("The file is damaged".to_string()),
                }
            };
            self.db.end_reading(&key)?;
            *self.current.lock().unwrap() = None;
            // Locked by another program, or its drive was unplugged. What is known stays, the next pass tries again.
            let opens = path.clone();
            if content.is_err() && !tokio::task::spawn_blocking(move || std::fs::File::open(opens).is_ok()).await? {
                self.progress.lock().unwrap().blocked += 1;
                continue;
            }
            // Its folder may have been removed in the meantime
            if self.db.folders()?.iter().any(|folder| path.starts_with(folder))
                && !everywhere::left_out(&self.db)?.iter().any(|folder| path.starts_with(folder))
            {
                self.db.save_file(&key, &name, file.modified, file.size, &content)?;
            }
            self.save_battery(start.elapsed()).await;
        }
        self.retried.store(asked, Ordering::SeqCst);
        self.progress.lock().unwrap().reading = None;
        changed();
        Ok(true)
    }

    async fn embed_waiting(&self, generation: u64, changed: &impl Fn()) -> Result<bool> {
        if crate::models::EMBED.path(&self.paths).is_none() {
            return Ok(true);
        }
        // Finding the next ones is slow in a big index, so take many at once
        let mut queue = std::collections::VecDeque::new();
        loop {
            self.wait_for_questions().await;
            if self.outdated(generation) {
                return Ok(false);
            }
            if queue.is_empty() {
                queue.extend(self.db.waiting(256)?);
            }
            if queue.is_empty() {
                self.hurry.store(false, Ordering::SeqCst);
                self.engine.set_pace(Pace::Gentle).await;
                return Ok(true);
            }
            // The engine can take a while to start, and a newly added folder should not wait for it
            if self.engine.embed_state() == State::Starting {
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
            // While the user works only one goes in, so a question never waits for long behind it
            let is_full = !cfg!(windows) || self.is_hurrying() || memory::is_resting();
            let (pace, most) = if is_full { (Pace::Full, 4) } else { (Pace::Gentle, 1) };
            self.engine.set_pace(pace).await;
            let start = Instant::now();
            let batch: Vec<_> = queue.drain(..queue.len().min(most)).collect();
            let texts: Vec<String> = batch.iter().map(|(_, _, text)| text.clone()).collect();
            let vectors = self.engine.embed_passages(&texts).await?;
            let rows = batch.into_iter().zip(vectors).map(|((chunk, file, _), v)| (chunk, file, v)).collect();
            self.db.save_embeddings(rows)?;
            changed();
            self.save_battery(start.elapsed()).await;
        }
    }

    /// Learns the files as fast as the computer can, or in the background again.
    pub fn set_hurry(&self, on: bool) {
        self.hurry.store(on, Ordering::SeqCst);
    }

    pub fn is_hurrying(&self) -> bool {
        self.hurry.load(Ordering::SeqCst)
    }

    /// Without a cable it rests twice as long as it worked.
    async fn save_battery(&self, worked: Duration) {
        if !self.is_hurrying() && memory::is_on_battery() {
            tokio::time::sleep((worked * 2).min(Duration::from_secs(20))).await;
        }
    }

    pub fn is_asking(&self) -> bool {
        self.asking.load(Ordering::SeqCst) > 0
    }

    pub async fn wait_for_questions(&self) {
        while self.is_asking() {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}

#[derive(Clone)]
pub struct Figures {
    pub folders: Vec<Folder>,
    pub counts: Counts,
    /// How many files the notes cover, and how many are left
    pub learned: (i64, i64),
    pub people: i64,
}

/// Stored for a file that opened fine but has nothing to read.
pub const NO_TEXT: &str = "No readable text in it";

/// With `everything` the user did not pick the folders, so more in them is not worth reading.
fn scan(folders: &[PathBuf], left_out: &[PathBuf], everything: bool) -> Scan {
    let mut scan = Scan::default();
    for folder in folders {
        let walk = walkdir::WalkDir::new(folder).into_iter().filter_entry(|e| {
            !left_out.iter().any(|left| left == e.path())
                && (e.depth() == 0
                    || !(skip(e) || everything && e.file_type().is_dir() && everywhere::is_program(e.path())))
        });
        for entry in walk {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    scan.blocked.push(error.path().unwrap_or(folder).to_path_buf());
                    continue;
                }
            };
            if !entry.file_type().is_file() || extract::kind_of(entry.path()).is_none() {
                continue;
            }
            let path = entry.into_path();
            let Ok(data) = std::fs::metadata(&path) else {
                scan.blocked.push(path);
                continue;
            };
            if everything && everywhere::is_unwanted(&path, data.len()) {
                continue;
            }
            if is_online_only(&data) {
                scan.online_only.insert(path);
                continue;
            }
            let modified = data
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as i64);
            scan.files.insert(path, Found { modified, size: data.len() as i64 });
        }
    }
    scan
}

/// Hidden things, program folders and the lock files Office leaves around.
fn skip(entry: &walkdir::DirEntry) -> bool {
    let name = entry.file_name().to_string_lossy();
    name.starts_with('.')
        || name.starts_with("~$")
        || name.starts_with('$')
        || (entry.file_type().is_dir()
            && (crate::library::junk(entry.path()).is_some()
                || std::fs::metadata(entry.path()).is_ok_and(|data| everywhere::is_hidden(&data))))
}

/// Cloud files that are not on this computer. Opening one would download it.
#[cfg(windows)]
fn is_online_only(data: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    data.file_attributes() & (OFFLINE | RECALL_ON_DATA_ACCESS) != 0
}

#[cfg(not(windows))]
fn is_online_only(data: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // iCloud keeps the size but no blocks on disk
    data.len() > 0 && data.blocks() == 0
}
