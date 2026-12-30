//! How long a page of the app waits for its numbers while files are being read.
use entopia_lib::core::Core;
use entopia_lib::extract::Section;
use entopia_lib::messages::{Message, Talk};
use entopia_lib::paths::Paths;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn fill(core: &Core, files: std::ops::Range<usize>, parts: usize) {
    let words = ["ledger", "invoice", "kaveri", "falcon", "rent", "tax", "monsoon", "salary", "audit", "receipt"];
    for file in files {
        let text = |part: usize| (0..120).map(|w| words[(file * 7 + part * 3 + w * w) % 10]).collect::<Vec<_>>().join(" ");
        let part = |part| Section { page: Some(part as u32), label: format!("Page {part}"), text: text(part) };
        let path = format!("C:\\Users\\Tara\\Documents\\{}\\{file}.pdf", file % 50);
        let content = Ok((0..parts).map(part).collect());
        core.db.save_file(&path, &format!("{file}.pdf"), file as i64, 1000, &content).unwrap();
    }
}

#[test]
#[ignore = "makes a big index and prints how long clicks wait"]
fn clicks_are_quick_while_files_are_read() {
    let base = tempfile::tempdir().unwrap();
    let core = Arc::new(Core::new(Paths::without_models(base.path().join("data"))).unwrap());
    core.db.add_folder(std::path::Path::new("C:\\Users\\Tara\\Documents")).unwrap();
    let start = Instant::now();
    fill(&core, 0..5000, 6);
    let now = 1_766_700_000_000;
    for chat in 0..150 {
        let talk = Talk { title: format!("Friend {chat}"), app: "WhatsApp".into(), direct: true, ..Default::default() };
        let said = |i: i64| Message { id: format!("{i}"), time: now + i * 61_000, sender: "Riya".into(), text: format!("number {i}"), ..Default::default() };
        core.db.keep(&talk, &(0..200).map(said).collect::<Vec<_>>()).unwrap();
    }
    println!("FILLED {:.1?}", start.elapsed());
    let stop = Arc::new(AtomicBool::new(false));
    let (writer, ends) = (core.clone(), stop.clone());
    let work = std::thread::spawn(move || {
        for turn in 0.. {
            if ends.load(Ordering::SeqCst) {
                break;
            }
            fill(&writer, 5000 + turn * 5..5005 + turn * 5, 60);
            let rows = writer.db.waiting(256).unwrap();
            writer.db.save_embeddings(rows.into_iter().take(32).map(|(c, f, _)| (c, f, vec![0.5; 1024])).collect()).unwrap();
        }
    });
    let pages: [(&str, &dyn Fn(&Core)); 4] = [
        ("numbers", &|c| drop(c.figures().unwrap())),
        ("chats", &|c| drop(c.db.known_chats().unwrap())),
        ("old questions", &|c| drop(c.db.chats().unwrap())),
        ("a setting", &|c| drop(c.db.setting("name").unwrap())),
    ];
    for (name, page) in pages {
        let mut took: Vec<Duration> = Vec::new();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            let click = Instant::now();
            page(&core);
            took.push(click.elapsed());
            std::thread::sleep(Duration::from_millis(30));
        }
        took.sort();
        println!("{name}: middle {:.1?}, 9 of 10 under {:.1?}, longest {:.1?}", took[took.len() / 2], took[took.len() * 9 / 10], took[took.len() - 1]);
    }
    stop.store(true, Ordering::SeqCst);
    work.join().unwrap();
}
