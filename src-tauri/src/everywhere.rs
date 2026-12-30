//! Finds the user's own files by itself, so nobody has to pick folders.
use crate::extract::{self, Kind};
use std::path::{Path, PathBuf};

/// Says that it reads everything instead of picked folders
const EVERYTHING: &str = "everything";
/// Folders that are not to be read, as a JSON list
const LEFT_OUT: &str = "left_out";
/// Smaller pictures are icons and buttons
const ICON: u64 = 12 * 1024;

/// Folders right inside the user's own one that systems and programs put there.
const NOT_FROM_THE_USER: &[&str] = &[
    "appdata", "application data", "library", "applications", "contacts", "favorites", "links", "searches",
    "saved games", "3d objects", "public", "intelgraphicsprofiles", "microsoftedgebackups", "scoop", "go", "sdk",
    "miniconda3", "anaconda3", "miniforge3", "flutter", "android", "androidstudioprojects", "vmware",
    "virtualbox vms", "ansel", "tracing",
];

/// The same on the other drives of a computer.
const NOT_ON_A_DRIVE: &[&str] = &[
    "windows", "windows.old", "winnt", "program files", "program files (x86)", "programdata", "programs", "users",
    "recovery", "perflogs", "msocache", "boot", "efi", "drivers", "driver", "intel", "amd", "nvidia", "windowsapps",
    "wpsystem", "wudownloadcache", "xboxgames", "steam", "steamlibrary", "steamapps", "epic games", "games",
    "riot games", "gog games", "deliveryoptimization", "system volume information", "config.msi", "onedrivetemp",
];

pub fn is_on(db: &crate::db::Db) -> anyhow::Result<bool> {
    Ok(!db.setting(EVERYTHING)?.is_empty())
}

pub fn left_out(db: &crate::db::Db) -> anyhow::Result<Vec<PathBuf>> {
    Ok(serde_json::from_str(&db.setting(LEFT_OUT)?).unwrap_or_default())
}

fn save_left_out(db: &crate::db::Db, list: &[PathBuf]) -> anyhow::Result<()> {
    db.save_setting(LEFT_OUT, &serde_json::to_string(list)?)
}

/// From now on it reads everything the user has, also what comes later.
pub fn turn_on(db: &crate::db::Db) -> anyhow::Result<()> {
    db.save_setting(EVERYTHING, "yes")?;
    look(db)?;
    // Folders picked before are inside the big ones now
    let all = db.folders()?;
    for folder in &all {
        if all.iter().any(|other| other != folder && folder.starts_with(other)) {
            db.remove_folder(&folder.to_string_lossy())?;
        }
    }
    Ok(())
}

/// Adds the folders that came since the last look.
pub fn look(db: &crate::db::Db) -> anyhow::Result<()> {
    if !is_on(db)? {
        return Ok(());
    }
    let (known, left) = (db.folders()?, left_out(db)?);
    for place in places() {
        if !left.contains(&place) && !known.iter().any(|folder| place.starts_with(folder)) {
            db.add_folder(&place)?;
        }
    }
    Ok(())
}

pub fn leave_out(db: &crate::db::Db, folder: PathBuf) -> anyhow::Result<()> {
    let mut left = left_out(db)?;
    if !left.contains(&folder) {
        left.push(folder);
        save_left_out(db, &left)?;
    }
    Ok(())
}

pub fn take_back(db: &crate::db::Db, folder: &Path) -> anyhow::Result<()> {
    let mut left = left_out(db)?;
    left.retain(|other| !other.starts_with(folder));
    save_left_out(db, &left)
}

/// Every folder of the user on this computer.
pub fn places() -> Vec<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let mut places = home.as_deref().map(|home| inside(home, NOT_FROM_THE_USER)).unwrap_or_default();
    for drive in other_drives(home.as_deref()) {
        places.extend(inside(&drive, NOT_ON_A_DRIVE));
    }
    places
}

fn inside(place: &Path, not: &[&str]) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(place) else { return Vec::new() };
    let mut found: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            // Old names like "My Documents" are links, which are no folders here
            entry.file_type().is_ok_and(|kind| kind.is_dir())
                && !name.starts_with(['.', '$', '~'])
                && !not.contains(&name.as_str())
                && !entry.metadata().is_ok_and(|data| is_hidden(&data))
        })
        .map(|entry| entry.path())
        .collect();
    found.sort();
    found
}

/// Drives that are built in. A USB stick or a network drive is not looked at unless the user adds it.
#[cfg(windows)]
fn other_drives(home: Option<&Path>) -> Vec<PathBuf> {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows::core::HSTRING;
    const FIXED: u32 = 3;
    ('A'..='Z')
        .map(|letter| format!("{letter}:\\"))
        .filter(|drive| !home.is_some_and(|home| home.starts_with(drive)))
        .filter(|drive| unsafe { GetDriveTypeW(&HSTRING::from(drive.as_str())) } == FIXED)
        .map(PathBuf::from)
        .collect()
}

#[cfg(not(windows))]
fn other_drives(_: Option<&Path>) -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(windows)]
pub fn is_hidden(data: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    data.file_attributes() & (HIDDEN | SYSTEM) != 0
}

#[cfg(not(windows))]
pub fn is_hidden(_: &std::fs::Metadata) -> bool {
    false
}

/// A program with its own files around it, like a game or an app that needs no installation.
pub fn is_program(folder: &Path) -> bool {
    if folder.extension().is_some_and(|e| ["app", "photoslibrary", "framework"].iter().any(|own| e == *own)) {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(folder) else { return false };
    let (mut runs, mut parts) = (false, 0);
    for entry in entries.filter_map(Result::ok) {
        match entry.path().extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref() {
            Some("exe") => runs = true,
            Some("dll") => parts += 1,
            _ => {}
        }
    }
    runs && parts > 1
}

/// Files nobody wants in an index although they are the user's: lists of passwords and keys, and tiny icons.
pub fn is_unwanted(path: &Path, size: u64) -> bool {
    (extract::kind_of(path) == Some(Kind::Image) && size < ICON) || holds_secrets(path)
}

fn holds_secrets(path: &Path) -> bool {
    let name = path.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
    has(&["password", "passwords", "passwd", "passcodes", "credentials", "logins"])
        || (has(&["recovery", "backup", "2fa", "mfa"]) && has(&["code", "codes", "key", "keys", "phrase"]))
        || (has(&["seed", "secret", "private"]) && has(&["phrase", "key", "keys"]))
        || name.starts_with("client_secret")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[test]
    fn password_lists_and_icons_stay_out() {
        for secret in ["Passwords.txt", "my passwords 2026.xlsx", "github-recovery-codes.txt", "seed phrase.docx", "client_secret_1.json"] {
            assert!(is_unwanted(Path::new(secret), 90_000), "{secret}");
        }
        for fine in ["Rent_Agreement.pdf", "passport scan.jpg", "recovery plan.docx", "backup of thesis.docx", "Key dates.pdf"] {
            assert!(!is_unwanted(Path::new(fine), 90_000), "{fine}");
        }
        assert!(is_unwanted(Path::new("arrow.png"), 900) && !is_unwanted(Path::new("todo.txt"), 900));
    }

    #[test]
    fn it_finds_the_folders_of_the_user() {
        let home = tempfile::tempdir().unwrap();
        for folder in ["Documents", "OneDrive", "Falcon", "AppData", ".ssh", "Library", "Games"] {
            std::fs::create_dir(home.path().join(folder)).unwrap();
        }
        std::fs::write(home.path().join("loose.txt"), "x").unwrap();
        let names = |not| -> Vec<String> {
            inside(home.path(), not).iter().map(|p| p.file_name().unwrap().to_string_lossy().into()).collect()
        };
        assert_eq!(names(NOT_FROM_THE_USER), ["Documents", "Falcon", "Games", "OneDrive"]);
        assert!(!names(NOT_ON_A_DRIVE).contains(&"Games".to_string()));
    }

    #[test]
    fn programs_are_told_from_folders() {
        let place = tempfile::tempdir().unwrap();
        for file in ["setup.exe", "notes.txt", "old.dll"] {
            std::fs::write(place.path().join(file), "x").unwrap();
        }
        assert!(!is_program(place.path()));
        std::fs::write(place.path().join("more.dll"), "x").unwrap();
        assert!(is_program(place.path()));
        assert!(is_program(Path::new("/Users/tara/Desktop/Falcon.app")));
    }

    #[test]
    fn folders_can_be_left_out_and_taken_back() {
        let data = tempfile::tempdir().unwrap();
        let db = Db::open(&data.path().join("index.db"), &crate::lock::Key::for_tests()).unwrap();
        let diary = data.path().join("Diary");
        leave_out(&db, diary.clone()).unwrap();
        leave_out(&db, diary.clone()).unwrap();
        assert_eq!(left_out(&db).unwrap(), [diary.clone()]);
        take_back(&db, &diary).unwrap();
        assert!(left_out(&db).unwrap().is_empty() && !is_on(&db).unwrap());
    }
}
