//! Hears what the user says while they hold the key, and writes it down. The sound stays in memory and is gone after
//! that, and nothing leaves the computer.
use crate::models::VOICE;
use crate::paths::Paths;
use anyhow::{Context, Result, bail};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

#[cfg_attr(windows, path = "voice_windows.rs")]
#[cfg_attr(target_os = "macos", path = "voice_mac.rs")]
mod system;
#[cfg(target_os = "macos")]
pub use system::{ask_to_listen, may_listen};
pub use system::record;
#[cfg(windows)]
pub use system::warm_up;

/// Getting a microphone takes a moment, so that begins when the key goes down. It only listens once the key is down
/// for this long, so a tap records nothing.
pub const PRESS: Duration = Duration::from_millis(super::taps::PRESS);
const RATE: u32 = 16_000;
/// A twentieth of a second
const PIECE: usize = RATE as usize / 20;
const LONGEST: Duration = Duration::from_secs(60);

/// Knows when a recording is over. People let go of the key while they still say the last word, and the sound itself
/// comes in a moment late, so it goes on until it is quiet.
#[derive(Default)]
struct Ending {
    levels: Vec<f32>,
    /// How many levels there were when the key was let go, and when that was
    let_go: Option<(usize, std::time::Instant)>,
}

/// Waits until it is clear that this is no tap. False if the key was let go before.
fn is_no_tap(listening: &AtomicBool, since: Instant) -> bool {
    while since.elapsed() < PRESS && listening.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
    listening.load(Ordering::SeqCst)
}

impl Ending {
    const LEAST: usize = 8;
    const MOST: usize = 36;
    const QUIET: usize = 7;

    /// `is_down` is false once the key is let go.
    fn is_over(&mut self, is_down: bool) -> bool {
        if is_down && self.let_go.is_none() {
            return false;
        }
        let (at, when) = *self.let_go.get_or_insert_with(|| (self.levels.len(), std::time::Instant::now()));
        // A microphone that was pulled out says nothing anymore
        when.elapsed() > Duration::from_millis(2500) || self.is_quiet(self.levels.len() - at)
    }

    /// `after` is how many levels came since the key was let go.
    fn is_quiet(&self, after: usize) -> bool {
        if after < Self::LEAST {
            return false;
        }
        let mut sorted = self.levels.clone();
        sorted.sort_by(f32::total_cmp);
        let (room, loudest) = (sorted[sorted.len() / 10], sorted[sorted.len() - 1]);
        let bar = (loudest * 0.12).max(room * 2.0).max(0.012);
        after >= Self::MOST || self.levels.iter().rev().take(Self::QUIET).all(|l| *l < bar)
    }
}

fn loudness(sound: &[i16]) -> f32 {
    let power = sound.iter().map(|s| (*s as f32 / 32768.0).powi(2)).sum::<f32>() / sound.len().max(1) as f32;
    (power.sqrt() * 9.0).min(1.0)
}

/// A muted microphone still records, but nothing at all. Even a silent room makes some sound.
pub fn is_off(sound: &[i16]) -> bool {
    sound.len() > PIECE * 4 && sound.iter().all(|s| s.unsigned_abs() < 2)
}

/// Loads the model from the disk while the user still talks, so writing it down starts at once.
pub fn get_ready(paths: &Paths) {
    if let Some(mut file) = VOICE.path(paths).and_then(|p| std::fs::File::open(p).ok()) {
        let _ = std::io::copy(&mut file, &mut std::io::sink());
    }
}

/// What was said, or nothing if nobody spoke.
pub async fn write_down(paths: &Paths, sound: &[i16]) -> Result<String> {
    let model = VOICE.path(paths).context("The voice model is missing")?;
    if sound.len() < PIECE * 8 || sound.chunks(PIECE).map(loudness).fold(0.0, f32::max) < 0.02 {
        return Ok(String::new());
    }
    let mut command = Command::new(paths.parakeet());
    command.arg("-np").arg("-m").arg(model).args(["-t", "4", "-f", "-"]);
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
    let mut child = command.spawn().context("The voice engine did not start")?;
    let mut input = child.stdin.take().context("The voice engine did not start")?;
    let file = wav(sound);
    let work = async {
        input.write_all(&file).await?;
        drop(input);
        child.wait_with_output().await
    };
    let output =
        tokio::time::timeout(Duration::from_secs(60), work).await.context("The voice engine took too long")??;
    if !output.status.success() {
        bail!("The voice engine stopped");
    }
    let said = String::from_utf8_lossy(&output.stdout).split_whitespace().collect::<Vec<_>>().join(" ");
    Ok(if said.chars().any(char::is_alphanumeric) { spelled(&said) } else { String::new() })
}

/// Names of apps are no words the model knows well. They are only put right where an app can stand.
fn spelled(said: &str) -> String {
    const BEFORE: &[&str] = &["on", "in", "from", "my", "open", "opens"];
    // "Write that I'm late" sounds the same with another word
    const WRITTEN: &[&str] = &["that", "a", "an", "to", "them", "back"];
    const HEARD: &[(&str, &str)] = &[
        ("the score", "Discord"),
        ("this cord", "Discord"),
        ("this chord", "Discord"),
        ("dis cord", "Discord"),
        ("discard", "Discord"),
        ("what's up", "WhatsApp"),
        ("whats up", "WhatsApp"),
        ("what's app", "WhatsApp"),
        ("whats app", "WhatsApp"),
        ("watsapp", "WhatsApp"),
        ("slap", "Slack"),
        ("slag", "Slack"),
        ("g mail", "Gmail"),
        ("gee mail", "Gmail"),
        ("insta gram", "Instagram"),
        ("you tube", "YouTube"),
        ("tele gram", "Telegram"),
        ("note pad", "Notepad"),
    ];
    // Real words, so only right after "open"
    const OPENED: &[(&str, &str)] =
        &[("lack", "Slack"), ("potify", "Spotify"), ("kype", "Skype"), ("pane", "Paint"), ("pain", "Paint")];
    let words: Vec<&str> = said.split(' ').collect();
    let bare = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().replace('\u{2019}', "'");
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    if words[0] == "Right" && words.get(1).is_some_and(|w| WRITTEN.contains(w)) {
        out.push("Write".into());
        i = 1;
    }
    while i < words.len() {
        let before = if i > 0 { bare(words[i - 1]) } else { String::new() };
        let opened = OPENED.iter().filter(|_| before.starts_with("open"));
        let found = HEARD.iter().filter(|_| BEFORE.contains(&before.as_str())).chain(opened).find_map(|(heard, name)| {
            let many = heard.split(' ').count();
            let these = words.get(i..i + many)?;
            (these.iter().map(|w| bare(w)).collect::<Vec<_>>().join(" ") == *heard).then_some((many, *name))
        });
        let Some((many, name)) = found else {
            out.push(words[i].to_string());
            i += 1;
            continue;
        };
        let last = words[i + many - 1];
        out.push(format!("{name}{}", &last[last.trim_end_matches(|c: char| !c.is_alphanumeric()).len()..]));
        i += many;
    }
    out.join(" ")
}

fn wav(sound: &[i16]) -> Vec<u8> {
    let size = sound.len() as u32 * 2;
    let mut file = Vec::with_capacity(44 + size as usize);
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(36 + size).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16u32.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&RATE.to_le_bytes());
    file.extend_from_slice(&(RATE * 2).to_le_bytes());
    file.extend_from_slice(&2u16.to_le_bytes());
    file.extend_from_slice(&16u16.to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&size.to_le_bytes());
    sound.iter().for_each(|s| file.extend_from_slice(&s.to_le_bytes()));
    file
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    /// MAGIC_CLIPS is a folder with recordings at 16 kHz. MAGIC_DATA has the model.
    #[tokio::test]
    #[ignore = "needs the voice model"]
    async fn recordings_are_written_down() {
        let paths = Paths::new(std::env::var("MAGIC_DATA").unwrap().into(), None);
        if VOICE.path(&paths).is_none() {
            crate::models::download_voice(&reqwest::Client::new(), &paths, |_, _| {}).await.unwrap();
        }
        get_ready(&paths);
        for file in std::fs::read_dir(std::env::var("MAGIC_CLIPS").unwrap()).unwrap().flatten() {
            if file.path().extension().is_none_or(|e| e != "wav") {
                continue;
            }
            let bytes = std::fs::read(file.path()).unwrap();
            // The sound starts right after this mark and its length
            let start = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
            let sound: Vec<i16> = bytes[start..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            let start = Instant::now();
            let said = write_down(&paths, &sound).await.unwrap();
            println!("{:.1?} {said}\n     {:?}", start.elapsed(), super::super::orders::order(&said));
        }
        assert_eq!(write_down(&paths, &[0; 32000]).await.unwrap(), "");
    }

    #[test]
    fn a_recording_ends_when_it_is_quiet() {
        // Talks on for `on` pieces after the key was let go
        let pieces = |on: usize| {
            let mut ending = Ending { levels: [0.01; 10].into_iter().chain([0.4; 20]).collect(), let_go: None };
            assert!(!ending.is_over(true) && !ending.is_over(false));
            (1..100).find(|i| {
                ending.levels.push(if *i <= on { 0.35 } else { 0.011 });
                ending.is_over(false)
            })
        };
        assert_eq!(pieces(0), Some(8));
        assert_eq!(pieces(6), Some(13));
        assert_eq!(pieces(15), Some(22));
        assert_eq!(pieces(90), Some(36), "music in the room is not waited for");
        // A loud room is quiet enough once the voice is gone
        let noise = Ending { levels: [0.05; 10].into_iter().chain([0.5; 20]).chain([0.055; 9]).collect(), let_go: None };
        assert!(noise.is_quiet(9));
    }

    #[test]
    fn a_muted_microphone_is_noticed() {
        assert!(is_off(&[0; 16000]) && !is_off(&[]));
        assert!(!is_off(&[0, 3, -2, 5].repeat(4000)));
    }

    #[test]
    fn names_of_apps_are_put_right() {
        for (heard, meant) in [
            ("Open notepad and tell me what's new on the score.", "Open notepad and tell me what's new on Discord."),
            ("Summarise my slap.", "Summarise my Slack."),
            ("Read my what's up, please", "Read my WhatsApp, please"),
            ("What's up?", "What's up?"),
            ("Open pane, open calculator.", "Open Paint, open calculator."),
            ("I am in pain", "I am in pain"),
            ("Right that I will be there at five.", "Write that I will be there at five."),
            ("Right, that is what I mean", "Right, that is what I mean"),
            ("hey what's up with the rent", "hey what's up with the rent"),
            ("Tell them the score was 3 to 1", "Tell them the score was 3 to 1"),
            ("Search YouTube for lo-fi", "Search YouTube for lo-fi"),
        ] {
            assert_eq!(spelled(heard), meant);
        }
    }

    #[test]
    #[ignore = "needs a microphone"]
    fn the_microphone_works() {
        let listening = AtomicBool::new(true);
        let mut levels = Vec::new();
        for _ in 0..3 {
            std::thread::scope(|s| {
                listening.store(true, Ordering::SeqCst);
                s.spawn(|| {
                    std::thread::sleep(Duration::from_millis(1500));
                    listening.store(false, Ordering::SeqCst);
                });
                let start = Instant::now();
                let mut first = None;
                let sound = record(&listening, |l| {
                    first.get_or_insert(start.elapsed());
                    levels.push(l)
                })
                .unwrap();
                println!("first sound after {first:?}, all took {:.1?}", start.elapsed());
                println!(
                    "{:.1} s, {} pieces, loudest {:.3}",
                    sound.len() as f32 / RATE as f32,
                    levels.len(),
                    levels.iter().fold(0.0, |a: f32, b| a.max(*b))
                );
            });
        }
    }
}
