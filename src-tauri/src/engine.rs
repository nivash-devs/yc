use crate::models::{self, Mind, Model};
use crate::paths::Paths;
use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::process::Stdio;
use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

const START_TIMEOUT: Duration = Duration::from_secs(240);

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub enum State {
    Off = 0,
    Starting = 1,
    Ready = 2,
    Failed = 3,
}

#[derive(Clone)]
struct Address {
    url: String,
    key: String,
}

struct Running {
    child: Child,
    address: Address,
}

/// One llama-server process that only this app can talk to.
struct Server {
    name: &'static str,
    model: StdMutex<&'static Model>,
    /// Guesses the next words of the model
    helper: StdMutex<Option<&'static Model>>,
    args: &'static [&'static str],
    /// Used after the first failure. Shorter pieces of work keep a busy graphics chip from being reset.
    careful: &'static [&'static str],
    /// How often the engine broke while working. 0 is normal, 1 is careful, 2 leaves out the graphics chip.
    failures: AtomicU8,
    running: Mutex<Option<Running>>,
    state: AtomicU8,
    last_used: StdMutex<Instant>,
    /// Known from the moment the process exists, so closing the app can stop it even while it loads
    pid: StdMutex<Option<u32>>,
}

impl Server {
    fn new(
        name: &'static str,
        model: &'static Model,
        helper: Option<&'static Model>,
        args: &'static [&'static str],
        careful: &'static [&'static str],
    ) -> Self {
        Self {
            name,
            model: StdMutex::new(model),
            helper: StdMutex::new(helper),
            args,
            careful,
            failures: AtomicU8::new(0),
            running: Mutex::new(None),
            state: AtomicU8::new(State::Off as u8),
            last_used: StdMutex::new(Instant::now()),
            pid: StdMutex::new(None),
        }
    }

    fn state(&self) -> State {
        match self.state.load(Ordering::Relaxed) {
            1 => State::Starting,
            2 => State::Ready,
            3 => State::Failed,
            _ => State::Off,
        }
    }

    fn touch(&self) {
        *self.last_used.lock().unwrap() = Instant::now();
    }
}

/// A cancelled question can cancel a start halfway, which must not look like it is still starting.
struct ResetIfDropped<'a>(&'a AtomicU8);

impl Drop for ResetIfDropped<'_> {
    fn drop(&mut self) {
        let (from, to) = (State::Starting as u8, State::Off as u8);
        let _ = self.0.compare_exchange(from, to, Ordering::Relaxed, Ordering::Relaxed);
    }
}

pub struct Engine {
    paths: Paths,
    http: reqwest::Client,
    embed: Server,
    chat: Server,
    closing: AtomicBool,
    #[cfg(windows)]
    job: job::Job,
}

impl Engine {
    pub fn new(paths: Paths, mind: &'static Mind) -> Result<Self> {
        #[cfg(unix)]
        for server in ["embed", "chat"] {
            leftovers::stop(&paths.data.join("logs").join(format!("{server}.pid")));
        }
        Ok(Self {
            paths,
            // Never send local traffic through a system proxy
            http: reqwest::Client::builder().no_proxy().build()?,
            embed: Server::new(
                "embed",
                &models::EMBED,
                None,
                &["--embedding", "--pooling", "last", "-c", "8192", "-b", "2048", "-ub", "2048", "-np", "4"],
                &[],
            ),
            chat: Server::new(
                "chat",
                &mind.model,
                Some(&mind.helper),
                &["-c", "12288", "-np", "1", "--cache-ram", "0"],
                &["-ub", "128"],
            ),
            closing: AtomicBool::new(false),
            #[cfg(windows)]
            job: job::Job::new()?,
        })
    }

    /// Lets another model write from now on.
    pub async fn use_mind(&self, mind: &'static Mind) {
        let mut slot = self.chat.running.lock().await;
        *self.chat.model.lock().unwrap() = &mind.model;
        *self.chat.helper.lock().unwrap() = Some(&mind.helper);
        self.chat.failures.store(0, Ordering::Relaxed);
        if let Some(mut running) = slot.take() {
            let _ = running.child.kill().await;
        }
        self.chat.state.store(State::Off as u8, Ordering::Relaxed);
    }

    pub fn embed_state(&self) -> State {
        self.embed.state()
    }

    pub fn chat_state(&self) -> State {
        self.chat.state()
    }

    pub async fn warm_embed(&self) -> Result<()> {
        self.ensure(&self.embed).await.map(|_| ())
    }

    /// Loads the big model and lets it read `system`, which it then remembers for every question.
    pub async fn warm_chat(&self, system: &str) -> Result<()> {
        if self.chat.state() == State::Ready {
            return self.ensure(&self.chat).await.map(|_| ());
        }
        self.read_ahead(system).await
    }

    /// Reads the start of a conversation again after something else was asked in between.
    pub async fn read_ahead(&self, system: &str) -> Result<()> {
        self.ensure(&self.chat).await?;
        let hello = json!([{ "role": "system", "content": system }, { "role": "user", "content": "Hello" }]);
        self.generate(&hello, 1, None, |_| {}).await
    }

    async fn ensure(&self, server: &Server) -> Result<Address> {
        let mut slot = server.running.lock().await;
        server.touch();
        if let Some(running) = slot.as_mut() {
            if running.child.try_wait()?.is_none() {
                return Ok(running.address.clone());
            }
            *slot = None;
        }
        server.state.store(State::Starting as u8, Ordering::Relaxed);
        let _reset = ResetIfDropped(&server.state);
        let failures = server.failures.load(Ordering::Relaxed);
        let mut started = self.start(server, failures).await;
        // Some graphics drivers cannot run the model, the processor always can
        for more in failures + 1..=2 {
            if started.is_ok() {
                break;
            }
            started = self.start(server, more).await;
            if started.is_ok() {
                server.failures.store(more, Ordering::Relaxed);
            }
        }
        match started {
            Ok(running) => {
                let address = running.address.clone();
                *slot = Some(running);
                server.state.store(State::Ready as u8, Ordering::Relaxed);
                server.touch();
                Ok(address)
            }
            Err(error) => {
                server.state.store(State::Failed as u8, Ordering::Relaxed);
                Err(error)
            }
        }
    }

    /// Stops an engine that broke while working. After a graphics reset it stays alive but fails every time.
    /// Returns whether trying again makes sense.
    async fn replace(&self, server: &Server, broken: &Address) -> bool {
        let mut slot = server.running.lock().await;
        // Another request may have replaced it already
        if slot.as_ref().is_some_and(|running| running.address.key != broken.key) {
            return true;
        }
        if let Some(mut running) = slot.take() {
            let _ = running.child.kill().await;
        }
        server.state.store(State::Off as u8, Ordering::Relaxed);
        let failures = server.failures.load(Ordering::Relaxed);
        server.failures.store((failures + 1).min(2), Ordering::Relaxed);
        failures < 2 && !self.closing.load(Ordering::Relaxed)
    }

    async fn start(&self, server: &Server, failures: u8) -> Result<Running> {
        if self.closing.load(Ordering::Relaxed) {
            bail!("The app is closing");
        }
        let model = *server.model.lock().unwrap();
        let model = model.path(&self.paths).ok_or_else(|| anyhow!("The AI model is not downloaded yet"))?;
        let extra = match failures {
            0 => &[],
            1 => server.careful,
            _ => &["--device", "none"],
        };
        let helper = server.helper.lock().unwrap().filter(|_| failures == 0).and_then(|h| h.path(&self.paths));
        let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let mut secret = [0u8; 24];
        getrandom::fill(&mut secret).map_err(|e| anyhow!("No random source: {e}"))?;
        let key: String = secret.iter().map(|b| format!("{b:02x}")).collect();

        let logs = self.paths.data.join("logs");
        std::fs::create_dir_all(&logs)?;
        let log = std::fs::File::create(logs.join(format!("{}.log", server.name)))?;

        let mut command = Command::new(self.paths.llama_server());
        command
            .arg("-m")
            .arg(model)
            .args(["--host", "127.0.0.1", "--port", &port.to_string(), "--no-ui", "--offline"])
            .args(server.args)
            .args(extra)
            .args(helper.iter().flat_map(|_| ["--spec-type", "draft-mtp", "--spec-draft-n-max", "3", "-md"]))
            .args(helper.iter())
            // Kept out of the command line, which other programs can read
            .env("LLAMA_API_KEY", &key)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let mut child = command.spawn().context("Could not start the AI engine")?;
        #[cfg(windows)]
        if let Some(handle) = child.raw_handle() {
            self.job.add(handle)?;
        }

        *server.pid.lock().unwrap() = child.id();
        #[cfg(unix)]
        if let Some(pid) = child.id() {
            std::fs::write(logs.join(format!("{}.pid", server.name)), pid.to_string())?;
        }

        let address = Address { url: format!("http://127.0.0.1:{port}"), key };
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            if let Some(status) = child.try_wait()? {
                bail!("The AI engine stopped while starting ({status})");
            }
            let health = self.http.get(format!("{}/health", address.url)).timeout(Duration::from_secs(2)).send().await;
            if health.is_ok_and(|r| r.status().is_success()) {
                return Ok(Running { child, address });
            }
            if Instant::now() > deadline {
                bail!("The AI engine took too long to start");
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    pub async fn embed_query(&self, question: &str) -> Result<Vec<f32>> {
        let input = format!(
            "Instruct: Given a question, retrieve passages from the user's files that answer it\nQuery: {question}"
        );
        self.embed_batch(&[input]).await?.pop().context("No embedding came back")
    }

    /// Embeds document passages. A passage that is too long for the model is shortened, never skipped.
    pub async fn embed_passages(&self, passages: &[String]) -> Result<Vec<Vec<f32>>> {
        let error = match self.embed_batch(passages).await {
            Ok(vectors) => return Ok(vectors),
            Err(error) => error,
        };
        if self.embed.state() != State::Ready || !error.is::<Rejected>() {
            return Err(error);
        }
        let mut vectors = Vec::with_capacity(passages.len());
        for passage in passages {
            let mut text = passage.clone();
            let vector = loop {
                match self.embed_batch(std::slice::from_ref(&text)).await {
                    Ok(mut one) => break one.pop().context("No embedding came back")?,
                    Err(e) if e.is::<Rejected>() && text.chars().count() > 100 => {
                        text = text.chars().take(text.chars().count() / 2).collect();
                    }
                    Err(e) => return Err(e),
                }
            };
            vectors.push(vector);
        }
        Ok(vectors)
    }

    async fn embed_batch(&self, input: &[String]) -> Result<Vec<Vec<f32>>> {
        loop {
            let address = self.ensure(&self.embed).await?;
            match self.request_embeddings(&address, input).await {
                Err(error) if is_broken(&error) && self.replace(&self.embed, &address).await => {}
                result => return result,
            }
        }
    }

    async fn request_embeddings(&self, address: &Address, input: &[String]) -> Result<Vec<Vec<f32>>> {
        let response = self
            .http
            .post(format!("{}/v1/embeddings", address.url))
            .bearer_auth(&address.key)
            .timeout(Duration::from_secs(300))
            .json(&json!({ "input": input }))
            .send()
            .await?;
        if !response.status().is_success() {
            let reason = response.text().await.unwrap_or_default();
            return Err(if reason.contains(COMPUTE_ERROR) { Broken.into() } else { Rejected(reason).into() });
        }
        let body: Value = response.json().await?;
        let rows = body["data"].as_array().context("Bad embedding reply")?;
        let mut vectors = vec![Vec::new(); input.len()];
        for row in rows {
            let index = row["index"].as_u64().context("Bad embedding reply")? as usize;
            let values = row["embedding"].as_array().context("Bad embedding reply")?;
            let vector: Vec<f32> = values.iter().filter_map(|v| v.as_f64()).map(|v| v as f32).collect();
            *vectors.get_mut(index).context("Bad embedding reply")? = normalize(vector);
        }
        if vectors.iter().any(|v| v.is_empty()) {
            bail!("Bad embedding reply");
        }
        Ok(vectors)
    }

    /// Streams what the big model writes next. Dropping the future stops the model too.
    /// With a `schema` the text is JSON of that shape.
    pub async fn generate(
        &self,
        messages: &Value,
        max_tokens: u32,
        schema: Option<&Value>,
        mut on_text: impl FnMut(&str),
    ) -> Result<()> {
        loop {
            let address = self.ensure(&self.chat).await?;
            let mut wrote = false;
            let result = self
                .request_text(&address, messages, max_tokens, schema, |text| {
                    wrote = true;
                    on_text(text);
                })
                .await;
            match result {
                // Half an answer is on the screen already, so this one cannot start over
                Err(error) if is_broken(&error) => {
                    if !self.replace(&self.chat, &address).await || wrote {
                        return Err(error);
                    }
                }
                result => return result,
            }
        }
    }

    async fn request_text(
        &self,
        address: &Address,
        messages: &Value,
        max_tokens: u32,
        schema: Option<&Value>,
        mut on_text: impl FnMut(&str),
    ) -> Result<()> {
        let mut body = json!({
            "messages": messages,
            "temperature": 0,
            "max_tokens": max_tokens,
            "stream": true,
            "chat_template_kwargs": { "enable_thinking": false }
        });
        if let Some(schema) = schema {
            body["response_format"] = json!({ "type": "json_schema", "json_schema": { "schema": schema } });
        }
        let response = self
            .http
            .post(format!("{}/v1/chat/completions", address.url))
            .bearer_auth(&address.key)
            .json(&body)
            .send()
            .await?;
        if !response.status().is_success() {
            let reason = response.text().await.unwrap_or_default();
            if reason.contains(COMPUTE_ERROR) {
                return Err(Broken.into());
            }
            bail!("The AI could not answer. {reason}");
        }
        let mut stream = response.bytes_stream();
        let mut buffer: Vec<u8> = Vec::new();
        while let Some(bytes) = stream.next().await {
            buffer.extend_from_slice(&bytes?);
            while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buffer.drain(..=end).collect();
                let line = String::from_utf8_lossy(&line);
                let Some(data) = line.trim().strip_prefix("data:") else { continue };
                if data.trim() == "[DONE]" {
                    self.chat.touch();
                    return Ok(());
                }
                let event: Value = serde_json::from_str(data)?;
                if let Some(message) = event["error"]["message"].as_str() {
                    if message.contains(COMPUTE_ERROR) {
                        return Err(Broken.into());
                    }
                    bail!("The AI could not answer. {message}");
                }
                if let Some(text) = event["choices"][0]["delta"]["content"].as_str() {
                    on_text(text);
                }
            }
        }
        Err(Broken.into())
    }

    /// Frees the big model's memory when nobody has asked anything for a while.
    pub async fn unload_chat_if_idle(&self, idle: Duration) {
        // A held lock means it is starting, so it is not idle
        let Ok(mut slot) = self.chat.running.try_lock() else { return };
        if slot.is_some() && self.chat.last_used.lock().unwrap().elapsed() > idle {
            *slot = None;
            self.chat.state.store(State::Off as u8, Ordering::Relaxed);
        }
    }

    /// Windows stops the servers by itself through the job object.
    pub fn shutdown(&self) {
        self.closing.store(true, Ordering::Relaxed);
        #[cfg(unix)]
        for server in [&self.embed, &self.chat] {
            if server.pid.lock().unwrap().take().is_some() {
                leftovers::stop(&self.paths.data.join("logs").join(format!("{}.pid", server.name)));
            }
        }
    }
}

/// What llama-server says when the graphics chip was reset or ran out of memory.
const COMPUTE_ERROR: &str = "Compute error";

#[derive(Debug)]
struct Broken;

impl std::fmt::Display for Broken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The AI engine stopped halfway. Ask again.")
    }
}

impl std::error::Error for Broken {}

/// Also true if the process died, which shows up as a lost connection.
fn is_broken(error: &anyhow::Error) -> bool {
    error.is::<Broken>() || error.is::<reqwest::Error>()
}

/// The engine is running but refused this input.
#[derive(Debug)]
struct Rejected(String);

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "The AI engine refused the text. {}", self.0)
    }
}

impl std::error::Error for Rejected {}

fn normalize(mut vector: Vec<f32>) -> Vec<f32> {
    let length = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    if length > 0.0 {
        vector.iter_mut().for_each(|v| *v /= length);
    }
    vector
}

/// Stops engine processes by the id written down when they started, also ones a crash left behind.
#[cfg(unix)]
mod leftovers {
    use std::path::Path;
    use std::process::Command;

    pub fn stop(note: &Path) {
        let Ok(pid) = std::fs::read_to_string(note) else { return };
        let _ = std::fs::remove_file(note);
        // The id may belong to some other program by now
        let name = Command::new("/bin/ps").args(["-p", pid.trim(), "-o", "comm="]).output();
        if name.is_ok_and(|n| String::from_utf8_lossy(&n.stdout).trim().ends_with("llama-server")) {
            let _ = Command::new("/bin/kill").args(["-9", pid.trim()]).status();
        }
    }
}

/// Ties the engine processes to this app, so they never outlive it, even after a crash.
#[cfg(windows)]
mod job {
    use anyhow::Result;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::JobObjects::*;

    pub struct Job(HANDLE);

    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        pub fn new() -> Result<Self> {
            unsafe {
                let job = CreateJobObjectW(None, None)?;
                let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of_val(&info) as u32,
                )?;
                Ok(Self(job))
            }
        }

        pub fn add(&self, process: std::os::windows::io::RawHandle) -> Result<()> {
            unsafe { AssignProcessToJobObject(self.0, HANDLE(process as _))? };
            Ok(())
        }
    }
}
