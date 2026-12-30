//! Looks for a newer version and installs it when the user presses the button. The file comes from the releases of the
//! project over HTTPS and has to match the checksum that was published with it.
use crate::core::Core;
use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const RELEASES: &str = "https://github.com/nivash-devs/yc/releases/latest/download/";
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// What `update.json` in a release says.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    pub version: String,
    windows: Installer,
    /// Not in the lists from before 0.5.1
    #[serde(default)]
    windows_arm: Option<Installer>,
    mac: Installer,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
struct Installer {
    file: String,
    size: u64,
    sha256: String,
}

impl Release {
    fn installer(&self) -> &Installer {
        self.installer_for(cfg!(target_os = "macos"), is_arm())
    }

    fn installer_for(&self, is_mac: bool, is_arm: bool) -> &Installer {
        match &self.windows_arm {
            _ if is_mac => &self.mac,
            Some(arm) if is_arm => arm,
            _ => &self.windows,
        }
    }
}

/// Also true when the app is the one for Intel and AMD, which Windows only imitates there. The update replaces it then.
#[cfg(windows)]
fn is_arm() -> bool {
    use windows::Win32::System::{SystemInformation::*, Threading::*};
    let (mut process, mut computer) = (IMAGE_FILE_MACHINE::default(), IMAGE_FILE_MACHINE::default());
    // Safe: both places are ours and live long enough
    let known = unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, Some(&mut computer)) };
    known.is_ok() && computer == IMAGE_FILE_MACHINE_ARM64
}

#[cfg(not(windows))]
fn is_arm() -> bool {
    false
}

/// "0.10.0" comes after "0.9.1".
fn is_newer(version: &str, than: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|p| p.parse::<u32>()).collect::<Result<Vec<_>, _>>();
    matches!((parts(version), parts(than)), (Ok(a), Ok(b)) if a.len() == 3 && a > b)
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder().read_timeout(Duration::from_secs(60)).build()?)
}

async fn newest(http: &reqwest::Client, releases: &str) -> Result<Release> {
    let answer = http.get(format!("{releases}update.json")).send().await?.error_for_status()?;
    Ok(answer.json().await?)
}

/// Looks every few hours, unless the user switched it off. Nothing about them is sent.
pub async fn run(core: &Core, changed: impl Fn()) {
    // A version that is still being worked on is never replaced, and the Store replaces its own
    if cfg!(debug_assertions) || crate::store::is_store() {
        return;
    }
    // By now the installer that opened this version is done
    tokio::time::sleep(Duration::from_secs(60)).await;
    let _ = tokio::fs::remove_dir_all(core.paths.data.join("update")).await;
    loop {
        if is_on(core) && let Ok(http) = client() && let Ok(release) = newest(&http, RELEASES).await {
            let found = is_newer(&release.version, env!("CARGO_PKG_VERSION")).then_some(release);
            let mut known = core.update.lock().unwrap_or_else(|e| e.into_inner());
            if *known != found {
                *known = found;
                drop(known);
                changed();
            }
        }
        tokio::time::sleep(EVERY).await;
    }
}

pub fn is_on(core: &Core) -> bool {
    core.db.setting("updates").is_ok_and(|s| s != "off")
}

/// The version that is ready, if there is one.
pub fn found(core: &Core) -> Option<String> {
    core.update.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|r| r.version.clone())
}

/// Downloads the new version and gets it ready. The app has to close right after.
pub async fn install(core: &Core, progress: impl Fn(u64, u64)) -> Result<()> {
    let release = core.update.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let release = release.context("There is no newer version")?;
    let folder = core.paths.data.join("update");
    let file = download(&client()?, RELEASES, release.installer(), &folder, progress).await?;
    tokio::task::spawn_blocking(move || start(&file)).await?
}

async fn download(
    http: &reqwest::Client,
    releases: &str,
    installer: &Installer,
    folder: &Path,
    progress: impl Fn(u64, u64),
) -> Result<PathBuf> {
    const BROKEN: &str = "The download is damaged, so it was not installed. Try again later";
    // It becomes part of a path
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    if !installer.file.chars().all(is_plain) || installer.file.starts_with('.') {
        bail!(BROKEN);
    }
    let _ = tokio::fs::remove_dir_all(folder).await;
    tokio::fs::create_dir_all(folder).await?;
    let path = folder.join(&installer.file);
    let lost = "The new version can't be downloaded right now";
    let answer = http.get(format!("{releases}{}", installer.file)).send().await.context(lost)?;
    let mut stream = answer.error_for_status().context(lost)?.bytes_stream();
    let mut file = tokio::fs::File::create(&path).await?;
    let (mut hasher, mut done) = (Sha256::new(), 0u64);
    while let Some(bytes) = stream.next().await {
        let bytes = bytes.context(lost)?;
        done += bytes.len() as u64;
        if done > installer.size {
            break;
        }
        hasher.update(&bytes);
        file.write_all(&bytes).await?;
        progress(done, installer.size);
    }
    file.flush().await?;
    drop(file);
    let sum: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if done != installer.size || !sum.eq_ignore_ascii_case(&installer.sha256) {
        let _ = tokio::fs::remove_dir_all(folder).await;
        bail!(BROKEN);
    }
    Ok(path)
}

/// The installer waits for the app to close, replaces it and opens it again.
#[cfg(windows)]
fn start(installer: &Path) -> Result<()> {
    std::process::Command::new(installer).args(["/S", "/UPDATE", "/R"]).spawn()?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn start(disk: &Path) -> Result<()> {
    let program = std::env::current_exe()?;
    let app = program.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"));
    let app = app.context("Move Entopia to your Applications folder first")?;
    // macOS runs an app that was never moved from a hidden copy
    if app.components().any(|c| c.as_os_str() == "AppTranslocation" || c.as_os_str() == "Volumes") {
        bail!("Move Entopia to your Applications folder first");
    }
    let app = replace(disk, app)?;
    let wait = "while kill -0 \"$0\" 2>/dev/null; do sleep 0.2; done; open \"$1\"";
    std::process::Command::new("/bin/sh")
        .args(["-c", wait, &std::process::id().to_string()])
        .arg(app)
        .spawn()?;
    Ok(())
}

/// Takes the app out of the disk image and puts it where the old one is. If that fails, the old one stays. Says where
/// the new one is, because an app from before it was called Entopia gets the new name.
#[cfg(target_os = "macos")]
fn replace(disk: &Path, app: &Path) -> Result<PathBuf> {
    let run = |program: &str, args: &[&std::ffi::OsStr]| -> Result<()> {
        let output = std::process::Command::new(program).args(args).output()?;
        if !output.status.success() {
            bail!("The new version could not be opened. {}", String::from_utf8_lossy(&output.stderr).trim());
        }
        Ok(())
    };
    let folder = disk.parent().context("The download has no folder")?;
    let mounted = folder.join("disk");
    std::fs::create_dir_all(&mounted)?;
    // Next to the old one, because a move only works on the same drive
    let place = app.parent().context("The app has no folder")?;
    let (fresh, old) = (place.join(".Entopia-new.app"), place.join(".Entopia-old.app"));
    let _ = (std::fs::remove_dir_all(&fresh), std::fs::remove_dir_all(&old));
    let flags = ["attach", "-nobrowse", "-readonly", "-noverify", "-mountpoint"].map(std::ffi::OsStr::new);
    run("/usr/bin/hdiutil", &[&flags[..], &[mounted.as_os_str(), disk.as_os_str()]].concat())?;
    let is_app = |path: &PathBuf| path.extension().is_some_and(|e| e == "app");
    let inside = std::fs::read_dir(&mounted)?.flatten().map(|entry| entry.path()).find(is_app);
    let copied = inside
        .context("There is no app in the download")
        .and_then(|inside| run("/usr/bin/ditto", &[inside.as_os_str(), fresh.as_os_str()]));
    let _ = run("/usr/bin/hdiutil", &["detach".as_ref(), "-force".as_ref(), mounted.as_os_str()]);
    let checked = copied.and_then(|_| {
        let flags = ["--verify", "--deep", "--strict"].map(std::ffi::OsStr::new);
        run("/usr/bin/codesign", &[&flags[..], &[fresh.as_os_str()]].concat())
    });
    let named = place.join("Entopia.app");
    let goal = if app.ends_with("Ardent.app") && !named.exists() { named } else { app.to_path_buf() };
    let moved = checked.and_then(|_| {
        std::fs::rename(app, &old).context("Entopia may not change its own folder. Download the new version by hand")?;
        if let Err(error) = std::fs::rename(&fresh, &goal) {
            std::fs::rename(&old, app)?;
            return Err(error.into());
        }
        Ok(goal)
    });
    let _ = (std::fs::remove_dir_all(&fresh), std::fs::remove_dir_all(&old), std::fs::remove_dir_all(folder));
    moved
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(is_newer("0.10.0", "0.9.1"));
        assert!(is_newer("1.0.0", "0.9.1"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
        assert!(!is_newer("0.3.0-beta", "0.2.0"));
        assert!(!is_newer("1.0", "0.2.0"));
    }

    #[test]
    fn every_computer_gets_its_own_installer() {
        let one = |file: &str| format!(r#"{{"file":"{file}","size":1,"sha256":""}}"#);
        let list = |arm: &str| -> Release {
            let text = format!(r#"{{"version":"9.0.0","windows":{},{arm}"mac":{}}}"#, one("w"), one("m"));
            serde_json::from_str(&text).unwrap()
        };
        let new = list(&format!(r#""windowsArm":{},"#, one("a")));
        assert_eq!(new.installer_for(false, false).file, "w");
        assert_eq!(new.installer_for(false, true).file, "a");
        assert_eq!(new.installer_for(true, false).file, "m");
        assert_eq!(list("").installer_for(false, true).file, "w");
        #[cfg(windows)]
        assert!(is_arm() || !cfg!(target_arch = "aarch64"));
    }

    /// Gives out the same few files again and again.
    async fn server(files: Vec<(&'static str, Vec<u8>)>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut asked = vec![0; 4096];
                let read = socket.read(&mut asked).await.unwrap_or(0);
                let asked = String::from_utf8_lossy(&asked[..read]).into_owned();
                let file = files.iter().find(|(name, _)| asked.starts_with(&format!("GET /{name} ")));
                let (status, body) = file.map_or(("404 Not Found", &[][..]), |f| ("200 OK", &f.1));
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(body).await;
            }
        });
        address
    }

    #[tokio::test]
    async fn only_the_right_file_is_taken() {
        let made = b"the new version".to_vec();
        let sum: String = Sha256::digest(&made).iter().map(|b| format!("{b:02x}")).collect();
        let one = |file: &str, sum: &str| format!(r#"{{"file":"{file}","size":15,"sha256":"{sum}"}}"#);
        let list = format!(
            r#"{{"version":"9.0.0","windows":{0},"mac":{0}}}"#,
            one("Entopia.bin", &sum)
        );
        let releases = server(vec![("update.json", list.into_bytes()), ("Entopia.bin", made.clone())]).await;
        let http = client().unwrap();
        let release = newest(&http, &releases).await.unwrap();
        assert_eq!(release.version, "9.0.0");
        let place = tempfile::tempdir().unwrap();
        let folder = place.path().join("update");
        let path = download(&http, &releases, release.installer(), &folder, |_, _| {}).await.unwrap();
        assert_eq!(std::fs::read(path).unwrap(), made);

        let wrong = [
            Installer { sha256: "00".repeat(32), ..release.installer().clone() },
            Installer { size: 14, ..release.installer().clone() },
            Installer { file: "../Entopia.bin".into(), ..release.installer().clone() },
            Installer { file: "gone.bin".into(), ..release.installer().clone() },
        ];
        for installer in wrong {
            assert!(download(&http, &releases, &installer, &folder, |_, _| {}).await.is_err());
            assert!(!folder.join("Entopia.bin").exists());
        }
    }

    /// ENTOPIA_DISK is a disk image that holds the app.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "needs a finished disk image"]
    fn on_a_mac_the_app_is_replaced() {
        let place = tempfile::tempdir().unwrap();
        let app = place.path().join("Ardent.app");
        std::fs::create_dir_all(app.join("Contents")).unwrap();
        std::fs::write(app.join("Contents/old"), "old").unwrap();
        let folder = place.path().join("update");
        std::fs::create_dir_all(&folder).unwrap();
        let disk = folder.join("Entopia-Mac.dmg");
        std::fs::write(&disk, "broken").unwrap();
        assert!(replace(&disk, &app).is_err());
        assert!(app.join("Contents/old").exists());
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::copy(std::env::var("ENTOPIA_DISK").unwrap(), &disk).unwrap();
        let app = replace(&disk, &app).unwrap();
        assert!(app.ends_with("Entopia.app"));
        assert!(app.join("Contents/MacOS/entopia").exists());
        assert!(!app.join("Contents/old").exists());
        assert_eq!(std::fs::read_dir(place.path()).unwrap().count(), 1);
    }
}
