use crate::paths::Paths;
use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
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

pub const CHAT: Model = Model {
    file: "gemma-4-E4B-it-Q4_0.gguf",
    size: 4_590_807_392,
    sha256: "a555b900214b477d8880e7832e0b8925e139b0159640036b09fe472b6f2097f2",
    url: "https://huggingface.co/ggml-org/gemma-4-E4B-it-GGUF/resolve/8903cb408c7df39cde2ed15fac397e6d7be92951/gemma-4-E4B-it-Q4_0.gguf",
};

impl Model {
    pub fn path(&self, paths: &Paths) -> Option<PathBuf> {
        paths.find_model(self.file, self.size)
    }
}

pub fn all_present(paths: &Paths) -> bool {
    EMBED.path(paths).is_some() && CHAT.path(paths).is_some()
}

/// Downloads whatever is missing. `progress` gets (bytes done, bytes total).
pub async fn download_missing(http: &reqwest::Client, paths: &Paths, progress: impl Fn(u64, u64)) -> Result<()> {
    let missing: Vec<&Model> = [&EMBED, &CHAT].into_iter().filter(|m| m.path(paths).is_none()).collect();
    let total = missing.iter().map(|m| m.size).sum();
    let dir = paths.models_download_dir();
    tokio::fs::create_dir_all(&dir).await?;
    let mut before = 0;
    for model in missing {
        download(http, model, &dir, |done| progress(before + done, total)).await?;
        before += model.size;
    }
    Ok(())
}

async fn download(http: &reqwest::Client, model: &Model, dir: &Path, progress: impl Fn(u64)) -> Result<()> {
    let part = dir.join(format!("{}.part", model.file));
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
