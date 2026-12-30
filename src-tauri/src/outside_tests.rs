use super::*;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

type Asked = Arc<Mutex<Vec<String>>>;

/// A made-up OpenAI and Google. Notes everything it was asked, with the key it came with.
async fn made_up(answer: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static) -> (Outside, Asked) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let home = format!("http://{}", listener.local_addr().unwrap());
    let (asked, answer) = (Asked::default(), Arc::new(answer));
    let notes = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let (notes, answer) = (notes.clone(), answer.clone());
            tokio::spawn(async move {
                let (mut seen, mut part) = (Vec::new(), [0u8; 4096]);
                let (head, body) = loop {
                    let count = stream.read(&mut part).await.unwrap_or(0);
                    seen.extend_from_slice(&part[..count]);
                    let text = String::from_utf8_lossy(&seen).into_owned();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let long = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length: ")?.parse().ok());
                        if body.len() >= long.unwrap_or(0) {
                            break (head.to_string(), body.to_string());
                        }
                    }
                    if count == 0 {
                        return;
                    }
                };
                let path = head.split(' ').nth(1).unwrap_or_default().to_string();
                let key = head.lines().find_map(|l| l.strip_prefix("authorization: Bearer ").or(l.strip_prefix("x-api-key: "))).unwrap_or_default();
                let all = format!("{path} {key} {body}");
                let (status, said) = answer(&path, &all);
                notes.lock().unwrap().push(all);
                let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", said.len());
                let _ = stream.write_all(format!("{head}{said}").as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    let places = Places {
        sign_in: format!("{home}/authorize"),
        token: format!("{home}/token"),
        revoke: format!("{home}/revoke"),
        issuer: "https://made.up".into(),
        openai: format!("{home}/openai"),
        claude: format!("{home}/claude"),
        gemini: format!("{home}/gemini"),
        grok: format!("{home}/grok"),
        deepseek: format!("{home}/deepseek"),
        kimi: format!("{home}/kimi"),
        door: 0,
    };
    (Outside { pause: Duration::ZERO, ..Outside::new(places) }, asked)
}

fn db() -> (tempfile::TempDir, Db) {
    let folder = tempfile::tempdir().unwrap();
    let db = Db::open(&folder.path().join("test.db"), &crate::lock::Key::for_tests()).unwrap();
    (folder, db)
}

/// What the app gives the AI on this computer too.
fn messages(text: &str) -> Value {
    json!([
        { "role": "system", "content": "Be short." },
        { "role": "user", "content": "Hi" },
        { "role": "assistant", "content": "Hello" },
        { "role": "user", "content": text }
    ])
}

async fn asked(outside: &Outside, db: &Db, mind: Mind, text: &str) -> (String, Result<()>) {
    let mut answer = String::new();
    let result = outside.write(db, mind, &messages(text), false, None, |t| answer.push_str(t)).await;
    (answer, result)
}

fn signed_in(db: &Db) {
    Account { client: "oaiapp_1".into(), email: "tara@falcon.example".into(), refresh: "refresh-0".into() }.save(db).unwrap();
}

const WORDS: &str = "event: x\ndata: {\"type\":\"response.created\"}\n\n\
    data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hel\"}\n\n\
    data: {\"type\":\"response.output_text.delta\",\"delta\":\"lo\"}\n\n\
    data: {\"type\":\"response.completed\"}\n\n";
const MODELS: &str = r#"{"models":[{"slug":"hidden","visibility":"hide"},{"slug":"big","visibility":"list"},{"slug":"small","visibility":"list"}]}"#;

/// OpenAI, with a new refresh token every time.
fn openai(path: &str, all: &str) -> (u16, String) {
    match path {
        "/token" => {
            let last: usize = all.split("refresh-").nth(1).and_then(|t| t[..1].parse().ok()).unwrap_or(0);
            (200, format!(r#"{{"access_token":"access-{0}","refresh_token":"refresh-{0}","expires_in":3600}}"#, last + 1))
        }
        "/openai/models" => (200, MODELS.into()),
        "/openai/responses" => (200, WORDS.into()),
        _ => (200, String::new()),
    }
}

#[tokio::test]
async fn asks_chatgpt_the_way_it_wants_to_be_asked() {
    let (outside, notes) = made_up(openai).await;
    let (_folder, db) = db();
    signed_in(&db);
    let (answer, result) = asked(&outside, &db, Mind::Chatgpt, "Plan a book fair").await;
    result.unwrap();
    assert_eq!(answer, "Hello");
    let last = notes.lock().unwrap().last().unwrap().clone();
    let body: Value = serde_json::from_str(last.strip_prefix("/openai/responses access-1 ").unwrap()).unwrap();
    let talk = messages("Plan a book fair").as_array().unwrap()[1..].to_vec();
    let wanted = json!({ "model": "big", "instructions": "Be short.", "input": talk, "store": false, "stream": true });
    assert_eq!(body, wanted);
    // Signed in for an hour, with the newest token kept for later
    asked(&outside, &db, Mind::Chatgpt, "And another").await.1.unwrap();
    assert_eq!(notes.lock().unwrap().iter().filter(|n| n.starts_with("/token")).count(), 1);
    assert_eq!(Account::of(&db).unwrap().refresh, "refresh-1");
}

#[tokio::test]
async fn renews_the_sign_in_once_and_then_says_so() {
    let (outside, notes) = made_up(|path, all| match path {
        "/openai/models" if all.contains("access-1") => (401, "{}".into()),
        _ => openai(path, all),
    })
    .await;
    let (_folder, db) = db();
    signed_in(&db);
    let (answer, result) = asked(&outside, &db, Mind::Chatgpt, "Hi").await;
    result.unwrap();
    assert_eq!(answer, "Hello");
    assert_eq!(notes.lock().unwrap().iter().filter(|n| n.starts_with("/token")).count(), 2);

    let (outside, _) = made_up(|_, _| (400, r#"{"error":"invalid_grant"}"#.into())).await;
    let error = asked(&outside, &db, Mind::Chatgpt, "Hi").await.1.unwrap_err();
    assert_eq!(error.to_string(), SIGNED_OUT);
    assert!(!is_connected(&db, Mind::Chatgpt));
}

#[tokio::test]
async fn keeps_the_sign_in_when_openai_is_down() {
    let (outside, _) = made_up(|_, _| (502, "nope".into())).await;
    let (_folder, db) = db();
    signed_in(&db);
    assert!(asked(&outside, &db, Mind::Chatgpt, "Hi").await.1.unwrap_err().to_string().contains(OFFLINE));
    assert!(is_connected(&db, Mind::Chatgpt));
}

#[tokio::test]
async fn says_plainly_why_chatgpt_will_not() {
    for (status, code, part) in [
        (403, "subscription_sharing_user_not_eligible", "other apps"),
        (429, "subscription_sharing_usage_limit_exceeded", "used up"),
        (503, "subscription_sharing_usage_unavailable", "busy"),
    ] {
        let (outside, _) = made_up(move |path, all| match path {
            "/openai/responses" => (status, format!(r#"{{"error":{{"code":"{code}","message":"internal words"}}}}"#)),
            _ => openai(path, all),
        })
        .await;
        let (_folder, db) = db();
        signed_in(&db);
        let error = asked(&outside, &db, Mind::Chatgpt, "Hi").await.1.unwrap_err().to_string();
        assert!(error.contains(part) && !error.contains("internal"), "{error}");
        assert!(is_connected(&db, Mind::Chatgpt));
    }
}

#[tokio::test]
async fn half_an_answer_is_not_a_whole_one() {
    let halves = [
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hel\"}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hel\"}\n\ndata: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"x\"}}}\n\n",
    ];
    for half in halves {
        let (outside, _) = made_up(move |path, all| if path == "/openai/responses" { (200, half.into()) } else { openai(path, all) }).await;
        let (_folder, db) = db();
        signed_in(&db);
        let (answer, result) = asked(&outside, &db, Mind::Chatgpt, "Hi").await;
        assert_eq!(answer, "Hel");
        assert!(result.unwrap_err().to_string().contains("stopped in the middle"));
    }
}

const CHUNKS: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"Na\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"maste\"}}]}\n\ndata: [DONE]\n\n";

/// The example of Anthropic's page about streaming.
const CLAUDE: &str = "event: message_start\ndata: {\"type\": \"message_start\", \"message\": {\"content\": []}}\n\n\
    event: ping\ndata: {\"type\": \"ping\"}\n\n\
    event: content_block_delta\ndata: {\"type\": \"content_block_delta\", \"index\": 0, \"delta\": {\"type\": \"thinking_delta\", \"thinking\": \"hm\"}}\n\n\
    event: content_block_delta\ndata: {\"type\": \"content_block_delta\", \"index\": 1, \"delta\": {\"type\": \"text_delta\", \"text\": \"Na\"}}\n\n\
    event: content_block_delta\ndata: {\"type\": \"content_block_delta\", \"index\": 1, \"delta\": {\"type\": \"text_delta\", \"text\": \"maste\"}}\n\n\
    event: message_stop\ndata: {\"type\": \"message_stop\"}\n\n";

#[tokio::test]
async fn takes_a_key_only_if_the_other_side_knows_it() {
    // How each of them really says it, seen on 30 December 2026
    for (mind, status, said) in [
        (Mind::Claude, 401, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#),
        (Mind::Gemini, 400, r#"[{"error":{"code":400,"message":"Please pass a valid API key","status":"INVALID_ARGUMENT"}}]"#),
        (Mind::Grok, 400, r#"{"code":"invalid-argument","error":"Incorrect API key provided. You can obtain an API key from https://console.x.ai."}"#),
        (Mind::Deepseek, 401, r#"{"error":{"message":"Authentication Fails","type":"authentication_error","param":null,"code":"authentication_error"}}"#),
        (Mind::Kimi, 401, r#"{"error":{"message":"Invalid Authentication","type":"invalid_authentication_error"}}"#),
    ] {
        let (outside, notes) = made_up(move |path, all| match path {
            _ if !all.contains("made-up-key") => (status, said.into()),
            _ if path.ends_with("/models") => (200, "{}".into()),
            "/claude/messages" => (200, CLAUDE.into()),
            _ => (200, CHUNKS.into()),
        })
        .await;
        let (_folder, db) = db();
        assert!(asked(&outside, &db, mind, "Hi").await.1.unwrap_err().to_string().contains("isn't connected"));
        for wrong in ["wrong", "two words", ""] {
            assert_eq!(outside.add_key(&db, mind, wrong).await.unwrap_err().to_string(), bad_key(mind).to_string());
        }
        assert!(!is_connected(&db, mind));
        outside.add_key(&db, mind, " made-up-key\n").await.unwrap();
        assert!(Mind::ALL.into_iter().filter(|m| is_connected(&db, *m)).eq([mind]));
        let (answer, result) = asked(&outside, &db, mind, "Plan a book fair").await;
        result.unwrap();
        assert_eq!(answer, "Namaste");
        let last = notes.lock().unwrap().last().unwrap().clone();
        let place = if mind == Mind::Claude { "messages" } else { "chat/completions" };
        let start = format!("/{}/{place} made-up-key ", mind.id());
        let body: Value = serde_json::from_str(last.strip_prefix(&start).unwrap()).unwrap();
        let all = messages("Plan a book fair");
        let wanted = match mind {
            Mind::Claude => json!({ "model": "claude-sonnet-5-6", "system": "Be short.", "messages": all.as_array().unwrap()[1..], "max_tokens": 16_000, "stream": true }),
            _ => json!({ "model": mind.models()[0], "messages": all, "stream": true }),
        };
        assert_eq!(body, wanted);
    }
}

#[tokio::test]
async fn says_when_an_account_has_no_credit() {
    for (mind, status, said) in [
        (Mind::Claude, 400, r#"{"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low"}}"#),
        (Mind::Deepseek, 402, r#"{"error":{"message":"Insufficient Balance"}}"#),
        (Mind::Kimi, 429, r#"{"error":{"type":"exceeded_current_quota_error","message":"Account balance is insufficient"}}"#),
        (Mind::Grok, 403, r#"{"code":"x","error":"Your team doesn't have any credits yet. You can purchase credits"}"#),
    ] {
        let (outside, _) = made_up(move |_, _| (status, said.into())).await;
        let (_folder, db) = db();
        db.save_setting(&mind.setting(), "made-up-key").unwrap();
        let error = asked(&outside, &db, mind, "Hi").await.1.unwrap_err().to_string();
        assert!(error.contains("no credit") && error.contains(mind.name()), "{error}");
    }
}

#[tokio::test]
async fn goes_on_with_the_other_gemini_when_one_is_used_up() {
    let first = Mind::Gemini.models()[0];
    let (outside, _) = made_up(move |_, all| if all.contains(first) { (429, "{}".into()) } else { (200, CHUNKS.into()) }).await;
    let (_folder, db) = db();
    db.save_setting("gemini key", "made-up-key").unwrap();
    assert_eq!(asked(&outside, &db, Mind::Gemini, "Hi").await.0, "Namaste");
    let (outside, _) = made_up(|_, _| (429, "{}".into())).await;
    assert!(asked(&outside, &db, Mind::Gemini, "Hi").await.1.unwrap_err().to_string().contains("used up"));
}

#[test]
fn gives_only_the_part_that_was_asked_for() {
    let json = json!({ "type": "object" });
    assert_eq!(shaped("Sure!\n```json\n{\"steps\": [\"a\"]}\n```", &json), r#"{"steps": ["a"]}"#);
    assert_eq!(shaped("nothing", &json), "nothing");
    assert_eq!(shaped("```\nclick 3\n```\n", &json!("root ::= x")), "click 3");
    let short = Ask::new(&messages("Go on"), true, Some(&json!("root ::= \"done\"")));
    assert!(short.rules.starts_with("Be short.\n\n") && short.rules.ends_with("root ::= \"done\""));
    assert_eq!(short.body(Mind::Claude, "x")["output_config"]["effort"], "low");
}

/// The whole app with a made-up Gemini in it.
async fn app(answer: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static) -> (tempfile::TempDir, Arc<Core>, Asked) {
    let folder = tempfile::tempdir().unwrap();
    let (outside, notes) = made_up(answer).await;
    let mut core = Core::new(crate::paths::Paths::without_models(folder.path().into())).unwrap();
    Arc::get_mut(&mut core).unwrap().outside = outside;
    (folder, core, notes)
}

#[tokio::test]
async fn the_picked_one_does_all_the_writing() {
    let (folder, core, notes) = app(|_, _| (200, CHUNKS.into())).await;
    assert!(!core.can_write() && !core.is_awake());
    assert!(pick(&core, Some(Mind::Gemini), false).await.unwrap_err().to_string().contains("isn't connected"));
    core.db.save_setting("gemini key", "made-up-key").unwrap();
    pick(&core, Some(Mind::Gemini), false).await.unwrap();
    // The search still has to come to this computer
    assert!(core.can_write() && core.is_awake() && !core.is_asleep() && !core.is_ready());
    core.wake().await.unwrap();
    crate::errand::read_ahead(&core).await.unwrap();
    assert!(notes.lock().unwrap().is_empty(), "it asked for nothing");

    let prepared = crate::chat::prepare(&core, &[], "Write a short poem about rivers", "Wednesday, 30 December 2026").await.unwrap();
    let mut answer = String::new();
    crate::chat::reply(&core, &prepared, |text| answer.push_str(text)).await.unwrap();
    assert_eq!(answer, "Namaste");
    let last = notes.lock().unwrap().last().unwrap().clone();
    assert!(last.contains("You are Gemini, inside an app called Entopia") && !last.contains("You run on their own computer"), "{last}");

    // It is still the one after a restart, and no longer when it is disconnected
    drop(core);
    let core = Core::new(crate::paths::Paths::without_models(folder.path().into())).unwrap();
    assert_eq!(view(&core).brain, Some(Mind::Gemini));
    disconnect(&core, Mind::Gemini).await.unwrap();
    assert_eq!(view(&core), View { connected: vec![], brain: None, email: String::new(), google: false });
}

#[tokio::test]
async fn nothing_from_google_goes_to_a_bigger_ai() {
    let (_folder, core, _) = app(|_, _| (200, CHUNKS.into())).await;
    core.db.save_setting("grok key", "made-up-key").unwrap();
    core.db.save_setting("google", r#"{"email":"tara@falcon.example","refresh":"made-up","has":{"mail":true,"calendar":true,"files":true}}"#).unwrap();
    assert!(view(&core).google, "the made-up account has to look like a real one");
    assert!(pick(&core, Some(Mind::Grok), false).await.unwrap_err().to_string().contains("Disconnect Google first"));
    assert_eq!(core.brain(), None);
    pick(&core, Some(Mind::Grok), true).await.unwrap();
    assert!(!view(&core).google && core.brain() == Some(Mind::Grok));
    let open = |_: &str| -> Result<()> { panic!("it must not open Google's page") };
    let wanted = crate::connect::Wanted { mail: true, calendar: true, files: true };
    assert!(crate::connect::connect_google(&core, wanted, open).await.unwrap_err().to_string().contains("Grok"));

    // What the AI on this computer wrote can have mails in it
    let turn = |answer: &str, writer: &str| crate::chat::Turn { question: "Hi".into(), answer: answer.into(), writer: writer.into(), ..Default::default() };
    let all = || vec![turn("Meera wrote you a mail", ""), turn("Hello", "grok")];
    assert_eq!(crate::chat::may_go_along(&core, all()).len(), 1);
    pick(&core, None, false).await.unwrap();
    assert_eq!(crate::chat::may_go_along(&core, all()).len(), 2);
}

/// Plays the browser. Goes to the address the page would send it back to, with what is given.
fn browser(page: &str, with: &[(&str, &str)]) {
    let page = Url::parse(page).unwrap();
    let value = |name: &str| page.query_pairs().find(|p| p.0 == name).map(|p| p.1.into_owned()).unwrap_or_default();
    let state = value("state");
    let mut all = vec![("state", state.as_str())];
    all.extend_from_slice(with);
    let back = Url::parse_with_params(&value("redirect_uri"), all).unwrap();
    tokio::spawn(async move { reqwest::get(back).await.unwrap().text().await.unwrap() });
}

fn note(client: &str, nonce: &str) -> String {
    let note = json!({ "iss": "https://made.up", "aud": client, "nonce": nonce, "exp": 4_000_000_000i64, "email": "tara@falcon.example" });
    format!("a.{}.c", URL_SAFE_NO_PAD.encode(note.to_string()))
}

#[tokio::test]
async fn signs_in_twice_as_the_same_app() {
    let nonce = Arc::new(Mutex::new(String::new()));
    let known = nonce.clone();
    let (outside, notes) = made_up(move |path, _| {
        assert_eq!(path, "/token");
        let note = note("oaiapp_7", &known.lock().unwrap());
        (200, json!({ "access_token": "a", "refresh_token": "r", "id_token": note, "scope": SCOPES }).to_string())
    })
    .await;
    let (_folder, db) = db();
    let pages = Arc::new(Mutex::new(Vec::new()));
    for with in [&[("code", "c1"), ("client_id", "oaiapp_7")][..], &[("code", "c2")][..]] {
        let (nonce, seen) = (nonce.clone(), pages.clone());
        let open = move |page: &str| {
            let read = Url::parse(page)?;
            *nonce.lock().unwrap() = read.query_pairs().find(|p| p.0 == "nonce").unwrap().1.into_owned();
            seen.lock().unwrap().push(read);
            browser(page, with);
            Ok(())
        };
        outside.sign_in(&db, open).await.unwrap();
    }
    assert_eq!(Account::of(&db).unwrap().email, "tara@falcon.example");
    let value = |at: usize, name: &str| {
        let pages = pages.lock().unwrap();
        pages[at].query_pairs().find(|p| p.0 == name).map(|p| p.1.into_owned()).unwrap_or_default()
    };
    assert_eq!((value(0, "client_id").as_str(), value(0, "agent_name_hint").as_str()), ("dynamic_agent_client", "Entopia"));
    assert_eq!((value(1, "client_id").as_str(), value(1, "agent_name_hint").as_str()), ("oaiapp_7", ""));
    assert_eq!(value(0, "ext_agent_host_id"), value(1, "ext_agent_host_id"));
    assert!(value(0, "redirect_uri").ends_with("/auth/callback"));
    assert_eq!(value(0, "ext_agent_host_id").len(), "urn:uuid:".len() + 36);
    assert!(notes.lock().unwrap()[0].contains("client_id=oaiapp_7") && notes.lock().unwrap()[0].contains("code=c1"));
}

#[tokio::test]
async fn believes_no_sign_in_that_is_not_for_it() {
    // A note from another attempt
    let (outside, _) = made_up(|_, _| {
        let note = note("oaiapp_7", "old");
        (200, json!({ "access_token": "a", "refresh_token": "r", "id_token": note, "scope": SCOPES }).to_string())
    })
    .await;
    let (_folder, db) = db();
    let open = |page: &str| {
        browser(page, &[("code", "c"), ("client_id", "oaiapp_7")]);
        Ok(())
    };
    assert!(outside.sign_in(&db, open).await.is_err());
    // The user said no
    let open = |page: &str| {
        browser(page, &[("error", "access_denied")]);
        Ok(())
    };
    assert!(outside.sign_in(&db, open).await.unwrap_err().to_string().contains("said no"));
    assert!(!is_connected(&db, Mind::Chatgpt));
}

#[tokio::test]
async fn signs_out_there_too() {
    let (outside, notes) = made_up(openai).await;
    let (_folder, db) = db();
    signed_in(&db);
    outside.sign_out(&db).await.unwrap();
    assert!(!is_connected(&db, Mind::Chatgpt));
    assert!(notes.lock().unwrap()[0].starts_with("/revoke  token=refresh-0"));
}
