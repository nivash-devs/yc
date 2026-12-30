//! Signs in to Google in the browser and asks its services for what the user allowed. Only reading, nothing in here can
//! send, change or delete anything there. No server stands in between, and the sign-in is kept in the locked database.
use super::Wanted;
use crate::core::Core;
use crate::db::Db;
use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const MAIL: &str = "https://www.googleapis.com/auth/gmail.readonly";
const CALENDAR: &str = "https://www.googleapis.com/auth/calendar.readonly";
const FILES: &str = "https://www.googleapis.com/auth/drive.readonly";
/// How long the user has to say yes in the browser
const PATIENCE: Duration = Duration::from_secs(10 * 60);

/// Where Google answers. Tests put a made-up one here.
#[derive(Clone, Debug)]
pub struct Places {
    pub sign_in: String,
    pub token: String,
    pub revoke: String,
    pub mail: String,
    pub calendar: String,
    pub files: String,
}

impl Default for Places {
    fn default() -> Self {
        Self {
            sign_in: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            revoke: "https://oauth2.googleapis.com/revoke".into(),
            mail: "https://gmail.googleapis.com/gmail/v1/users/me".into(),
            calendar: "https://www.googleapis.com/calendar/v3".into(),
            files: "https://www.googleapis.com/drive/v3".into(),
        }
    }
}

/// What Google knows this app by.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Client {
    #[serde(rename = "client_id")]
    pub id: String,
    #[serde(rename = "client_secret", default)]
    pub secret: String,
}

impl Client {
    /// The file that Google Cloud hands out for a desktop app.
    pub fn from_file(text: &str) -> Result<Self> {
        let file: Value = serde_json::from_str(text).context("That is not the file from Google")?;
        if file.get("web").is_some() {
            bail!("That file is for a website. Make a client of the type Desktop app in Google Cloud and take its file");
        }
        let client: Self = file
            .get("installed")
            .and_then(|c| serde_json::from_value(c.clone()).ok())
            .context("That is not the file from Google. It starts with client_secret")?;
        Ok(client)
    }

    /// The one the user added, or else the one this app was built with.
    pub fn of(db: &Db) -> Option<Self> {
        let own = db.setting("google client").ok().and_then(|text| serde_json::from_str(&text).ok());
        own.or_else(|| {
            let id = option_env!("ARDENT_GOOGLE_ID").filter(|id| !id.is_empty())?;
            Some(Self { id: id.into(), secret: option_env!("ARDENT_GOOGLE_SECRET").unwrap_or_default().into() })
        })
    }
}

/// The sign-in, and how far everything was read.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Account {
    pub email: String,
    /// Gets new access every hour. Never leaves the locked database but to Google.
    pub refresh: String,
    pub has: Wanted,
    /// Mail: the point from which Google can tell what changed, and how far the first reading came
    pub history: String,
    pub page: String,
    pub threads: usize,
    pub mail_done: bool,
    /// Drive: the point from which Google can tell what changed, once everything was read
    pub changes: String,
    pub files_done: bool,
}

impl Account {
    pub fn of(db: &Db) -> Option<Self> {
        serde_json::from_str::<Self>(&db.setting("google").ok()?).ok().filter(|a| !a.refresh.is_empty())
    }

    /// Does nothing if the user disconnected or signed in anew in the meantime.
    pub fn save(&self, db: &Db) -> Result<()> {
        match Self::of(db) {
            Some(now) if now.refresh == self.refresh => self.store(db),
            _ => bail!(GONE),
        }
    }

    fn store(&self, db: &Db) -> Result<()> {
        db.save_setting("google", &serde_json::to_string(self)?)
    }
}

pub const GONE: &str = "Google was disconnected";
pub const SIGNED_OUT: &str = "Google signed Entopia out, connect it again";

/// Google said no.
#[derive(Debug)]
pub struct Refused {
    pub status: u16,
    reason: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.reason.as_str() {
            "accessNotConfigured" | "SERVICE_DISABLED" => {
                write!(f, "This service is still switched off in the Google Cloud project")
            }
            "insufficientPermissions" | "ACCESS_TOKEN_SCOPE_INSUFFICIENT" => {
                write!(f, "Google says Entopia may not read this, connect it again and leave the tick there")
            }
            _ => write!(f, "Google said no ({})", self.status),
        }
    }
}

impl std::error::Error for Refused {}

/// If Google answered with one of these.
pub fn is_refused(error: &anyhow::Error, status: &[u16]) -> bool {
    error.downcast_ref::<Refused>().is_some_and(|r| status.contains(&r.status))
}

pub struct Google {
    pub places: Places,
    http: reqwest::Client,
    /// Works for an hour. Only the refresh token it came from may use it.
    access: tokio::sync::Mutex<Option<(String, String, Instant)>>,
    cancel: tokio::sync::Notify,
    /// The first wait after Google asks for a break
    pub pause: Duration,
}

impl Google {
    pub fn new(places: Places) -> Self {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(120)).build().unwrap_or_default();
        Self { places, http, access: Default::default(), cancel: Default::default(), pause: Duration::from_secs(2) }
    }

    pub fn cancel(&self) {
        self.cancel.notify_waiters();
    }

    /// Opens the sign-in page and waits for the user's yes.
    pub async fn sign_in(&self, db: &Db, wanted: Wanted, open: impl FnOnce(&str) -> Result<()>) -> Result<Account> {
        let client = Client::of(db).context("The connection to Google isn't set up in this version yet")?;
        // A second try replaces the first one
        self.cancel();
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let back = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
        let (state, verifier) = (crate::lock::new_key()?, crate::lock::new_key()?);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let scopes = [(wanted.mail, MAIL), (wanted.calendar, CALENDAR), (wanted.files, FILES)];
        let scopes: Vec<&str> = scopes.into_iter().filter(|s| s.0).map(|s| s.1).collect();
        if scopes.is_empty() {
            bail!("Pick at least one thing to read");
        }
        let page = Url::parse_with_params(
            &self.places.sign_in,
            [
                ("client_id", client.id.as_str()),
                ("redirect_uri", &back),
                ("response_type", "code"),
                ("scope", &format!("openid email {}", scopes.join(" "))),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
                ("state", &state),
                ("access_type", "offline"),
                ("prompt", "consent"),
            ],
        )?;
        open(page.as_str())?;
        let came = tokio::select! {
            came = came_back(listener, &state, "Google") => came?,
            _ = self.cancel.notified() => bail!("Stopped"),
            _ = tokio::time::sleep(PATIENCE) => bail!("Nobody signed in, so I stopped waiting"),
        };
        let code = came.query_pairs().find(|p| p.0 == "code").map(|p| p.1.into_owned()).unwrap_or_default();
        let answer = self
            .token(&[
                ("client_id", &client.id),
                ("client_secret", &client.secret),
                ("code", &code),
                ("code_verifier", &verifier),
                ("redirect_uri", &back),
                ("grant_type", "authorization_code"),
            ])
            .await?;
        let text = |name: &str| answer[name].as_str().unwrap_or_default().to_string();
        let refresh = text("refresh_token");
        if refresh.is_empty() {
            bail!("Google didn't let Entopia stay signed in, try once more");
        }
        // The user can take away single ticks on Google's page
        let given = text("scope");
        let has = |scope| given.split(' ').any(|s| s == scope);
        let has = Wanted { mail: has(MAIL), calendar: has(CALENDAR), files: has(FILES) };
        if has == Wanted::default() {
            bail!("Google gave no permission. Leave the ticks on its page where they are");
        }
        let account = Account { email: email(&text("id_token")), refresh, has, ..Default::default() };
        account.store(db)?;
        *self.access.lock().await = None;
        Ok(account)
    }

    /// Google forgets the sign-in too, if it can be reached.
    pub async fn sign_out(&self, db: &Db) -> Result<()> {
        self.cancel();
        let account = Account::of(db);
        db.save_setting("google", "")?;
        *self.access.lock().await = None;
        if let Some(account) = account {
            let _ = self.post(&self.places.revoke, &[("token", &account.refresh)]).await;
        }
        Ok(())
    }

    async fn post(&self, place: &str, form: &[(&str, &str)]) -> Result<reqwest::Response> {
        let body = Url::parse_with_params("http://form", form)?.query().unwrap_or_default().to_string();
        let ask = self.http.post(place).header("Content-Type", "application/x-www-form-urlencoded").body(body);
        // The message of the error could have the address in it, and with it a secret
        ask.send().await.map_err(|_| anyhow::anyhow!(OFFLINE))
    }

    async fn token(&self, form: &[(&str, &str)]) -> Result<Value> {
        let answer = self.post(&self.places.token, form).await?;
        let status = answer.status();
        let said: Value = answer.json().await.unwrap_or_default();
        if status.is_success() {
            return Ok(said);
        }
        match said["error"].as_str().unwrap_or_default() {
            "invalid_grant" => bail!(SIGNED_OUT),
            "invalid_client" => bail!("Google doesn't know this app, the file from Google Cloud is wrong or was deleted"),
            _ if status.is_server_error() => bail!(OFFLINE),
            _ => bail!("Google didn't take the sign-in ({})", status.as_u16()),
        }
    }

    async fn access(&self, db: &Db, account: &Account, anew: bool) -> Result<String> {
        let mut access = self.access.lock().await;
        if let Some((token, of, until)) = &*access
            && !anew
            && *of == account.refresh
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let client = Client::of(db).context("The file from Google Cloud is gone")?;
        let answer = self
            .token(&[
                ("client_id", &client.id),
                ("client_secret", &client.secret),
                ("refresh_token", &account.refresh),
                ("grant_type", "refresh_token"),
            ])
            .await?;
        let token = answer["access_token"].as_str().context("Google gave no access")?.to_string();
        let long = answer["expires_in"].as_u64().unwrap_or(3600).saturating_sub(120);
        *access = Some((token.clone(), account.refresh.clone(), Instant::now() + Duration::from_secs(long)));
        Ok(token)
    }

    /// Asks one of the services. Waits and tries again if it is busy.
    pub async fn get(&self, core: &Core, account: &Account, place: &str, with: &[(&str, &str)]) -> Result<Vec<u8>> {
        const TRIES: u32 = 5;
        let place = Url::parse_with_params(place, with)?;
        let mut anew = false;
        for attempt in 0.. {
            let token = self.access(&core.db, account, anew).await?;
            let answer = self.http.get(place.clone()).bearer_auth(token).send().await;
            let answer = answer.map_err(|_| anyhow::anyhow!(OFFLINE))?;
            let status = answer.status().as_u16();
            if (200..300).contains(&status) {
                return Ok(answer.bytes().await.map_err(|_| anyhow::anyhow!(OFFLINE))?.to_vec());
            }
            let said: Value = answer.json().await.unwrap_or_default();
            let reason = reason(&said);
            let is_busy = status == 429 || status >= 500 || reason.ends_with("ateLimitExceeded") || reason == "RATE_LIMIT_EXCEEDED";
            if status == 401 {
                if anew {
                    bail!(SIGNED_OUT);
                }
                anew = true;
            } else if is_busy && attempt < TRIES {
                tokio::time::sleep(self.pause * 2u32.pow(attempt)).await;
            } else {
                return Err(Refused { status, reason }.into());
            }
        }
        unreachable!()
    }

    pub async fn json(&self, core: &Core, account: &Account, place: &str, with: &[(&str, &str)]) -> Result<Value> {
        Ok(serde_json::from_slice(&self.get(core, account, place, with).await?)?)
    }
}

const OFFLINE: &str = "Google can't be reached right now";

fn reason(said: &Value) -> String {
    let error = &said["error"];
    let details = error["details"].as_array().into_iter().flatten().find_map(|d| d["reason"].as_str());
    details.or(error["errors"][0]["reason"].as_str()).or(error["status"].as_str()).unwrap_or_default().to_string()
}

/// The address in the note Google sends along with the sign-in. It came straight from Google, so it needs no check.
fn email(note: &str) -> String {
    let middle = note.split('.').nth(1).unwrap_or_default();
    let read = URL_SAFE_NO_PAD.decode(middle.trim_end_matches('=')).unwrap_or_default();
    let read: Value = serde_json::from_slice(&read).unwrap_or_default();
    read["email"].as_str().unwrap_or_default().to_string()
}

/// Waits for the browser to come back with a code, and gives the address it came with. Browsers also ask for an icon or
/// connect without a word.
pub(crate) async fn came_back(listener: TcpListener, state: &str, who: &str) -> Result<Url> {
    let (send, mut receive) = tokio::sync::mpsc::channel::<(String, TcpStream)>(8);
    let listen = async {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { continue };
            let send = send.clone();
            tokio::spawn(async move {
                let (mut seen, mut part) = (Vec::new(), [0u8; 2048]);
                while !seen.windows(4).any(|w| w == b"\r\n\r\n") && seen.len() < 32_000 {
                    match tokio::time::timeout(Duration::from_secs(20), stream.read(&mut part)).await {
                        Ok(Ok(count)) if count > 0 => seen.extend_from_slice(&part[..count]),
                        _ => return,
                    }
                }
                let _ = send.send((String::from_utf8_lossy(&seen).into_owned(), stream)).await;
            });
        }
    };
    let answer = async {
        while let Some((request, mut stream)) = receive.recv().await {
            let path = request.split(' ').nth(1).unwrap_or_default();
            let Ok(asked) = Url::parse(&format!("http://127.0.0.1{path}")) else { continue };
            let value = |name: &str| asked.query_pairs().find(|p| p.0 == name).map(|p| p.1.into_owned());
            // Another page on this computer could try its luck
            if value("state").as_deref() != Some(state) {
                say(&mut stream, "404 Not Found", "Nothing here", "").await;
                continue;
            }
            if value("code").is_some() {
                say(&mut stream, "200 OK", "Back to Entopia", "Close this tab. Entopia does the rest.").await;
                return Ok(asked);
            }
            say(&mut stream, "200 OK", &format!("{who} is not connected"), "Go back to Entopia to try again.").await;
            bail!("You said no on the page of {who}");
        }
        bail!("The sign-in was lost")
    };
    tokio::select! { came = answer => came, () = listen => unreachable!() }
}

async fn say(stream: &mut TcpStream, status: &str, title: &str, text: &str) {
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>{title}</title><body style=\"font:16px system-ui;margin:20vh auto;\
         max-width:24rem;padding:0 1rem\"><h1 style=\"font-size:1.5rem\">{title}</h1><p>{text}</p>"
    );
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close", page.len());
    let _ = stream.write_all(format!("{head}\r\n\r\n{page}").as_bytes()).await;
    let _ = stream.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_only_the_file_of_a_desktop_app() {
        let file = r#"{"installed":{"client_id":"made-up.apps","client_secret":"shh","redirect_uris":["http://localhost"]}}"#;
        assert_eq!(Client::from_file(file).unwrap(), Client { id: "made-up.apps".into(), secret: "shh".into() });
        let web = Client::from_file(r#"{"web":{"client_id":"x"}}"#).unwrap_err().to_string();
        assert!(web.contains("Desktop app"), "{web}");
        assert!(Client::from_file("hello").is_err());
    }

    #[test]
    fn reads_who_signed_in() {
        let note = format!("a.{}.c", URL_SAFE_NO_PAD.encode(r#"{"email":"tara@falconbooks.example"}"#));
        assert_eq!(email(&note), "tara@falconbooks.example");
        assert_eq!(email("nonsense"), "");
    }
}
