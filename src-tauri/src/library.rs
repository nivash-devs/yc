//! Answers for questions about the folders themselves, which no passage of text can answer.
use crate::db::Folder;
use crate::search::words;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use walkdir::{DirEntry, WalkDir};

/// Looking at more would keep the user waiting
const MOST_ENTRIES: usize = 20_000;
const NAMES: usize = 30;

const KINDS: &[(&str, &[&str])] = &[
    ("videos", &["mp4", "mov", "mkv", "avi", "webm", "m4v", "3gp"]),
    ("pictures", &["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "heic", "svg"]),
    ("sound files", &["mp3", "wav", "m4a", "aac", "flac", "ogg", "opus"]),
    ("PDFs", &["pdf"]),
    ("documents", &["docx", "doc", "odt", "rtf"]),
    ("spreadsheets", &["xlsx", "xls", "xlsm", "xlsb", "ods", "csv", "tsv"]),
    ("presentations", &["pptx", "ppt", "odp"]),
    ("text files", &["txt", "md"]),
    ("zip files", &["zip", "rar", "7z"]),
];

/// One line per folder, cheap enough to send along with every message.
pub fn overview(folders: &[Folder]) -> String {
    let lines = folders.iter().take(20).map(|f| {
        let state = if f.missing { "not connected right now".into() } else { format!("{} readable files", f.files) };
        format!("- {} ({state})", name_of(Path::new(&f.path)))
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// Whether the question is about what is stored, instead of what is written inside.
pub fn is_about_files(question: &str) -> bool {
    let asked = words(question);
    let has = |list: &[&str]| asked.iter().any(|w| list.contains(&w.as_str()));
    let things = ["folder", "folders", "files", "directory"];
    let media = ["videos", "video", "photos", "pictures", "images", "screenshots", "pdfs", "documents", "spreadsheets"];
    has(&["folder", "folders", "directory"])
        || (has(&things) && has(&["what", "whats", "list", "show", "many", "which", "all", "have", "everything"]))
        || (has(&media) && has(&["many", "list", "have"]))
}

/// Describes the folder the question names, or every folder if it names none.
pub fn describe(question: &str, folders: &[PathBuf], titles: &HashMap<String, String>) -> String {
    let chosen = match named_folder(question, folders) {
        Some(folder) => vec![folder],
        None => folders.iter().take(3).cloned().collect(),
    };
    chosen.iter().map(|folder| describe_one(folder, titles)).collect::<Vec<_>>().join("\n\n")
}

fn describe_one(folder: &Path, titles: &HashMap<String, String>) -> String {
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let mut inside: BTreeMap<String, usize> = BTreeMap::new();
    let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
    for entry in entries(folder).filter(|e| e.file_type().is_file()) {
        *kinds.entry(kind_of(entry.path())).or_default() += 1;
        let below = entry.path().strip_prefix(folder).unwrap_or(entry.path());
        if below.components().count() > 1
            && let Some(first) = below.components().next()
        {
            *inside.entry(first.as_os_str().to_string_lossy().into_owned()).or_default() += 1;
        }
        let modified = entry.metadata().ok().and_then(|m| m.modified().ok()).unwrap_or(SystemTime::UNIX_EPOCH);
        files.push((modified, entry.into_path()));
    }
    let mut counted: Vec<_> = kinds.into_iter().collect();
    counted.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let counted: Vec<String> = counted.iter().map(|(kind, count)| format!("{count} {kind}")).collect();
    let more = if files.len() >= MOST_ENTRIES { "more than " } else { "" };
    let mut text = format!("Folder \"{}\" holds {more}{} files. {}", name_of(folder), files.len(), counted.join(", "));

    if !inside.is_empty() {
        let mut inside: Vec<_> = inside.into_iter().collect();
        inside.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let list: Vec<String> = inside.iter().take(12).map(|(name, count)| format!("{name} ({count})")).collect();
        text.push_str(&format!("\nFolders inside it: {}", list.join(", ")));
    }
    files.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    if !files.is_empty() {
        text.push_str("\nNewest files:");
    }
    for (_, path) in files.iter().take(NAMES) {
        text.push_str(&format!("\n- {}", name_of(path)));
        if let Some(title) = titles.get(path.to_string_lossy().as_ref()) {
            text.push_str(&format!(" ({title})"));
        }
    }
    text
}

/// The folder, at any depth, whose name shares the most words with the question.
fn named_folder(question: &str, folders: &[PathBuf]) -> Option<PathBuf> {
    let asked = words(question);
    let score = |path: &Path| {
        let name = words(&name_of(path));
        name.iter().filter(|w| w.chars().count() > 2 && w.as_str() != "folder" && asked.contains(w)).count()
    };
    let below = folders.iter().flat_map(|f| entries(f).filter(|e| e.file_type().is_dir()).map(DirEntry::into_path));
    let mut best: Option<(usize, PathBuf)> = None;
    for path in below {
        let score = score(&path);
        // The first one wins a tie, which is the one closest to the top
        if score > best.as_ref().map_or(0, |(top, _)| *top) {
            best = Some((score, path));
        }
    }
    best.map(|(_, path)| path)
}

fn entries(folder: &Path) -> impl Iterator<Item = DirEntry> {
    let hidden = |e: &DirEntry| e.depth() > 0 && e.file_name().to_string_lossy().starts_with(['.', '~', '$']);
    WalkDir::new(folder).into_iter().filter_entry(move |e| !hidden(e)).filter_map(Result::ok).take(MOST_ENTRIES)
}

fn kind_of(path: &Path) -> &'static str {
    let extension = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    KINDS.iter().find(|(_, list)| list.contains(&extension.as_str())).map_or("other files", |(kind, _)| kind)
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_questions_are_noticed() {
        for yes in ["whats there in the reels folder", "How many videos do I have?", "list my files"] {
            assert!(is_about_files(yes), "{yes}");
        }
        for no in ["When does the office lease end?", "How much did we bill in March?", "draft a reply to Meera"] {
            assert!(!is_about_files(no), "{no}");
        }
    }

    #[test]
    fn the_named_folder_is_described() {
        let root = std::env::temp_dir().join(format!("local-search-library-{}", std::process::id()));
        let reels = root.join("my reels");
        std::fs::create_dir_all(reels.join("drafts")).unwrap();
        std::fs::create_dir_all(root.join("bills")).unwrap();
        for file in ["my reels/launch.mp4", "my reels/drafts/hook.txt", "my reels/drafts/cover.png", "bills/june.pdf"] {
            std::fs::write(root.join(file), "x").unwrap();
        }
        let titles = HashMap::from([(reels.join("drafts").join("hook.txt").to_string_lossy().into(), "Hook ideas".into())]);
        let text = describe("whats there in the reels folder", &[root.clone()], &titles);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(text.starts_with("Folder \"my reels\" holds 3 files."), "{text}");
        assert!(text.contains("1 videos") && text.contains("drafts (2)"), "{text}");
        assert!(text.contains("- hook.txt (Hook ideas)") && !text.contains("june.pdf"), "{text}");
    }
}
