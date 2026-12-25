//! Hears what the user says while they hold the key, and writes it down. The sound stays in memory and is gone after
//! that, and nothing leaves the computer.
use crate::models::VOICE;
use crate::paths::Paths;
use anyhow::{Context, Result, bail};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

#[cfg_attr(windows, path = "voice_windows.rs")]
#[cfg_attr(target_os = "macos", path = "voice_mac.rs")]
mod system;
#[cfg(target_os = "macos")]
pub use system::{ask_to_listen, may_listen};
pub use system::record;

const RATE: u32 = 16_000;
/// A twentieth of a second
const PIECE: usize = RATE as usize / 20;
const LONGEST: Duration = Duration::from_secs(60);
/// People let go of the key while they say the last word
const TAIL: Duration = Duration::from_millis(250);

fn loudness(sound: &[i16]) -> f32 {
    let power = sound.iter().map(|s| (*s as f32 / 32768.0).powi(2)).sum::<f32>() / sound.len().max(1) as f32;
    (power.sqrt() * 9.0).min(1.0)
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
    Ok(if said.chars().any(char::is_alphanumeric) { said } else { String::new() })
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
