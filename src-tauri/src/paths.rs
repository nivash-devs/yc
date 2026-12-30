use crate::lock::Key;
use std::path::{Path, PathBuf};

/// Where the app keeps its data and finds its bundled engine.
#[derive(Clone)]
pub struct Paths {
    pub data: PathBuf,
    pub engine: PathBuf,
    pub key: Key,
    model_dirs: Vec<PathBuf>,
}

impl Paths {
    pub fn new(data: PathBuf, resources: Option<PathBuf>) -> Self {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut model_dirs = vec![data.join("models")];
        let bundled = resources.map(|r| r.join("engine")).filter(|p| p.exists());
        if cfg!(debug_assertions) || bundled.is_none() {
            model_dirs.push(project.join("models"));
        }
        let engine = bundled.unwrap_or_else(|| project.join("engine"));
        let key = Key::of(&data);
        Self { data, engine, key, model_dirs }
    }

    /// For tests that must not start the AI or fill the password store.
    pub fn without_models(data: PathBuf) -> Self {
        let mut paths = Self::new(data, None);
        paths.model_dirs.truncate(1);
        paths.key = Key::for_tests();
        paths
    }

    pub fn database(&self) -> PathBuf {
        self.data.join("index.db")
    }

    pub fn models_download_dir(&self) -> PathBuf {
        self.model_dirs[0].clone()
    }

    pub fn find_model(&self, file: &str, size: u64) -> Option<PathBuf> {
        self.model_dirs
            .iter()
            .map(|dir| dir.join(file))
            .find(|p| p.metadata().is_ok_and(|m| m.len() == size))
    }

    pub fn llama_server(&self) -> PathBuf {
        let name = if cfg!(windows) { "llama-server.exe" } else { "llama-server" };
        self.engine.join("llama").join(name)
    }

    /// Measures how fast a model runs here.
    pub fn llama_bench(&self) -> PathBuf {
        let name = if cfg!(windows) { "llama-bench.exe" } else { "llama-bench" };
        self.engine.join("llama").join(name)
    }

    pub fn parakeet(&self) -> PathBuf {
        let name = if cfg!(windows) { "parakeet-cli.exe" } else { "parakeet-cli" };
        self.engine.join("voice").join(name)
    }

    pub fn pdfium(&self) -> PathBuf {
        let name = if cfg!(windows) { "pdfium.dll" } else { "libpdfium.dylib" };
        self.engine.join(name)
    }
}
