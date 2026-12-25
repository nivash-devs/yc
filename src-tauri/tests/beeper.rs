//! Reads chats from a pretend Beeper. Needs no AI models and no real account.
use local_search_lib::beeper;
use local_search_lib::core::Core;
use local_search_lib::paths::Paths;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

const CHAT: &str = "!whatsapp_1:local/odd id";

#[derive(Default)]
struct Pretend {
    /// Newest last
    messages: Vec<Value>,
    activity: String,
    requests: Vec<String>,
}

fn message(id: usize, sender: &str, text: &str) -> Value {
    // Two days old, so it always counts as recent
    let day = (chrono::Utc::now() - chrono::Duration::days(2)).format("%Y-%m-%d");
    json!({
        "id": id.to_string(), "timestamp": format!("{day}T10:{id:02}:00.000Z"),
        "senderName": sender, "isSender": sender == "Nobody", "text": text, "type": "TEXT"
    })
}

fn answer(state: &Pretend, target: &str) -> Value {
    if target.starts_with("/v1/chats?") {
        return json!({ "hasMore": false, "items": [{
            "id": CHAT, "title": "Raghunath K", "network": "WhatsApp", "lastActivity": state.activity,
            "participants": { "items": [{ "id": "1", "isSelf": true, "imgURL": "mxc://x/me" }, { "id": "2", "imgURL": "mxc://x/face" }] },
            "type": "single"
        }]});
    }
    assert!(target.starts_with("/v1/chats/!whatsapp_1:local%2Fodd%20id/messages"), "{target}");
    let end = target.split_once("cursor=").map_or(state.messages.len(), |(_, c)| c.split('&').next().unwrap().parse().unwrap());
    let start = end.saturating_sub(2);
    json!({ "hasMore": start > 0, "items": state.messages[start..end], "oldestCursor": start.to_string(), "newestCursor": "x" })
}

fn photo() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(900, 600, image::Rgb([200, 60, 40])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn serve(state: Arc<Mutex<Pretend>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let lines: Vec<String> =
                BufReader::new(&stream).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
            let allowed = lines.iter().any(|l| l.eq_ignore_ascii_case("authorization: bearer good"));
            let target = lines[0].split(' ').nth(1).unwrap().to_string();
            let mut state = state.lock().unwrap();
            state.requests.push(lines[0].clone());
            let (status, body) = match allowed {
                false => ("401 Unauthorized", b"{}".to_vec()),
                true if target == "/v1/assets/serve?url=mxc%3A%2F%2Fx%2Fphoto" => ("200 OK", photo()),
                true => ("200 OK", answer(&state, &target).to_string().into_bytes()),
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        }
    });
    address
}

#[tokio::test]
async fn chats_are_read_updated_and_forgotten() {
    let state = Arc::new(Mutex::new(Pretend {
        messages: vec![
            message(1, "Raghunath K", "The godown keys are with Pooja"),
            message(2, "Nobody", "Ok, I will <b>collect</b> them"),
            message(3, "Raghunath K", "Come after 4 pm"),
            message(4, "Raghunath K", "Bring the zebra ledger"),
            message(5, "Nobody", "Sure"),
        ],
        activity: "one".into(),
        ..Default::default()
    }));
    // This test is the only one in its program, so nothing else reads the environment meanwhile
    unsafe { std::env::set_var("LOCAL_SEARCH_BEEPER", serve(state.clone())) };
    let root = std::env::temp_dir().join(format!("local-search-beeper-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let files = root.join("files");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("note.txt"), "A note about the walrus budget").unwrap();
    let core = Core::new(Paths::without_models(root.join("data"))).unwrap();
    core.db.add_folder(&files).unwrap();
    let requests = || std::mem::take(&mut state.lock().unwrap().requests).len();

    let refused = beeper::read_new(&core, "bad", || true, &|| {}).await.unwrap_err();
    assert!(refused.to_string().contains("did not accept"), "{refused}");
    requests();

    // Every page of the chat is read, two messages at a time
    beeper::read_new(&core, "good", || true, &|| {}).await.unwrap();
    assert_eq!(requests(), 4);
    let found = core.db.by_words("\"godown\"", 5).unwrap();
    let hit = core.db.hit(found[0]).unwrap().unwrap();
    assert_eq!(hit.name, "Raghunath K on WhatsApp");
    assert_eq!(
        hit.text,
        "Raghunath K: The godown keys are with Pooja\nMe: Ok, I will collect them\n\
         Raghunath K: Come after 4 pm\nRaghunath K: Bring the zebra ledger\nMe: Sure"
    );

    // Reading the folders must not take chats for deleted files, and they are not counted as files
    core.index_once(&|| {}).await.unwrap();
    assert_eq!(core.db.by_words("\"godown\"", 5).unwrap(), found);
    assert_eq!(core.db.counts().unwrap().files, 1);

    // Nothing new means only the list is asked for
    beeper::read_new(&core, "good", || true, &|| {}).await.unwrap();
    assert_eq!(requests(), 1);

    // One new message and one deleted, without reading the whole chat again
    {
        let mut state = state.lock().unwrap();
        state.activity = "two".into();
        state.messages[3]["isDeleted"] = json!(true);
        let mut newest = message(6, "Raghunath K", "The meeting moved to Friday");
        newest["attachments"] = json!([{ "type": "img", "id": "mxc://x/photo", "srcURL": "https://example.com/seen.png" }]);
        newest["links"] = json!([{ "title": "A site", "url": "https://example.com", "img": "https://example.com/x.png" }]);
        state.messages.push(newest);
    }
    beeper::read_new(&core, "good", || true, &|| {}).await.unwrap();
    assert!(requests() <= 4);
    let newest = beeper::newest(&core.db, "draft a reply to raghunath").unwrap();
    let text = core.db.hit(newest[0]).unwrap().unwrap().text;
    assert!(text.ends_with("Raghunath K: The meeting moved to Friday (photo)") && !text.contains("zebra"), "{text}");
    let asked = beeper::unanswered(&core.db, "draft a reply to raghunath").unwrap();
    assert_eq!(asked.as_deref(), Some("Raghunath K: The meeting moved to Friday (photo)"));
    let mut recent = core.db.recent_chats(Some("WhatsApp"), 5).unwrap();
    // Pictures come from Beeper only, nothing is asked of a website
    beeper::find_pictures(&core, "good", &mut recent).await.unwrap();
    let last = recent[0].lines.last().unwrap();
    assert!(last.text.contains("The meeting moved to Friday") && recent[0].is_waiting(), "{recent:?}");
    assert_eq!((last.pictures.as_slice(), recent[0].face.as_deref()), (&["mxc://x/photo".to_string()][..], Some("mxc://x/face")));
    let small = beeper::fetch_picture(&core, "good", &last.pictures[0], 300).await.unwrap();
    let small = image::load_from_memory(&small).unwrap();
    assert_eq!((small.width(), small.height()), (300, 200));
    assert!(core.db.recent_chats(Some("Signal"), 5).unwrap().is_empty());
    let people = core.db.waiting_chats(5).unwrap();
    assert_eq!((people.len(), people[0].title.as_str(), people[0].network.as_str()), (1, "Raghunath K", "WhatsApp"));
    assert_eq!(people[0].lines, ["Raghunath K: The meeting moved to Friday (photo)"]);
    let waiting = beeper::waiting(&core.db, "any new messages?").unwrap().unwrap();
    assert!(waiting.contains("Raghunath K: The meeting moved to Friday (photo)"), "{waiting}");
    assert!(beeper::waiting(&core.db, "when does the lease end").unwrap().is_none());
    assert!(beeper::newest(&core.db, "when does the lease end").unwrap().is_empty());
    assert_eq!(beeper::newest(&core.db, "any new messages?").unwrap(), newest);

    // An update of the app rebuilds the index, and the chats come back without Beeper
    let index = root.join("data").join("index.db");
    rusqlite::Connection::open(&index).unwrap().execute_batch("PRAGMA user_version = 1").unwrap();
    drop(core);
    let core = Core::new(Paths::without_models(root.join("data"))).unwrap();
    assert_eq!(beeper::newest(&core.db, "draft a reply to raghunath").unwrap().len(), newest.len());
    assert_eq!(core.db.waiting_chats(5).unwrap().len(), 1);

    // Removing the folder leaves the chats, disconnecting leaves nothing of them
    core.db.remove_folder(&files.to_string_lossy()).unwrap();
    assert!(core.db.by_words("\"walrus\"", 5).unwrap().is_empty());
    assert_eq!(core.db.by_words("\"godown\"", 5).unwrap().len(), 1);
    beeper::disconnect(&core).await.unwrap();
    assert!(core.db.by_words("\"godown\"", 5).unwrap().is_empty());
    assert!(core.db.networks().unwrap().is_empty());
    drop(core);
    std::fs::remove_dir_all(&root).unwrap();
}

/// The promise to the user is that the app never sends anything.
#[test]
fn nothing_but_reading_is_possible() {
    let code = include_str!("../src/beeper.rs");
    for way in [".post(", ".put(", ".patch(", ".delete(", ".request("] {
        assert!(!code.contains(way), "{way}");
    }
}
