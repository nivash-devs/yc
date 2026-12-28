//! Asking for files by their kind and age, over a real folder and without the AI models.
use entopia_lib::chat::{self, Turn};
use entopia_lib::core::Core;
use entopia_lib::paths::Paths;
use std::path::Path;
use std::time::{Duration, SystemTime};

const TODAY: &str = "Friday, 25 December 2026";

#[tokio::test]
async fn the_newest_file_is_found() {
    let base = std::env::temp_dir().join(format!("entopia-found-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let files = base.join("files");
    std::fs::create_dir_all(files.join("Kaveri")).unwrap();
    let testdata = Path::new(env!("CARGO_MANIFEST_DIR")).join("../testdata/files");
    let any = std::fs::read_dir(&testdata).unwrap().flatten().map(|e| e.path());
    let pdf = any.into_iter().find(|p| p.extension().is_some_and(|e| e == "pdf")).unwrap();
    let put = |name: &str, days: u64| {
        let place = files.join(name);
        if name.ends_with("pdf") {
            std::fs::copy(&pdf, &place).unwrap();
        } else {
            std::fs::write(&place, format!("What {name} says")).unwrap();
        }
        let time = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
        std::fs::File::options().write(true).open(&place).unwrap().set_modified(time).unwrap();
    };
    put("Kaveri/Invoice 12.pdf", 9);
    put("Lease.pdf", 3);
    put("Ticket.pdf", 1);
    put("todo.txt", 0);

    let core = Core::new(Paths::without_models(base.join("data"))).unwrap();
    core.db.add_folder(&files).unwrap();
    core.index_once(&|| {}).await.unwrap();

    let ask = async |message: &str| {
        let prepared = chat::prepare(&core, &[] as &[Turn], message, TODAY).await.unwrap();
        assert!(prepared.is_ready(), "{message}");
        let mut answer = String::new();
        chat::reply(&core, &prepared, |text| answer.push_str(text)).await.unwrap();
        (answer, prepared.sources.iter().map(|s| (s.name.clone(), s.shown)).collect::<Vec<_>>())
    };
    let pdf = |name: &str| (name.to_string(), true);

    let (answer, found) = ask("find my latest pdf").await;
    assert_eq!((answer.as_str(), found), ("Your newest PDF is Ticket.pdf, from yesterday", vec![pdf("Ticket.pdf")]));
    assert_eq!(ask("bro show me my last 2 pdfs").await.1, [pdf("Ticket.pdf"), pdf("Lease.pdf")]);
    assert_eq!(ask("find the kaveri pdf").await.1, [pdf("Invoice 12.pdf")]);
    assert_eq!(ask("latest pdf in kaveri").await.1, [pdf("Invoice 12.pdf")]);
    // A text has no picture of its page, so it gets a button
    let (answer, found) = ask("show me my newest file").await;
    assert_eq!((answer.as_str(), found), ("Your newest file is todo.txt, from today [1]", vec![("todo.txt".to_string(), false)]));
    assert_eq!(ask("find my latest spreadsheet").await, ("There is no spreadsheet in the folders you added.".to_string(), vec![]));
    // A name that no file has goes to the search
    assert!(!chat::prepare(&core, &[], "find the zebra pdf", TODAY).await.unwrap().is_ready());
    let _ = std::fs::remove_dir_all(&base);
}
