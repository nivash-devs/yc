//! The bigger AIs a user can pick to do the writing, ChatGPT, Claude, Gemini, Grok, DeepSeek and Kimi. Nothing goes there
//! until the user picks one. From then on that one gets what the AI on this computer would get, which is the question
//! and the passages that fit it, and nothing that came through a Google sign-in, because Google forbids that.
use crate::connect::google::came_back;
use crate::core::Core;
use crate::db::Db;
use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::StreamExt;
use reqwest::{Response, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::TcpListener;

const PATIENCE: Duration = Duration::from_secs(10 * 60);
/// The place OpenAI knows. Later sign-ins may use any other.
const DOOR: u16 = 1455;
const MAY_ASK: &str = "chatgpt.tokens.use.direct";
const SCOPES: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Mind {
    Chatgpt,
    Claude,
    Gemini,
    Grok,
    Deepseek,
    Kimi,
}

impl Mind {
    pub const ALL: [Mind; 6] = [Mind::Chatgpt, Mind::Claude, Mind::Gemini, Mind::Grok, Mind::Deepseek, Mind::Kimi];

    pub fn name(self) -> &'static str {
        match self {
            Mind::Chatgpt => "ChatGPT",
            Mind::Claude => "Claude",
            Mind::Gemini => "Gemini",
            Mind::Grok => "Grok",
            Mind::Deepseek => "DeepSeek",
            Mind::Kimi => "Kimi",
        }
    }

    /// How it is written down.
    pub fn id(self) -> &'static str {
        match self {
            Mind::Chatgpt => "chatgpt",
            Mind::Claude => "claude",
            Mind::Gemini => "gemini",
            Mind::Grok => "grok",
            Mind::Deepseek => "deepseek",
            Mind::Kimi => "kimi",
        }
    }

    pub fn by_id(id: &str) -> Option<Mind> {
        Mind::ALL.into_iter().find(|m| m.id() == id)
    }

    fn setting(self) -> String {
        format!("{} key", self.id())
    }

    /// The best one for everyday work, then one to fall back on.
    fn models(self) -> &'static [&'static str] {
        match self {
            // Picked from the list OpenAI gives for the account
            Mind::Chatgpt => &[],
            Mind::Claude => &["claude-sonnet-5-6", "claude-haiku-5-5"],
            // The second one has a free allowance of its own
            Mind::Gemini => &["gemini-flash-latest", "gemini-3.5-flash-lite"],
            Mind::Grok => &["grok-4.7", "grok-4.5"],
            Mind::Deepseek => &["deepseek-flash"],
            Mind::Kimi => &["kimi-k3.2-flash"],
        }
    }
}

/// What one of them is asked, in the words of none of them.
struct Ask {
    rules: String,
    /// What was said so far, with the newest at the end
    talk: Vec<Value>,
    /// A step or a line, which is not worth long thinking
    is_short: bool,
}

impl Ask {
    fn new(messages: &Value, is_short: bool, shape: Option<&Value>) -> Self {
        let (rules, talk): (Vec<&Value>, Vec<&Value>) = messages.as_array().into_iter().flatten().partition(|m| m["role"] == "system");
        let mut rules: Vec<String> = rules.iter().filter_map(|m| m["content"].as_str()).map(str::to_string).collect();
        // The AI on this computer can write nothing else, the others have to be told
        rules.extend(shape.map(|shape| match shape.as_str() {
            Some(grammar) => format!("Your whole answer has to fit this grammar, with nothing before or after it:\n{grammar}"),
            None => format!("Answer only with JSON that fits this schema, with nothing before or after it:\n{shape}"),
        }));
        Self { rules: rules.join("\n\n"), talk: talk.into_iter().cloned().collect(), is_short }
    }

    fn body(&self, mind: Mind, model: &str) -> Value {
        match mind {
            Mind::Chatgpt => json!({ "model": model, "instructions": self.rules, "input": self.talk, "store": false, "stream": true }),
            Mind::Claude => {
                // Its thinking counts too, so this is far more than any answer needs
                let mut body = json!({ "model": model, "system": self.rules, "messages": self.talk, "max_tokens": 16_000, "stream": true });
                if self.is_short {
                    body["output_config"] = json!({ "effort": "low" });
                }
                body
            }
            _ => {
                let mut talk = self.talk.clone();
                talk.insert(0, json!({ "role": "system", "content": self.rules }));
                json!({ "model": model, "messages": talk, "stream": true })
            }
        }
    }
}

/// Only the part that was asked for. Some put a fence around it or a sentence before it.
fn shaped(written: &str, shape: &Value) -> String {
    if shape.is_string() {
        return written.lines().filter(|l| !l.trim_start().starts_with("```")).collect::<Vec<_>>().join("\n").trim().to_string();
    }
    match (written.find('{'), written.rfind('}')) {
        (Some(start), Some(end)) if start < end => written[start..=end].to_string(),
        _ => written.trim().to_string(),
    }
}

/// Where they answer. Tests put made-up ones here.
#[derive(Clone, Debug)]
pub struct Places {
    pub sign_in: String,
    pub token: String,
    pub revoke: String,
    pub issuer: String,
    pub openai: String,
    pub claude: String,
    pub gemini: String,
    pub grok: String,
    pub deepseek: String,
    pub kimi: String,
    pub door: u16,
}

impl Default for Places {
    fn default() -> Self {
        Self {
            sign_in: "https://auth.openai.com/api/accounts/authorize".into(),
            token: "https://auth.openai.com/api/accounts/oauth/token".into(),
            revoke: "https://auth.openai.com/api/accounts/oauth/revoke".into(),
            issuer: "https://auth.openai.com".into(),
            openai: "https://api.openai.com/v1".into(),
            claude: "https://api.anthropic.com/v1".into(),
            gemini: "https://generativelanguage.googleapis.com/v1beta/openai".into(),
            grok: "https://api.grok.com/v1".into(),
            deepseek: "https://api.deepseek.com".into(),
            kimi: "https://api.moonshot.ai/v1".into(),
            door: DOOR,
        }
    }
}

/// What OpenAI knows this installation by. Stays when the user signs out.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
struct App {
    host: String,
    /// Handed out at the first sign-in
    client: String,
}

impl App {
    fn of(db: &Db) -> Result<Self> {
        let known: Self = serde_json::from_str(&db.setting("chatgpt app")?).unwrap_or_default();
        if !known.host.is_empty() {
            return Ok(known);
        }
        let new = Self { host: format!("urn:uuid:{}", uuid()?), client: String::new() };
        new.save(db)?;
        Ok(new)
    }

    fn save(&self, db: &Db) -> Result<()> {
        db.save_setting("chatgpt app", &serde_json::to_string(self)?)
    }
}

/// The sign-in to ChatGPT. Never leaves the locked database but to OpenAI.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
struct Account {
    client: String,
    email: String,
    refresh: String,
}

impl Account {
    fn of(db: &Db) -> Option<Self> {
        serde_json::from_str::<Self>(&db.setting("chatgpt").ok()?).ok().filter(|a| !a.refresh.is_empty())
    }

    fn save(&self, db: &Db) -> Result<()> {
        db.save_setting("chatgpt", &serde_json::to_string(self)?)
    }
}

impl Places {
    fn of(&self, mind: Mind) -> &str {
        match mind {
            Mind::Chatgpt => &self.openai,
            Mind::Claude => &self.claude,
            Mind::Gemini => &self.gemini,
            Mind::Grok => &self.grok,
            Mind::Deepseek => &self.deepseek,
            Mind::Kimi => &self.kimi,
        }
    }
}

#[derive(Serialize, Debug, PartialEq)]
pub struct View {
    pub connected: Vec<Mind>,
    /// The one that writes, or none if that is the AI on this computer
    pub brain: Option<Mind>,
    /// Whose ChatGPT it is
    pub email: String,
    /// If a Google account is connected, which can't stay with a bigger AI
    pub google: bool,
}

pub fn view(core: &Core) -> View {
    View {
        connected: Mind::ALL.into_iter().filter(|mind| is_connected(&core.db, *mind)).collect(),
        brain: core.brain(),
        email: Account::of(&core.db).map(|a| a.email).unwrap_or_default(),
        google: crate::connect::is_google(&core.db),
    }
}

pub fn is_connected(db: &Db, mind: Mind) -> bool {
    match mind {
        Mind::Chatgpt => Account::of(db).is_some(),
        mind => db.setting(&mind.setting()).is_ok_and(|key| !key.is_empty()),
    }
}

/// Lets one of them write from now on, or the AI on this computer again.
pub async fn pick(core: &Core, mind: Option<Mind>, leave_google: bool) -> Result<()> {
    let Some(mind) = mind else { return core.set_brain(None).await };
    if !is_connected(&core.db, mind) {
        bail!("{} isn't connected", mind.name());
    }
    // Google lets nobody pass on what came through its sign-in, so it goes before the other one comes
    core.connect.google.cancel();
    if crate::connect::is_google(&core.db) {
        if !leave_google {
            bail!("Disconnect Google first. It doesn't let apps pass your mails on to {}", mind.name());
        }
        crate::connect::disconnect_google(core).await?;
    }
    core.set_brain(Some(mind)).await
}

const OFFLINE: &str = "can't be reached right now";
const SIGNED_OUT: &str = "ChatGPT signed Entopia out. Connect it again on the AI page";

fn bad_key(mind: Mind) -> anyhow::Error {
    anyhow::anyhow!("{} doesn't know that key. Copy the whole key again", mind.name())
}

/// It said no before it wrote a word.
#[derive(Debug)]
struct No {
    status: u16,
    code: String,
    said: String,
}

pub struct Outside {
    pub places: Places,
    http: reqwest::Client,
    /// Works for an hour. Holding this also keeps two refreshes from using up the same token.
    access: tokio::sync::Mutex<Option<(String, String, Instant)>>,
    cancel: tokio::sync::Notify,
    /// The wait before it asks a busy one again
    pub pause: Duration,
}

impl Default for Outside {
    fn default() -> Self {
        Self::new(Places::default())
    }
}

impl Outside {
    pub fn new(places: Places) -> Self {
        // Without a limit for the whole answer, which can take minutes, but with one for silence
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(180))
            .build()
            .unwrap_or_default();
        Self { places, http, access: Default::default(), cancel: Default::default(), pause: Duration::from_secs(2) }
    }

    pub fn cancel(&self) {
        self.cancel.notify_waiters();
    }

    /// Opens OpenAI's page and waits for the user's yes.
    pub async fn sign_in(&self, db: &Db, open: impl FnOnce(&str) -> Result<()>) -> Result<()> {
        self.cancel();
        let mut app = App::of(db)?;
        let is_new = app.client.is_empty();
        let listener = match TcpListener::bind(("127.0.0.1", self.places.door)).await {
            Ok(listener) => listener,
            // Only the first sign-in needs that one place
            Err(_) if !is_new => TcpListener::bind("127.0.0.1:0").await?,
            Err(_) => bail!("Another program is waiting for a ChatGPT sign-in, like Codex. Close it and try again"),
        };
        let back = format!("http://127.0.0.1:{}/auth/callback", listener.local_addr()?.port());
        let (state, nonce, verifier) = (crate::lock::new_key()?, crate::lock::new_key()?, crate::lock::new_key()?);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let mut asks = vec![
            ("client_id", if is_new { "dynamic_agent_client" } else { &app.client }),
            ("ext_agent_host_id", &app.host),
            ("response_type", "code"),
            ("redirect_uri", &back),
            ("scope", SCOPES),
            ("resource", &self.places.openai),
            ("state", &state),
            ("nonce", &nonce),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ];
        asks.push(if is_new { ("agent_name_hint", "Entopia") } else { ("prompt", "consent") });
        let page = Url::parse_with_params(&self.places.sign_in, asks)?;
        open(page.as_str())?;
        let came = tokio::select! {
            came = came_back(listener, &state, "ChatGPT") => came?,
            stopped = async {
                tokio::select! {
                    _ = self.cancel.notified() => "Stopped",
                    _ = tokio::time::sleep(PATIENCE) => "Nobody signed in, so I stopped waiting",
                }
            } => {
                // Perhaps OpenAI no longer knows this installation and showed an error, so the next try starts anew
                App { client: String::new(), ..app }.save(db)?;
                bail!(stopped)
            }
        };
        let value = |name: &str| came.query_pairs().find(|p| p.0 == name).map(|p| p.1.into_owned());
        let given = value("client_id").unwrap_or_default();
        if is_new {
            app.client = given;
        } else if !given.is_empty() && given != app.client {
            bail!("That sign-in was not for Entopia");
        }
        if app.client.is_empty() {
            bail!("ChatGPT didn't finish the sign-in, try once more");
        }
        let code = value("code").context("The sign-in was lost")?;
        let answer = self
            .token(&[
                ("grant_type", "authorization_code"),
                ("client_id", &app.client),
                ("code", &code),
                ("code_verifier", &verifier),
                ("redirect_uri", &back),
                ("resource", &self.places.openai),
            ])
            .await?;
        let text = |name: &str| answer[name].as_str().unwrap_or_default().to_string();
        let note = check_note(&text("id_token"), &self.places.issuer, &app.client, &nonce)?;
        app.save(db)?;
        if !text("scope").split(' ').any(|s| s == MAY_ASK) {
            bail!("ChatGPT didn't give Entopia leave to use your plan. Leave that switched on when you say yes there");
        }
        let email = note["email"].as_str().unwrap_or_default().to_string();
        let account = Account { client: app.client, email, refresh: text("refresh_token") };
        if account.refresh.is_empty() {
            bail!("ChatGPT didn't let Entopia stay signed in, try once more");
        }
        account.save(db)?;
        *self.access.lock().await = None;
        Ok(())
    }

    /// OpenAI forgets the sign-in too, if it can be reached.
    pub async fn sign_out(&self, db: &Db) -> Result<()> {
        self.cancel();
        let mut access = self.access.lock().await;
        let account = Account::of(db);
        db.save_setting("chatgpt", "")?;
        *access = None;
        if let Some(account) = account {
            let form = [("token", account.refresh.as_str()), ("token_type_hint", "refresh_token"), ("client_id", &account.client)];
            let _ = self.post(&self.places.revoke, &form).await;
        }
        Ok(())
    }

    async fn post(&self, place: &str, form: &[(&str, &str)]) -> Result<Response> {
        let body = Url::parse_with_params("http://form", form)?.query().unwrap_or_default().to_string();
        let ask = self.http.post(place).header("Content-Type", "application/x-www-form-urlencoded").body(body);
        let ask = ask.timeout(Duration::from_secs(60)).send();
        // The message of the error could have a secret in it
        ask.await.map_err(|_| anyhow::anyhow!("ChatGPT {OFFLINE}"))
    }

    async fn token(&self, form: &[(&str, &str)]) -> Result<Value> {
        const OVER: [&str; 6] = [
            "invalid_grant",
            "invalid_refresh_token",
            "token_expired",
            "refresh_token_expired",
            "refresh_token_invalidated",
            "refresh_token_reused",
        ];
        let answer = self.post(&self.places.token, form).await?;
        let status = answer.status();
        let said: Value = answer.json().await.unwrap_or_default();
        if status.is_success() {
            return Ok(said);
        }
        let code = said["error"].as_str().or(said["error"]["code"].as_str()).unwrap_or_default();
        if OVER.contains(&code) {
            bail!(SIGNED_OUT);
        }
        if status.is_server_error() {
            bail!("ChatGPT {OFFLINE}");
        }
        bail!("ChatGPT didn't take the sign-in ({})", status.as_u16())
    }

    async fn access(&self, db: &Db, anew: bool) -> Result<String> {
        let mut access = self.access.lock().await;
        // Read behind the lock, because every refresh hands out a new one
        let mut account = Account::of(db).context("ChatGPT isn't connected")?;
        if let Some((token, of, until)) = &*access
            && !anew
            && *of == account.client
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let answer = self
            .token(&[
                ("grant_type", "refresh_token"),
                ("client_id", &account.client),
                ("refresh_token", &account.refresh),
                ("resource", &self.places.openai),
            ])
            .await;
        let answer = match answer {
            Err(error) if error.to_string() == SIGNED_OUT => {
                db.save_setting("chatgpt", "")?;
                *access = None;
                return Err(error);
            }
            answer => answer?,
        };
        if let Some(next) = answer["refresh_token"].as_str().filter(|t| !t.is_empty()) {
            account.refresh = next.to_string();
            account.save(db)?;
        }
        let token = answer["access_token"].as_str().context("ChatGPT gave no access")?.to_string();
        let long = answer["expires_in"].as_u64().unwrap_or(3600).saturating_sub(120);
        *access = Some((token.clone(), account.client, Instant::now() + Duration::from_secs(long)));
        Ok(token)
    }

    /// Tries a key and keeps it if the other side knows it.
    pub async fn add_key(&self, db: &Db, mind: Mind, key: &str) -> Result<()> {
        let key = key.trim();
        if mind == Mind::Chatgpt {
            bail!("ChatGPT needs no key");
        }
        if key.is_empty() || key.len() > 300 || !key.chars().all(|c| c.is_ascii_graphic()) {
            return Err(bad_key(mind));
        }
        let ask = with_key(self.http.get(format!("{}/models", self.places.of(mind))), mind, key).timeout(Duration::from_secs(60));
        let answer = ask.send().await.map_err(|_| anyhow::anyhow!("{} {OFFLINE}", mind.name()))?;
        if !answer.status().is_success() {
            return Err(refused(mind, &no(answer).await));
        }
        db.save_setting(&mind.setting(), key)
    }

    /// Streams what comes next, like the AI on this computer does. With a `shape` it comes in one piece.
    pub async fn write(
        &self,
        db: &Db,
        mind: Mind,
        messages: &Value,
        is_short: bool,
        shape: Option<&Value>,
        mut on_text: impl FnMut(&str),
    ) -> Result<()> {
        let ask = Ask::new(messages, is_short, shape);
        let answer = match mind {
            Mind::Chatgpt => self.ask_chatgpt(db, &ask).await?,
            mind => self.ask_with_key(db, mind, &ask).await?,
        };
        let Some(shape) = shape else { return read(mind, answer, &mut on_text).await };
        let mut written = String::new();
        read(mind, answer, &mut |text: &str| written.push_str(text)).await?;
        on_text(&shaped(&written, shape));
        Ok(())
    }

    async fn ask_chatgpt(&self, db: &Db, ask: &Ask) -> Result<Response> {
        let (mut anew, mut waited) = (false, false);
        loop {
            let token = self.access(db, anew).await?;
            let result = match self.model(&token).await? {
                Err(no) => Err(no),
                Ok(model) => {
                    let place = format!("{}/responses", self.places.openai);
                    self.send(Mind::Chatgpt, &place, &token, &ask.body(Mind::Chatgpt, &model)).await?
                }
            };
            match result {
                Ok(answer) => return Ok(answer),
                Err(no) if no.status == 401 && !anew => anew = true,
                Err(no) if no.status == 503 && !waited => {
                    waited = true;
                    tokio::time::sleep(self.pause).await;
                }
                Err(no) => return Err(refused(Mind::Chatgpt, &no)),
            }
        }
    }

    /// The first one OpenAI shows this user.
    async fn model(&self, token: &str) -> Result<std::result::Result<String, No>> {
        let ask = self.http.get(format!("{}/models", self.places.openai)).bearer_auth(token).timeout(Duration::from_secs(60));
        let answer = ask.send().await.map_err(|_| anyhow::anyhow!("ChatGPT {OFFLINE}"))?;
        if !answer.status().is_success() {
            return Ok(Err(no(answer).await));
        }
        let said: Value = answer.json().await.unwrap_or_default();
        let shown = said["models"].as_array().into_iter().flatten().find(|m| m["visibility"] == "list");
        let model = shown.and_then(|m| m["slug"].as_str()).context("ChatGPT has no model for this account")?;
        Ok(Ok(model.to_string()))
    }

    async fn ask_with_key(&self, db: &Db, mind: Mind, ask: &Ask) -> Result<Response> {
        let key = db.setting(&mind.setting())?;
        if key.is_empty() {
            bail!("{} isn't connected. Connect it again on the AI page", mind.name());
        }
        let place = format!("{}/{}", self.places.of(mind), if mind == Mind::Claude { "messages" } else { "chat/completions" });
        let mut last = None;
        for model in mind.models() {
            match self.send(mind, &place, &key, &ask.body(mind, model)).await? {
                Ok(answer) => return Ok(answer),
                // Used up, busy or gone, so the other one gets a try
                Err(no) if [404, 429, 503, 529].contains(&no.status) && !no.is_broke() => last = Some(no),
                Err(no) => return Err(refused(mind, &no)),
            }
        }
        Err(refused(mind, &last.context("There is no model")?))
    }

    async fn send(&self, mind: Mind, place: &str, key: &str, body: &Value) -> Result<std::result::Result<Response, No>> {
        let answer = with_key(self.http.post(place), mind, key).json(body).send().await;
        let answer = answer.map_err(|_| anyhow::anyhow!("{} {OFFLINE}", mind.name()))?;
        Ok(if answer.status().is_success() { Ok(answer) } else { Err(no(answer).await) })
    }
}

/// Anthropic wants the key in a place of its own, and to know which edition of its rules this was written for.
fn with_key(ask: reqwest::RequestBuilder, mind: Mind, key: &str) -> reqwest::RequestBuilder {
    match mind {
        Mind::Claude => ask.header("x-api-key", key).header("anthropic-version", "2026-10-21"),
        _ => ask.bearer_auth(key),
    }
}

impl No {
    /// The account has no money on it. Every one of them says that in its own way.
    fn is_broke(&self) -> bool {
        let said = self.said.to_lowercase();
        self.status == 402
            || self.code == "exceeded_current_quota_error"
            || ["insufficient balance", "balance is insufficient", "balance is too low", "purchase credits", "no credits", "any credits", "out of credits"]
                .iter()
                .any(|words| said.contains(words))
    }

    fn is_bad_key(&self) -> bool {
        self.status == 401 || (self.status == 400 && self.said.to_lowercase().contains("api key"))
    }
}

async fn no(answer: Response) -> No {
    let status = answer.status().as_u16();
    let said: Value = answer.json().await.unwrap_or_default();
    // Google sometimes puts it into a list
    let whole = if said.is_array() { &said[0] } else { &said };
    let error = &whole["error"];
    let words = |all: &[&Value]| all.iter().find_map(|v| v.as_str()).unwrap_or_default().to_string();
    No {
        status,
        code: words(&[&error["details"]["error_code"], &error["code"], &error["type"], &error["status"], &whole["code"]]),
        said: words(&[&error["message"], error, &whole["detail"]]),
    }
}

/// What the user reads about it. Nothing the other side wrote goes into it.
fn refused(mind: Mind, no: &No) -> anyhow::Error {
    let name = mind.name();
    if mind == Mind::Chatgpt {
        return anyhow::anyhow!(match (no.status, no.code.as_str()) {
            (_, "subscription_sharing_user_not_eligible") => "ChatGPT doesn't let this account be used in other apps yet".into(),
            (429, _) | (_, "subscription_sharing_usage_limit_exceeded") => {
                "Your ChatGPT plan is used up for now. Its settings show when it comes back".into()
            }
            (401, _) => SIGNED_OUT.into(),
            (403, _) => "ChatGPT doesn't allow this for your account or where you are".to_string(),
            (500.., _) => "ChatGPT is busy. Try again in a minute".into(),
            _ => format!("ChatGPT said no ({})", no.status),
        });
    }
    if no.is_bad_key() {
        return bad_key(mind);
    }
    if no.is_broke() {
        return anyhow::anyhow!("Your {name} account has no credit left. Add some on its website, then ask again");
    }
    if no.code == "enforced_spend_limit_reached" {
        return anyhow::anyhow!("Your {name} account has reached its spending limit. Its website shows when it goes on");
    }
    anyhow::anyhow!(match (mind, no.status) {
        (Mind::Gemini, 429) => "Today's free Gemini questions are used up. Try again later".into(),
        (Mind::Gemini, 400) if no.said.to_lowercase().contains("location") => "Google doesn't offer Gemini to apps where you are".into(),
        (_, 403) => format!("{name} doesn't allow this for your account or where you are"),
        (_, 429 | 500..) => format!("{name} is busy. Try again in a minute"),
        _ => format!("{name} said no ({})", no.status),
    })
}

/// All of them send events line by line, ChatGPT and Claude in words of their own.
async fn read(mind: Mind, answer: Response, on_text: &mut impl FnMut(&str)) -> Result<()> {
    let name = mind.name();
    let cut_off = || anyhow::anyhow!("{name} stopped in the middle. Ask again");
    let mut stream = answer.bytes_stream();
    let (mut buffer, wrote): (Vec<u8>, AtomicBool) = Default::default();
    let mut write = |text: &str| {
        wrote.fetch_or(!text.is_empty(), Relaxed);
        on_text(text);
    };
    while let Some(bytes) = stream.next().await {
        buffer.extend_from_slice(&bytes.map_err(|_| cut_off())?);
        while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else { continue };
            if data == "[DONE]" {
                return if wrote.load(Relaxed) { Ok(()) } else { Err(anyhow::anyhow!("{name} gave no answer")) };
            }
            let Ok(event) = serde_json::from_str::<Value>(data) else { continue };
            match (mind, event["type"].as_str().unwrap_or_default()) {
                (Mind::Chatgpt, "response.output_text.delta") => write(event["delta"].as_str().unwrap_or_default()),
                (Mind::Chatgpt, "response.completed") => {
                    return if wrote.load(Relaxed) { Ok(()) } else { Err(anyhow::anyhow!("{name} gave no answer")) };
                }
                (Mind::Chatgpt, "response.failed" | "response.incomplete" | "error") => {
                    let code = event["response"]["error"]["code"].as_str().or(event["code"].as_str());
                    match code {
                        Some(code) if code.starts_with("subscription_sharing") => {
                            let status = if code.ends_with("unavailable") { 503 } else { 400 };
                            return Err(refused(mind, &No { status, code: code.into(), said: String::new() }));
                        }
                        _ => return Err(cut_off()),
                    }
                }
                (Mind::Claude, "content_block_delta") => write(event["delta"]["text"].as_str().unwrap_or_default()),
                (Mind::Claude, "message_stop") => {
                    return if wrote.load(Relaxed) { Ok(()) } else { Err(anyhow::anyhow!("{name} gave no answer")) };
                }
                (Mind::Claude, "error") if !wrote.load(Relaxed) => {
                    return Err(refused(mind, &No { status: 529, code: String::new(), said: String::new() }));
                }
                (Mind::Claude, "error") => return Err(cut_off()),
                (Mind::Chatgpt | Mind::Claude, _) => {}
                _ => {
                    if !event["error"].is_null() {
                        return Err(cut_off());
                    }
                    write(event["choices"][0]["delta"]["content"].as_str().unwrap_or_default());
                }
            }
        }
    }
    Err(cut_off())
}

/// The note about who signed in. It came straight from OpenAI over a locked line, which stands in for its signature
/// (OpenID Connect Core, 3.1.3.7). That it is meant for this sign-in is still checked.
fn check_note(note: &str, issuer: &str, client: &str, nonce: &str) -> Result<Value> {
    let middle = note.split('.').nth(1).unwrap_or_default();
    let read = URL_SAFE_NO_PAD.decode(middle.trim_end_matches('=')).unwrap_or_default();
    let read: Value = serde_json::from_slice(&read).unwrap_or_default();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let is_for_us = read["aud"] == client || read["aud"].as_array().is_some_and(|all| all.iter().any(|a| a == client));
    if read["iss"] != issuer || !is_for_us || read["nonce"] != nonce || read["exp"].as_i64().unwrap_or(0) + 60 < now {
        bail!("That sign-in was not for Entopia");
    }
    Ok(read)
}

fn uuid() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("No random numbers ({e})"))?;
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
}

/// Forgets one of them. If it was the one that writes, the AI on this computer does that again.
pub async fn disconnect(core: &Core, mind: Mind) -> Result<()> {
    if core.brain() == Some(mind) {
        core.set_brain(None).await?;
    }
    match mind {
        Mind::Chatgpt => core.outside.sign_out(&core.db).await,
        mind => core.db.save_setting(&mind.setting(), ""),
    }
}

#[cfg(test)]
#[path = "outside_tests.rs"]
mod tests;
