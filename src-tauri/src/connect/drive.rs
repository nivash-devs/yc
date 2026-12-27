//! Reads documents from Google Drive. A document is only on the disk for the moment it is read.
use super::google::{Account, GONE, Google, is_refused};
use super::{FILE, forget_file};
use crate::core::{Core, NO_TEXT};
use crate::extract::{self, Kind};
use anyhow::{Result, bail};
use serde_json::Value;
use std::path::Path;

const FIELDS: &str = "id,name,mimeType,modifiedTime,size,trashed";
const MOST: usize = 2000;
const BIGGEST: u64 = 30_000_000;

#[derive(Clone, Debug, PartialEq)]
struct File {
    id: String,
    name: String,
    modified: i64,
    ending: String,
    /// Google's own documents have no file, so they are turned into one
    export: Option<&'static str>,
}

const DOCUMENT: &str = "application/vnd.openxmlformats-officedocument.";

/// Nothing for photos, films and everything else without text.
fn file(value: &Value) -> Option<File> {
    let text = |name: &str| value[name].as_str().unwrap_or_default();
    let name = text("name").trim().to_string();
    let (ending, export) = match text("mimeType") {
        "application/vnd.google-apps.document" => ("docx".to_string(), Some("wordprocessingml.document")),
        "application/vnd.google-apps.spreadsheet" => ("xlsx".to_string(), Some("spreadsheetml.sheet")),
        "application/vnd.google-apps.presentation" => ("pptx".to_string(), Some("presentationml.presentation")),
        "application/pdf" => ("pdf".to_string(), None),
        _ => {
            let kind = extract::kind_of(Path::new(&name))?;
            if matches!(kind, Kind::Image | Kind::Chat | Kind::ChatList) {
                return None;
            }
            (Path::new(&name).extension()?.to_str()?.to_lowercase(), None)
        }
    };
    let size: u64 = text("size").parse().unwrap_or(0);
    let modified = chrono::DateTime::parse_from_rfc3339(text("modifiedTime")).ok()?.timestamp_millis();
    let id = text("id").to_string();
    let is_plain = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
    (is_plain && size <= BIGGEST && value["trashed"] != true).then_some(File { id, name, modified, ending, export })
}

impl File {
    fn path(&self) -> String {
        format!("{FILE}{}.{}", self.id, self.ending)
    }
}

/// Returns how many documents are new or changed.
pub async fn read(core: &Core, google: &Google, account: &mut Account, tell: impl Fn(usize, usize)) -> Result<usize> {
    let place = google.places.files.clone();
    let mut wanted = Vec::new();
    let mut next = account.changes.clone();
    if account.changes.is_empty() || !account.files_done {
        let start = google.json(core, account, &format!("{place}/changes/startPageToken"), &[]).await?;
        next = start["startPageToken"].as_str().unwrap_or_default().to_string();
        let (fields, mut page) = (format!("nextPageToken,files({FIELDS})"), String::new());
        while wanted.len() < MOST {
            let q = "trashed = false and mimeType != 'application/vnd.google-apps.folder'";
            let mut with = vec![("q", q), ("orderBy", "modifiedTime desc"), ("pageSize", "200"), ("fields", &fields)];
            if !page.is_empty() {
                with.push(("pageToken", &page));
            }
            let list = google.json(core, account, &format!("{place}/files"), &with).await?;
            wanted.extend(list["files"].as_array().into_iter().flatten().filter_map(file));
            page = list["nextPageToken"].as_str().unwrap_or_default().to_string();
            if page.is_empty() {
                break;
            }
        }
        wanted.truncate(MOST);
    } else {
        let fields = format!("nextPageToken,newStartPageToken,changes(fileId,removed,file({FIELDS}))");
        loop {
            let page = next.clone();
            let with = [("pageToken", page.as_str()), ("pageSize", "200"), ("fields", &fields)];
            let list = match google.json(core, account, &format!("{place}/changes"), &with).await {
                // Too long ago for Google, so everything is compared once
                Err(error) if is_refused(&error, &[400, 404, 410]) => {
                    account.changes.clear();
                    account.save(&core.db)?;
                    return Ok(0);
                }
                other => other?,
            };
            for change in list["changes"].as_array().into_iter().flatten() {
                match file(&change["file"]) {
                    Some(file) if change["removed"] != true => wanted.push(file),
                    _ => forget_file(&core.db, change["fileId"].as_str().unwrap_or_default())?,
                }
            }
            let start = list["newStartPageToken"].as_str();
            next = start.or(list["nextPageToken"].as_str()).unwrap_or(&page).to_string();
            if start.is_some() || next == page {
                break;
            }
        }
    }
    let known = core.db.file_times(FILE)?;
    wanted.retain(|f| known.get(&f.path()) != Some(&f.modified));
    let total = wanted.len();
    for (done, file) in wanted.iter().enumerate() {
        core.wait_for_questions().await;
        tell(done, total);
        one(core, google, account, file).await?;
        core.nudge();
    }
    (account.changes, account.files_done) = (next, true);
    account.save(&core.db)?;
    Ok(total)
}

async fn one(core: &Core, google: &Google, account: &Account, file: &File) -> Result<()> {
    let place = format!("{}/files/{}", google.places.files, file.id);
    let loaded = match file.export {
        Some(kind) => {
            let kind = format!("{DOCUMENT}{kind}");
            google.get(core, account, &format!("{place}/export"), &[("mimeType", &kind)]).await
        }
        None => google.get(core, account, &place, &[("alt", "media")]).await,
    };
    let bytes = match loaded {
        Ok(bytes) => Ok(bytes),
        // This one is too big to hand out, or its owner doesn't allow a copy. The others can still be read.
        Err(error) if is_refused(&error, &[400, 403, 404]) => Err("Google doesn't hand out this file".to_string()),
        Err(error) => return Err(error),
    };
    let path = file.path();
    let size = bytes.as_ref().map_or(0, |b| b.len() as i64);
    let content = match bytes {
        Ok(bytes) => read_once(core, &path, file, bytes).await?,
        Err(error) => Err(error),
    };
    if Account::of(&core.db).is_none_or(|now| now.refresh != account.refresh) {
        bail!(GONE);
    }
    forget_file(&core.db, &file.id)?;
    core.db.save_file(&path, &file.name, file.modified, size, &content)
}

/// The readers need a real file, so it stands in the app's own folder for a second.
async fn read_once(
    core: &Core,
    path: &str,
    file: &File,
    bytes: Vec<u8>,
) -> Result<std::result::Result<Vec<extract::Section>, String>> {
    if core.db.begin_reading(path, file.modified)? >= 2 {
        core.db.end_reading(path)?;
        return Ok(Err(crate::db::CRASHED.into()));
    }
    let folder = core.paths.data.join("reading");
    let place = folder.join(format!("{}.{}", file.id, file.ending));
    let pdfium = core.paths.pdfium();
    let read = tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&folder)?;
        std::fs::write(&place, bytes)?;
        let read = std::panic::catch_unwind(|| extract::passages(&place, &pdfium));
        std::fs::remove_file(&place)?;
        read.unwrap_or_else(|_| bail!("The file is damaged"))
    })
    .await?;
    core.db.end_reading(path)?;
    Ok(match read {
        Ok(sections) if sections.is_empty() => Err(NO_TEXT.into()),
        other => other.map_err(|e| e.to_string()),
    })
}

/// After a crash one could still lie there.
pub fn clean_up(data: &Path) {
    let _ = std::fs::remove_dir_all(data.join("reading"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn takes_only_what_has_text() {
        let made = |name: &str, kind: &str| {
            file(&json!({ "id": "a-1_B", "name": name, "mimeType": kind, "modifiedTime": "2026-12-20T10:00:00.000Z" }))
        };
        assert_eq!(made("Rent", "application/vnd.google-apps.document").unwrap().path(), "drive:a-1_B.docx");
        assert_eq!(made("Lease", "application/pdf").unwrap().path(), "drive:a-1_B.pdf");
        assert_eq!(made("notes.md", "text/markdown").unwrap().path(), "drive:a-1_B.md");
        assert!(made("beach.jpg", "image/jpeg").is_none());
        assert!(made("film.mp4", "video/mp4").is_none());
        assert!(made("Form", "application/vnd.google-apps.form").is_none());
        let odd = json!({ "id": "../up", "name": "x.pdf", "mimeType": "application/pdf", "modifiedTime": "2026-12-20T10:00:00Z" });
        assert!(file(&odd).is_none());
    }
}
