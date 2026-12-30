use crate::connect::is_on_disk;
use crate::extract::{Kind, Section, kind_of};
use crate::lock::Key;
use crate::messages;
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, RwLock};

/// Raise this when file reading or splitting changes, so old indexes rebuild themselves.
const VERSION: i64 = 6;
const READERS: usize = 3;

/// Stored for a file that took the whole app down twice, so it is left alone until it changes.
pub const CRASHED: &str = "Reading this file crashed the app, so it is skipped";

pub struct Db {
    connection: Mutex<Connection>,
    /// Ways in for those who only look something up
    readers: Vec<Mutex<Connection>>,
    /// Goes up with everything that can change something
    changes: AtomicU64,
    /// Every embedding, kept in memory by file so a search is one fast pass
    vectors: RwLock<HashMap<i64, Vec<(i64, Vec<f32>)>>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stamp {
    pub id: i64,
    pub modified: i64,
    pub size: i64,
    /// Worth another try when the user asks for one
    pub failed: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub chunk_id: i64,
    pub file_id: i64,
    pub name: String,
    pub path: String,
    pub page: Option<u32>,
    pub label: String,
    pub text: String,
    pub modified: i64,
    /// How the document starts, empty when this passage is the start
    #[serde(skip)]
    pub opening: String,
    /// A picture the user asked to see
    #[serde(default)]
    pub shown: bool,
    /// A draft took a fact from here. Drafts have no [1] marks that could say so.
    #[serde(default)]
    pub used: bool,
}

/// A file, mostly a picture, with its first passage if there is text in it.
pub struct Picture {
    pub file_id: i64,
    pub name: String,
    pub path: String,
    pub modified: i64,
    pub chunk_id: Option<i64>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Problem {
    pub name: String,
    pub path: String,
    pub error: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Folder {
    pub path: String,
    pub files: i64,
    pub missing: bool,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub files: i64,
    pub problems: i64,
    pub chunks: i64,
    pub embedded: i64,
}

/// For an index from before the column was there.
fn add_column(db: &Connection, table: &str, name: &str, kind: &str) -> Result<()> {
    let sql = "SELECT count(*) FROM pragma_table_info(?1) WHERE name = ?2";
    if db.query_row(sql, [table, name], |r| r.get::<_, i64>(0))? == 0 {
        db.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {name} {kind}"))?;
    }
    Ok(())
}

impl Db {
    pub fn open(path: &Path, key: &Key) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let connection = crate::lock::open(path, key)?;
        connection
            .execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")?;
        // These cannot be rebuilt from the files, so they outlive a change of VERSION
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS folders (path TEXT PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS reading (path TEXT PRIMARY KEY, modified INTEGER NOT NULL, tries INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS chats (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 title TEXT NOT NULL,
                 updated INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS turns (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 chat_id INTEGER NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
                 question TEXT NOT NULL,
                 answer TEXT NOT NULL DEFAULT '',
                 sources TEXT NOT NULL DEFAULT '[]',
                 shown TEXT NOT NULL DEFAULT '',
                 writer TEXT NOT NULL DEFAULT ''
             );
             CREATE INDEX IF NOT EXISTS turns_chat ON turns(chat_id);
             CREATE TABLE IF NOT EXISTS talks (
                 id TEXT PRIMARY KEY,
                 title TEXT NOT NULL,
                 app TEXT NOT NULL,
                 direct INTEGER NOT NULL DEFAULT 0,
                 quiet INTEGER NOT NULL DEFAULT 0,
                 never INTEGER NOT NULL DEFAULT 0,
                 seen INTEGER NOT NULL DEFAULT 0,
                 looked INTEGER NOT NULL DEFAULT 0,
                 face TEXT
             );
             CREATE TABLE IF NOT EXISTS messages (
                 chat_id TEXT NOT NULL REFERENCES talks(id) ON DELETE CASCADE,
                 id TEXT NOT NULL,
                 time INTEGER NOT NULL,
                 sender TEXT NOT NULL,
                 text TEXT NOT NULL,
                 picture TEXT,
                 PRIMARY KEY (chat_id, id)
             ) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS messages_time ON messages(chat_id, time);
             CREATE TABLE IF NOT EXISTS people (
                 app TEXT NOT NULL,
                 id TEXT NOT NULL,
                 name TEXT NOT NULL,
                 PRIMARY KEY (app, id)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS photos (
                 place TEXT PRIMARY KEY,
                 chat_id TEXT NOT NULL REFERENCES talks(id) ON DELETE CASCADE,
                 jpeg BLOB NOT NULL
             );
             CREATE TABLE IF NOT EXISTS memory (name TEXT PRIMARY KEY, text TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS events (
                 calendar TEXT NOT NULL,
                 start INTEGER NOT NULL,
                 end INTEGER NOT NULL,
                 all_day INTEGER NOT NULL,
                 title TEXT NOT NULL,
                 place TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS events_start ON events(start);
             CREATE TABLE IF NOT EXISTS replies (
                 chat_id TEXT PRIMARY KEY REFERENCES talks(id) ON DELETE CASCADE,
                 time INTEGER NOT NULL,
                 state TEXT NOT NULL,
                 text TEXT NOT NULL,
                 sources TEXT NOT NULL,
                 written INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS learned (
                 path TEXT PRIMARY KEY,
                 modified INTEGER NOT NULL,
                 title TEXT NOT NULL,
                 summary TEXT NOT NULL,
                 useful INTEGER NOT NULL,
                 noted INTEGER NOT NULL
             );",
        )?;
        let version: i64 = connection.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version != VERSION {
            connection.execute_batch(&format!(
                "BEGIN;
                 DROP TABLE IF EXISTS chunks_fts;
                 DROP TABLE IF EXISTS chunks;
                 DROP TABLE IF EXISTS files;
                 CREATE TABLE files (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     path TEXT NOT NULL UNIQUE,
                     name TEXT NOT NULL,
                     modified INTEGER NOT NULL,
                     size INTEGER NOT NULL,
                     error TEXT,
                     opening TEXT NOT NULL DEFAULT ''
                 );
                 CREATE TABLE chunks (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
                     page INTEGER,
                     label TEXT NOT NULL,
                     text TEXT NOT NULL,
                     embedding BLOB
                 );
                 CREATE INDEX chunks_file ON chunks(file_id);
                 CREATE INDEX chunks_waiting ON chunks(id) WHERE embedding IS NULL;
                 CREATE VIRTUAL TABLE chunks_fts USING fts5(
                     name, text,
                     tokenize = \"porter unicode61 remove_diacritics 2 categories 'L* N* Co Mn Mc'\"
                 );
                 PRAGMA user_version = {VERSION};
                 COMMIT;"
            ))?;
        }
        crate::messages::take_over(&connection)?;
        crate::messages::add_people(&connection)?;
        crate::messages::drop_events(&connection)?;
        add_column(&connection, "turns", "shown", "TEXT NOT NULL DEFAULT ''")?;
        add_column(&connection, "turns", "writer", "TEXT NOT NULL DEFAULT ''")?;
        add_column(&connection, "talks", "looked", "INTEGER NOT NULL DEFAULT 0")?;
        add_column(&connection, "replies", "written", "INTEGER NOT NULL DEFAULT 0")?;
        // Older versions counted a photo without text as a problem
        for ending in ["png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff"] {
            connection.execute(
                "UPDATE files SET error = NULL WHERE error = ?1 AND path LIKE '%.' || ?2",
                [crate::core::NO_TEXT, ending],
            )?;
        }
        let mut vectors: HashMap<i64, Vec<(i64, Vec<f32>)>> = HashMap::new();
        {
            let mut query =
                connection.prepare("SELECT file_id, id, embedding FROM chunks WHERE embedding IS NOT NULL")?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let blob: Vec<u8> = row.get(2)?;
                vectors.entry(row.get(0)?).or_default().push((row.get(1)?, from_blob(&blob)));
            }
        }
        // One in memory can't be opened twice
        let readers = if path == Path::new(":memory:") { 0 } else { READERS };
        let reader = |_| -> Result<Mutex<Connection>> {
            let reader = crate::lock::open(path, key)?;
            reader.execute_batch("PRAGMA query_only = ON;")?;
            Ok(Mutex::new(reader))
        };
        let readers = (0..readers).map(reader).collect::<Result<_>>()?;
        Ok(Self { connection: Mutex::new(connection), readers, changes: AtomicU64::new(0), vectors: RwLock::new(vectors) })
    }

    /// For writing, one at a time.
    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        self.changes.fetch_add(1, Ordering::SeqCst);
        self.connection.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// For looking something up, which does not wait until the files that are being read are saved.
    pub(crate) fn read(&self) -> MutexGuard<'_, Connection> {
        let free = self.readers.iter().find_map(|r| r.try_lock().ok());
        free.or_else(|| Some(self.readers.first()?.lock().unwrap_or_else(|e| e.into_inner()))).unwrap_or_else(|| self.lock())
    }

    /// Another number whenever something was saved since the last time.
    pub fn state(&self) -> u64 {
        self.changes.load(Ordering::SeqCst)
    }

    /// Empty if it was never set.
    pub fn setting(&self, name: &str) -> Result<String> {
        let db = self.read();
        let value = db.query_row("SELECT value FROM settings WHERE name = ?1", [name], |r| r.get(0)).optional()?;
        Ok(value.unwrap_or_default())
    }

    pub fn save_setting(&self, name: &str, value: &str) -> Result<()> {
        self.lock().execute("INSERT OR REPLACE INTO settings (name, value) VALUES (?1, ?2)", [name, value])?;
        Ok(())
    }

    pub fn folders(&self) -> Result<Vec<PathBuf>> {
        let db = self.read();
        let mut query = db.prepare("SELECT path FROM folders ORDER BY path")?;
        let rows = query.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?.into_iter().map(PathBuf::from).collect())
    }

    /// `missing` comes from the last scan. Looking at the disk here could hang on a dead network drive.
    pub fn folder_list(&self, missing: &[PathBuf]) -> Result<Vec<Folder>> {
        let folders = self.folders()?;
        let db = self.read();
        let mut query =
            db.prepare_cached("SELECT count(*) FROM files WHERE path >= ?1 AND path < ?2 AND error IS NULL")?;
        let mut list = Vec::new();
        for folder in folders {
            let path = folder.to_string_lossy().into_owned();
            // Everything inside sorts between "folder/" and the same text ending in the next character
            let inside = path.trim_end_matches(std::path::MAIN_SEPARATOR);
            let start = format!("{inside}{}", std::path::MAIN_SEPARATOR);
            let end = format!("{inside}{}", (std::path::MAIN_SEPARATOR as u8 + 1) as char);
            let files = query.query_row([start, end], |r| r.get(0))?;
            list.push(Folder { files, missing: missing.contains(&folder), path });
        }
        Ok(list)
    }

    pub fn add_folder(&self, path: &Path) -> Result<()> {
        self.lock().execute("INSERT OR IGNORE INTO folders (path) VALUES (?1)", [path.to_string_lossy()])?;
        Ok(())
    }

    /// Forgets a folder and, right away, every file that no other folder covers.
    pub fn remove_folder(&self, path: &str) -> Result<()> {
        self.lock().execute("DELETE FROM folders WHERE path = ?1", [path])?;
        let folders = self.folders()?;
        let covered = |file: &str| folders.iter().any(|folder| Path::new(file).starts_with(folder));
        self.forget(|path| !is_on_disk(path) || covered(path))?;
        for (file, stamp) in self.stamps()? {
            if !covered(&file) {
                self.remove_file(stamp.id)?;
            }
        }
        Ok(())
    }

    /// Leaves nothing behind but the settings.
    pub fn forget_everything(&self) -> Result<()> {
        let db = self.lock();
        db.execute_batch(
            "PRAGMA secure_delete = ON;
             BEGIN;
             DELETE FROM chunks_fts;
             DELETE FROM files;
             DELETE FROM folders;
             DELETE FROM reading;
             DELETE FROM turns;
             DELETE FROM chats;
             DELETE FROM messages;
             DELETE FROM photos;
             DELETE FROM people;
             DELETE FROM talks;
             DELETE FROM memory;
             DELETE FROM learned;
             DELETE FROM events;
             DELETE FROM replies;
             DELETE FROM settings WHERE name IN ('name', 'reads', 'calendars', 'inbox', 'greeted', 'accounts',
                 'google', 'plan', 'everything', 'left_out', 'chatgpt', 'chatgpt app', 'gemini key', 'grok key', 'deepseek key', 'kimi key',
                 'claude key', 'brain', 'read elsewhere');
             UPDATE settings SET value = json_remove(value, '$.id', '$.days') WHERE name = 'usage state';
             COMMIT;
             VACUUM;
             PRAGMA wal_checkpoint(TRUNCATE);
             PRAGMA secure_delete = OFF;",
        )?;
        drop(db);
        self.vectors.write().unwrap_or_else(|e| e.into_inner()).clear();
        Ok(())
    }

    /// Notes that a file is about to be read. Returns how many earlier tries never finished.
    pub fn begin_reading(&self, path: &str, modified: i64) -> Result<i64> {
        let db = self.lock();
        let before: Option<i64> = db
            .query_row("SELECT tries FROM reading WHERE path = ?1 AND modified = ?2", params![path, modified], |r| {
                r.get(0)
            })
            .optional()?;
        let before = before.unwrap_or(0);
        db.execute("INSERT OR REPLACE INTO reading VALUES (?1, ?2, ?3)", params![path, modified, before + 1])?;
        Ok(before)
    }

    /// Clears the note from `begin_reading`. Only for this file, others may still be the ones that crash.
    pub fn end_reading(&self, path: &str) -> Result<()> {
        self.lock().execute("DELETE FROM reading WHERE path = ?1", [path])?;
        Ok(())
    }

    /// Real files only. Chats and documents from an account are not on the disk, so they would look deleted.
    pub fn stamps(&self) -> Result<HashMap<String, Stamp>> {
        let db = self.read();
        let mut query = db.prepare(
            "SELECT path, id, modified, size, error IS NOT NULL AND error <> ?1
             FROM files WHERE path NOT LIKE ?2 || '%' AND path NOT LIKE ?3 || '%'",
        )?;
        let rows = query.query_map([CRASHED, messages::PREFIX, crate::connect::FILE], |r| {
            Ok((r.get(0)?, Stamp { id: r.get(1)?, modified: r.get(2)?, size: r.get(3)?, failed: r.get(4)? }))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remove_file(&self, id: i64) -> Result<()> {
        let mut db = self.lock();
        let change = db.transaction()?;
        change.execute("DELETE FROM chunks_fts WHERE rowid IN (SELECT id FROM chunks WHERE file_id = ?1)", [id])?;
        change.execute("DELETE FROM learned WHERE path = (SELECT path FROM files WHERE id = ?1)", [id])?;
        change.execute("DELETE FROM files WHERE id = ?1", [id])?;
        change.commit()?;
        self.vectors.write().unwrap().remove(&id);
        Ok(())
    }

    /// Stores a freshly read file in place of whatever was known about it.
    pub fn save_file(
        &self,
        path: &str,
        name: &str,
        modified: i64,
        size: i64,
        content: &std::result::Result<Vec<Section>, String>,
    ) -> Result<()> {
        let opening = content.as_ref().map(|s| crate::extract::opening(Path::new(path), s)).unwrap_or_default();
        let mut db = self.lock();
        let old: Option<i64> = db.query_row("SELECT id FROM files WHERE path = ?1", [path], |r| r.get(0)).optional()?;
        let change = db.transaction()?;
        // Passages that did not change keep their embedding, a chat grows with every message
        let mut kept: HashMap<(String, String), Vec<u8>> = HashMap::new();
        if let Some(id) = old {
            let mut query = change
                .prepare("SELECT label, text, embedding FROM chunks WHERE file_id = ?1 AND embedding IS NOT NULL")?;
            let rows = query.query_map([id], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?;
            kept = rows.collect::<rusqlite::Result<_>>()?;
        }
        let mut vectors = Vec::new();
        if let Some(id) = old {
            change.execute("DELETE FROM chunks_fts WHERE rowid IN (SELECT id FROM chunks WHERE file_id = ?1)", [id])?;
            change.execute("DELETE FROM chunks WHERE file_id = ?1", [id])?;
        }
        // The file keeps its id, so results already on screen can still open it
        let file_id: i64 = change.query_row(
            "INSERT INTO files (path, name, modified, size, error, opening) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (path) DO UPDATE SET name = ?2, modified = ?3, size = ?4, error = ?5, opening = ?6 RETURNING id",
            params![path, name, modified, size, content.as_ref().err(), opening],
            |r| r.get(0),
        )?;
        if let Ok(sections) = content {
            let mut chunk = change
                .prepare("INSERT INTO chunks (file_id, page, label, text, embedding) VALUES (?1, ?2, ?3, ?4, ?5)")?;
            let mut words = change.prepare("INSERT INTO chunks_fts (rowid, name, text) VALUES (?1, ?2, ?3)")?;
            for section in sections {
                let embedding = kept.get(&(section.label.clone(), section.text.clone()));
                chunk.execute(params![file_id, section.page, section.label, section.text, embedding])?;
                if let Some(blob) = embedding {
                    vectors.push((change.last_insert_rowid(), from_blob(blob)));
                }
                // Underscores and dashes in file names would otherwise glue words together
                let spaced = name.replace(['_', '-', '.'], " ");
                words.execute(params![change.last_insert_rowid(), spaced, section.text])?;
            }
        }
        change.commit()?;
        self.vectors.write().unwrap().insert(file_id, vectors);
        Ok(())
    }

    /// The next passages that still need an embedding, newest files first.
    pub fn waiting(&self, limit: usize) -> Result<Vec<(i64, i64, String)>> {
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT c.id, c.file_id, f.name || ' ' || c.label || char(10) || c.text
             FROM chunks c JOIN files f ON f.id = c.file_id
             WHERE c.embedding IS NULL ORDER BY f.modified DESC, c.id LIMIT ?1",
        )?;
        let rows = query.query_map([limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_embeddings(&self, rows: Vec<(i64, i64, Vec<f32>)>) -> Result<()> {
        let mut db = self.lock();
        let change = db.transaction()?;
        let mut stored = Vec::new();
        for (chunk, file, vector) in rows {
            // The file may have been removed while its embedding was being made
            if change.execute("UPDATE chunks SET embedding = ?1 WHERE id = ?2", params![to_blob(&vector), chunk])? > 0 {
                stored.push((chunk, file, vector));
            }
        }
        change.commit()?;
        let mut vectors = self.vectors.write().unwrap();
        for (chunk, file, vector) in stored {
            vectors.entry(file).or_default().push((chunk, vector));
        }
        Ok(())
    }

    pub fn counts(&self) -> Result<Counts> {
        Ok(self.read().query_row(
            "SELECT (SELECT count(*) FROM files WHERE error IS NULL AND path NOT LIKE ?1 || '%'),
                    (SELECT count(*) FROM files WHERE error IS NOT NULL),
                    (SELECT count(*) FROM chunks),
                    (SELECT count(*) FROM chunks) - (SELECT count(*) FROM chunks WHERE embedding IS NULL)",
            [messages::PREFIX],
            |r| Ok(Counts { files: r.get(0)?, problems: r.get(1)?, chunks: r.get(2)?, embedded: r.get(3)? }),
        )?)
    }

    pub fn problems(&self) -> Result<Vec<Problem>> {
        let db = self.read();
        let mut query =
            db.prepare("SELECT name, path, error FROM files WHERE error IS NOT NULL ORDER BY name LIMIT 500")?;
        let rows = query.query_map([], |r| Ok(Problem { name: r.get(0)?, path: r.get(1)?, error: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every picture that can be shown.
    pub fn pictures(&self) -> Result<Vec<Picture>> {
        let mut all = self.files(false)?;
        all.retain(|p| kind_of(Path::new(&p.path)) == Some(Kind::Image));
        Ok(all)
    }

    /// Every file, also those that could not be read if they are wanted.
    pub fn files(&self, with_unread: bool) -> Result<Vec<Picture>> {
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT id, name, path, modified, (SELECT min(id) FROM chunks WHERE file_id = files.id)
             FROM files WHERE error IS NULL OR ?1",
        )?;
        let rows = query.query_map([with_unread], |r| {
            Ok(Picture {
                file_id: r.get(0)?,
                name: r.get(1)?,
                path: r.get(2)?,
                modified: r.get(3)?,
                chunk_id: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The files that have a word in their name or text.
    pub fn files_with(&self, word: &str) -> Result<HashSet<i64>> {
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT DISTINCT file_id FROM chunks WHERE id IN (SELECT rowid FROM chunks_fts WHERE chunks_fts MATCH ?1)",
        )?;
        let rows = query.query_map([format!("\"{}\"", word.replace('"', ""))], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Those of the given files that are closest in meaning, best first.
    pub fn closest_files(&self, files: &HashSet<i64>, query: &[f32], minimum: f32) -> Vec<i64> {
        let vectors = self.vectors.read().unwrap();
        let mut scored: Vec<(f32, i64)> = files
            .iter()
            .filter_map(|id| {
                let best = vectors.get(id)?.iter().map(|(_, v)| similarity(v, query)).max_by(f32::total_cmp)?;
                (best >= minimum).then_some((best, *id))
            })
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        scored.into_iter().map(|(_, id)| id).collect()
    }

    pub fn has_file(&self, path: &str) -> Result<bool> {
        Ok(self.read().query_row("SELECT EXISTS (SELECT 1 FROM files WHERE path = ?1)", [path], |r| r.get(0))?)
    }

    pub fn by_words(&self, query: &str, limit: usize) -> Result<Vec<i64>> {
        let db = self.read();
        let mut search = db.prepare_cached(
            "SELECT rowid FROM chunks_fts WHERE chunks_fts MATCH ?1 ORDER BY bm25(chunks_fts) LIMIT ?2",
        )?;
        let rows = search.query_map(params![query, limit as i64], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn by_meaning(&self, query: &[f32], limit: usize, minimum: f32) -> Vec<i64> {
        let vectors = self.vectors.read().unwrap();
        let mut scored: Vec<(f32, i64)> = vectors
            .values()
            .flatten()
            .map(|(id, vector)| (similarity(vector, query), *id))
            .filter(|(score, _)| *score >= minimum)
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        scored.into_iter().take(limit).map(|(_, id)| id).collect()
    }

    /// The passage of one file that is closest in meaning, leaving out those already taken.
    pub fn closest_in_file(&self, file_id: i64, query: &[f32], taken: &[i64]) -> Option<i64> {
        let vectors = self.vectors.read().unwrap();
        let others = vectors.get(&file_id)?.iter().filter(|(id, _)| !taken.contains(id));
        others.max_by(|a, b| similarity(&a.1, query).total_cmp(&similarity(&b.1, query))).map(|(id, _)| *id)
    }

    pub fn hit(&self, chunk_id: i64) -> Result<Option<Hit>> {
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT c.id, f.id, f.name, f.path, c.page, c.label, c.text, f.modified,
                    CASE WHEN c.id > (SELECT min(id) FROM chunks WHERE file_id = f.id) THEN f.opening ELSE '' END
             FROM chunks c JOIN files f ON f.id = c.file_id WHERE c.id = ?1",
        )?;
        Ok(query
            .query_row([chunk_id], |r| {
                Ok(Hit {
                    chunk_id: r.get(0)?,
                    file_id: r.get(1)?,
                    name: r.get(2)?,
                    path: r.get(3)?,
                    page: r.get(4)?,
                    label: r.get(5)?,
                    text: r.get(6)?,
                    modified: r.get(7)?,
                    opening: r.get(8)?,
                    shown: false,
                    used: false,
                })
            })
            .optional()?)
    }
}

/// Both vectors have length one, so this is the cosine between them.
fn similarity(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn to_blob(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn from_blob(blob: &[u8]) -> Vec<f32> {
    blob.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}
