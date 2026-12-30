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
const MOST_JUNK: usize = 100_000;

const OTHER: &str = "other files";
const KINDS: &[(&str, &[&str])] = &[
    ("videos", &["mp4", "mov", "mkv", "avi", "webm", "m4v", "3gp"]),
    ("pictures", &["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "heic", "svg"]),
    ("sound files", &["mp3", "wav", "m4a", "aac", "flac", "ogg", "opus"]),
    ("PDFs", &["pdf"]),
    ("documents", &["docx", "docm", "doc", "odt", "rtf"]),
    ("spreadsheets", &["xlsx", "xls", "xlsm", "xlsb", "ods", "csv", "tsv"]),
    ("presentations", &["pptx", "pptm", "ppsx", "ppt", "odp"]),
    ("text files", &["txt", "md"]),
    ("web pages", &["html", "htm"]),
    ("saved mails", &["eml"]),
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

/// Whether the question wants every folder, even if the chat was about one of them.
pub fn is_about_all(question: &str) -> bool {
    words(question).iter().any(|w| ["folders", "everything"].contains(&w.as_str()))
}

/// Describes the folder the newest question names, or the one before it, or every folder if none of them names any.
pub fn describe(
    questions: &[String],
    folders: &[PathBuf],
    left_out: &[PathBuf],
    titles: &HashMap<String, String>,
) -> String {
    let chosen = match questions.iter().find_map(|q| named_folder(q, folders, left_out)) {
        Some(folder) => vec![folder],
        None => folders.iter().take(3).cloned().collect(),
    };
    chosen.iter().map(|folder| describe_one(folder, left_out, titles)).collect::<Vec<_>>().join("\n\n")
}

fn describe_one(folder: &Path, left_out: &[PathBuf], titles: &HashMap<String, String>) -> String {
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let mut inside: BTreeMap<String, usize> = BTreeMap::new();
    let mut others: BTreeMap<String, usize> = BTreeMap::new();
    let mut junk: Vec<(PathBuf, &str)> = Vec::new();
    let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
    for entry in entries(folder, left_out, |path, what| junk.push((path.into(), what))).filter(|e| e.file_type().is_file()) {
        let kind = kind_of(entry.path());
        *kinds.entry(kind).or_default() += 1;
        if kind == OTHER {
            let ending = entry.path().extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase()));
            *others.entry(ending.unwrap_or_else(|| "without an ending".into())).or_default() += 1;
        }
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
    let mut others: Vec<_> = others.into_iter().collect();
    others.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let others: Vec<String> = others.iter().take(8).map(|(ending, count)| format!("{count} {ending}")).collect();
    let counted: Vec<String> = counted
        .iter()
        .map(|(kind, count)| match *kind {
            OTHER => format!("{count} {kind} ({})", others.join(", ")),
            _ if *count == 1 => format!("1 {}", kind.trim_end_matches('s')),
            _ => format!("{count} {kind}"),
        })
        .collect();
    let more = if files.len() >= MOST_ENTRIES { "more than " } else { "" };
    let mut text = format!("Folder \"{}\" holds {more}{} files. {}", name_of(folder), files.len(), counted.join(", "));

    if !inside.is_empty() {
        let mut inside: Vec<_> = inside.into_iter().collect();
        inside.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let list: Vec<String> = inside.iter().take(12).map(|(name, count)| format!("{name} ({count})")).collect();
        text.push_str(&format!("\nFolders inside it: {}", list.join(", ")));
    }
    text.push_str(&describe_junk(folder, &junk));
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

/// Says what the junk is, so nobody wonders where thousands of files come from.
fn describe_junk(folder: &Path, junk: &[(PathBuf, &str)]) -> String {
    let mut left = MOST_JUNK;
    let mut found: Vec<(usize, String)> = Vec::new();
    for (path, what) in junk {
        let files = WalkDir::new(path).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file());
        let count = files.take(left).count();
        left -= count;
        let place = path.strip_prefix(folder).unwrap_or(path).to_string_lossy().replace('\\', "/");
        found.push((count, format!("- {count} files in {place}, {what}")));
    }
    found.retain(|(count, _)| *count > 0);
    if found.is_empty() {
        return String::new();
    }
    found.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
    let total: usize = found.iter().map(|(count, _)| count).sum();
    let more = if left == 0 { "more than " } else { "" };
    let list: Vec<&str> = found.iter().take(5).map(|(_, line)| line.as_str()).collect();
    format!(
        "\nOn top of that {more}{total} junk files, which the user did not make and does not need to worry about:\n{}",
        list.join("\n")
    )
}

/// What a folder full of files that programs made is, or nothing if it is a normal folder.
pub fn junk(path: &Path) -> Option<&'static str> {
    let beside = |name: &str| path.parent().is_some_and(|p| p.join(name).exists());
    match name_of(path).as_str() {
        "node_modules" => Some("code that a JavaScript project downloads to work"),
        "__pycache__" => Some("leftovers Python makes to start faster"),
        "venv" | "site-packages" => Some("code that a Python project downloads to work"),
        _ if path.join("pyvenv.cfg").exists() => Some("code that a Python project downloads to work"),
        // Could also be a normal folder with that name
        "target" if beside("Cargo.toml") || beside("pom.xml") => Some("leftovers from building a program"),
        "dist" | "build" | "out" if beside("package.json") || beside("build.gradle") => {
            Some("leftovers from building a program")
        }
        "vendor" if beside("composer.json") || beside("go.mod") || beside("Gemfile") => Some("code that a project downloads to work"),
        "Pods" if beside("Podfile") => Some("code that an app project downloads to work"),
        _ => None,
    }
}

/// The folder, at any depth, whose name shares the most words with the question.
fn named_folder(question: &str, folders: &[PathBuf], left_out: &[PathBuf]) -> Option<PathBuf> {
    // Words of almost every question, which would match a folder that happens to be called "files"
    const COMMON: &[&str] = &[
        "folder", "folders", "file", "files", "what", "whats", "the", "and", "are", "other", "others", "those", "these",
        "all", "for", "have", "there", "inside", "how", "many", "which", "show", "list", "about", "that", "this",
    ];
    let asked = words(question);
    let score = |path: &Path| {
        let name = words(&name_of(path));
        name.iter().filter(|w| w.chars().count() > 2 && !COMMON.contains(&w.as_str()) && asked.contains(w)).count()
    };
    let below = folders.iter().flat_map(|f| entries(f, left_out, |_, _| {}).filter(|e| e.file_type().is_dir()).map(DirEntry::into_path));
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

/// Everything in a folder but hidden things and junk. Junk would use up the limit, so it is only reported.
fn entries(
    folder: &Path,
    left_out: &[PathBuf],
    mut on_junk: impl FnMut(&Path, &'static str),
) -> impl Iterator<Item = DirEntry> {
    let wanted = move |e: &DirEntry| {
        if e.depth() == 0 {
            return true;
        }
        if e.file_name().to_string_lossy().starts_with(['.', '~', '$']) || left_out.iter().any(|left| left == e.path()) {
            return false;
        }
        match if e.file_type().is_dir() { junk(e.path()) } else { None } {
            Some(what) => {
                on_junk(e.path(), what);
                false
            }
            None => true,
        }
    };
    WalkDir::new(folder).into_iter().filter_entry(wanted).filter_map(Result::ok).take(MOST_ENTRIES)
}

fn kind_of(path: &Path) -> &'static str {
    let extension = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    KINDS.iter().find(|(_, list)| list.contains(&extension.as_str())).map_or(OTHER, |(kind, _)| kind)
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
        let root = std::env::temp_dir().join(format!("entopia-library-{}", std::process::id()));
        let reels = root.join("my reels");
        std::fs::create_dir_all(reels.join("drafts")).unwrap();
        std::fs::create_dir_all(root.join("bills")).unwrap();
        for file in ["my reels/launch.mp4", "my reels/drafts/hook.txt", "my reels/drafts/cover.png", "bills/june.pdf"] {
            std::fs::write(root.join(file), "x").unwrap();
        }
        let titles = HashMap::from([(reels.join("drafts").join("hook.txt").to_string_lossy().into(), "Hook ideas".into())]);
        let text = describe(&["whats there in the reels folder".into()], &[root.clone()], &[], &titles);
        let later = ["what are in those other files".into(), "whats there in the reels folder".into()];
        assert_eq!(describe(&later, &[root.clone()], &[], &titles), text);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(text.starts_with("Folder \"my reels\" holds 3 files."), "{text}");
        assert!(text.contains("1 video") && text.contains("drafts (2)"), "{text}");
        assert!(text.contains("- hook.txt (Hook ideas)") && !text.contains("june.pdf"), "{text}");
        assert!(!text.contains("junk"), "{text}");
    }

    #[test]
    fn junk_is_explained_and_not_mixed_with_real_files() {
        let root = std::env::temp_dir().join(format!("entopia-junk-{}", std::process::id()));
        for folder in ["app/node_modules/files/deep", "target", "work"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let files = ["app/main.jsx", "app/node_modules/a.js", "app/node_modules/files/deep/b.js", "target/goals.txt", "work/LICENSE"];
        for file in files {
            std::fs::write(root.join(file), "x").unwrap();
        }
        let text = describe(&["what are those other files".into()], &[root.clone()], &[], &HashMap::new());
        std::fs::remove_dir_all(&root).unwrap();
        assert!(text.contains("holds 3 files.") && text.contains("2 other files (1 .jsx, 1 without an ending)"), "{text}");
        assert!(text.contains("2 junk files") && text.contains("- 2 files in app/node_modules, code"), "{text}");
        assert!(text.contains("- goals.txt") && !text.contains("- a.js"), "{text}");
    }
}
