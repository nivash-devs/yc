use crate::paths::Paths;
use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub struct Model {
    pub file: &'static str,
    pub size: u64,
    sha256: &'static str,
    url: &'static str,
}

pub const EMBED: Model = Model {
    file: "Qwen3-Embedding-0.6B-Q8_0.gguf",
    size: 639_150_592,
    sha256: "06507c7b42688469c4e7298b0a1e16deff06caf291cf0a5b278c308249c3e439",
    url: "https://huggingface.co/Qwen/Qwen3-Embedding-0.6B-GGUF/resolve/370f27d7550e0def9b39c1f16d3fbaa13aa67728/Qwen3-Embedding-0.6B-Q8_0.gguf",
};

/// A model that writes, with the small helper that guesses its next words. Right guesses come almost for free.
pub struct Mind {
    pub id: &'static str,
    pub model: Model,
    pub helper: Model,
}

/// Three times as fast as the other one on a normal laptop, with half the memory
pub static FAST: Mind = Mind {
    id: "fast",
    model: Model {
        file: "gemma-4-E2B-it-Q4_0.gguf",
        size: 2_841_481_184,
        sha256: "8e30dff3ac4c8434c49a7036fa15564bdbb6044e42bf04550bf1a096ad7e6a52",
        url: "https://huggingface.co/ggml-org/gemma-4-E2B-it-GGUF/resolve/2a8538c2e2d4687953a86c422c7c623cfd022880/gemma-4-E2B-it-Q4_0.gguf",
    },
    helper: Model {
        file: "mtp-gemma-4-E2B-it-Q4_0.gguf",
        size: 59_235_872,
        sha256: "718d3a44057924d5840c65a0aeedf7929366adeeda92a2006955ccabaf645ef4",
        url: "https://huggingface.co/ggml-org/gemma-4-E2B-it-GGUF/resolve/2a8538c2e2d4687953a86c422c7c623cfd022880/mtp-gemma-4-E2B-it-Q4_0.gguf",
    },
};

pub static SMART: Mind = Mind {
    id: "smart",
    model: SMART_MODEL,
    helper: Model {
        file: "mtp-gemma-4-E4B-it-Q4_0.gguf",
        size: 59_678_240,
        sha256: "d19a11e4fd5019967d9296f77f4d3e139c8903909f70c3a9cf009c9af4b9b88d",
        url: "https://huggingface.co/ggml-org/gemma-4-E4B-it-GGUF/resolve/8903cb408c7df39cde2ed15fac397e6d7be92951/mtp-gemma-4-E4B-it-Q4_0.gguf",
    },
};

const SMART_MODEL: Model = Model {
    file: "gemma-4-E4B-it-Q4_0.gguf",
    size: 4_590_807_392,
    sha256: "a555b900214b477d8880e7832e0b8925e139b0159640036b09fe472b6f2097f2",
    url: "https://huggingface.co/ggml-org/gemma-4-E4B-it-GGUF/resolve/8903cb408c7df39cde2ed15fac397e6d7be92951/gemma-4-E4B-it-Q4_0.gguf",
};

/// Writes down what the user says, in about a second.
pub const VOICE: Model = Model {
    file: "ggml-parakeet-tdt-0.6b-v3-q4_k.bin",
    size: 415_611_879,
    sha256: "8b205b8b39c6535e153de6fb11c51db46125d45c4f16ba496fe41a0fe71b885e",
    url: "https://huggingface.co/ggml-org/parakeet-GGUF/resolve/35156454d1a39de06863303dd209fd2bed6ee079/ggml-parakeet-tdt-0.6b-v3-q4_k.bin",
};

impl Model {
    pub fn path(&self, paths: &Paths) -> Option<PathBuf> {
        paths.find_model(self.file, self.size)
    }
}

impl Mind {
    pub fn by_id(id: &str) -> Option<&'static Mind> {
        [&FAST, &SMART].into_iter().find(|m| m.id == id)
    }

    /// The one the user picked, or the one that is there already. A new user gets the better one.
    pub fn chosen(setting: &str, paths: &Paths) -> &'static Mind {
        let there = [&SMART, &FAST].into_iter().find(|m| m.model.path(paths).is_some());
        Self::by_id(setting).or(there).unwrap_or_else(|| Self::for_memory(crate::memory_size::total()))
    }

    /// The better one needs about 6 GB for itself, which would bring a small computer to a halt.
    fn for_memory(total: Option<u64>) -> &'static Mind {
        if total.is_some_and(|bytes| bytes < 12_000_000_000) { &FAST } else { &SMART }
    }

    /// Whether it can work. The helper is not needed for that.
    pub fn is_present(&self, paths: &Paths) -> bool {
        EMBED.path(paths).is_some() && self.model.path(paths).is_some()
    }

    fn missing(&'static self, paths: &Paths) -> Vec<&'static Model> {
        [&EMBED, &self.model, &self.helper].into_iter().filter(|m| m.path(paths).is_none()).collect()
    }

}

/// What has to be here. If a bigger AI writes, that is only the search.
fn missing(paths: &Paths, mind: Option<&'static Mind>) -> Vec<&'static Model> {
    match mind {
        Some(mind) => mind.missing(paths),
        None => [&EMBED].into_iter().filter(|m| m.path(paths).is_none()).collect(),
    }
}

pub fn left_to_download(paths: &Paths, mind: Option<&'static Mind>) -> u64 {
    let dir = paths.models_download_dir();
    // What is there already, if it was paused
    let there = |m: &Model| std::fs::metadata(part_of(m, &dir)).map_or(0, |f| f.len());
    missing(paths, mind).iter().map(|m| m.size.saturating_sub(there(m))).sum()
}

/// Downloads whatever is missing. `progress` gets (bytes done, bytes total).
pub async fn download_missing(
    http: &reqwest::Client,
    paths: &Paths,
    mind: Option<&'static Mind>,
    progress: impl Fn(u64, u64),
) -> Result<()> {
    download_all(http, paths, missing(paths, mind), progress).await
}

pub async fn download_voice(http: &reqwest::Client, paths: &Paths, progress: impl Fn(u64, u64)) -> Result<()> {
    download_all(http, paths, vec![&VOICE], progress).await
}

async fn download_all(
    http: &reqwest::Client,
    paths: &Paths,
    missing: Vec<&Model>,
    progress: impl Fn(u64, u64),
) -> Result<()> {
    let total = missing.iter().map(|m| m.size).sum();
    let dir = paths.models_download_dir();
    tokio::fs::create_dir_all(&dir).await?;
    let mut before = 0;
    for model in missing {
        let mut tries = 0;
        while let Err(error) = download(http, model, &dir, |done| progress(before + done, total)).await {
            tries += 1;
            // A damaged file is gone by now, and loading all of it again is for the user to decide
            if tries == 5 || !part_of(model, &dir).exists() {
                return Err(error);
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        before += model.size;
    }
    Ok(())
}

/// If only the internet is missing, so it can go on by itself later.
pub fn is_offline(error: &anyhow::Error) -> bool {
    error.chain().any(|e| e.downcast_ref::<reqwest::Error>().is_some_and(|e| !e.is_status() && !e.is_builder()))
}

fn part_of(model: &Model, dir: &Path) -> PathBuf {
    dir.join(format!("{}.part", model.file))
}

async fn download(http: &reqwest::Client, model: &Model, dir: &Path, progress: impl Fn(u64)) -> Result<()> {
    let part = part_of(model, dir);
    let mut hasher = Sha256::new();
    let mut done = 0u64;

    // Pick up where an interrupted download stopped
    if let Ok(mut existing) = tokio::fs::File::open(&part).await {
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = existing.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            done += n as u64;
        }
    }
    if done > model.size {
        tokio::fs::remove_file(&part).await?;
        hasher = Sha256::new();
        done = 0;
    }

    if done < model.size {
        let mut request = http.get(model.url);
        if done > 0 {
            request = request.header("Range", format!("bytes={done}-"));
        }
        let response = request.send().await.context("Could not reach the download server")?.error_for_status()?;
        let resumed = response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
        if done > 0 && !resumed {
            hasher = Sha256::new();
            done = 0;
        }
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(&part)
            .await?;
        let mut stream = response.bytes_stream();
        while let Some(bytes) = stream.next().await {
            let bytes = bytes.context("The download was interrupted. Try again and it will continue")?;
            file.write_all(&bytes).await?;
            hasher.update(&bytes);
            done += bytes.len() as u64;
            progress(done);
        }
        file.flush().await?;
        file.sync_all().await?;
    }

    if done < model.size {
        bail!("The download was interrupted. Try again and it will continue");
    }
    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != model.sha256 {
        tokio::fs::remove_file(&part).await?;
        bail!("{} was damaged while downloading. Try again", model.file);
    }
    tokio::fs::rename(&part, dir.join(model.file)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_user_gets_the_better_one() {
        let data = tempfile::tempdir().unwrap();
        let paths = Paths::without_models(data.path().into());
        assert_eq!(Mind::for_memory(Some(16_900_000_000)).id, "smart");
        assert_eq!(Mind::for_memory(None).id, "smart");
        assert_eq!(Mind::for_memory(Some(8_500_000_000)).id, "fast");
        assert_eq!(Mind::chosen("fast", &paths).id, "fast");
        // Whoever has the fast one from before does not download 5 GB again
        std::fs::create_dir_all(paths.models_download_dir()).unwrap();
        let file = std::fs::File::create(paths.models_download_dir().join(FAST.model.file)).unwrap();
        file.set_len(FAST.model.size).unwrap();
        assert_eq!(Mind::chosen("", &paths).id, "fast");
        assert_eq!(Mind::chosen("smart", &paths).id, "smart");
    }
}
