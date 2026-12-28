//! Follows files through being added, changed and removed. Needs no AI models.
use entopia_lib::db::Db;
use entopia_lib::extract::Section;
use entopia_lib::lock::Key;

fn section(text: &str) -> Section {
    Section { page: Some(1), label: "Page 1".into(), text: text.into() }
}

#[test]
fn files_can_be_added_changed_and_removed() {
    let folder = std::env::temp_dir().join(format!("entopia-index-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let path = folder.join("index.db");
    let db = Db::open(&path, &Key::for_tests()).unwrap();

    db.save_file("/a/rent_deed.pdf", "rent_deed.pdf", 1, 10, &Ok(vec![section("monthly salaries"), section("other")])).unwrap();
    db.save_file("/a/bad.pdf", "bad.pdf", 1, 10, &Err("damaged".into())).unwrap();
    // Finds other forms of a word, and words in the file name
    assert_eq!(db.by_words("\"salary\"", 5).unwrap().len(), 1);
    assert_eq!(db.by_words("\"deed\"", 5).unwrap().len(), 2);

    let waiting = db.waiting(10).unwrap();
    assert_eq!(waiting.len(), 2);
    let rows = vec![(waiting[0].0, waiting[0].1, vec![1.0, 0.0]), (waiting[1].0, waiting[1].1, vec![0.0, 1.0])];
    db.save_embeddings(rows).unwrap();
    assert_eq!(db.by_meaning(&[0.9, 0.1], 5, 0.3), vec![waiting[0].0]);

    // Everything survives a restart
    drop(db);
    let db = Db::open(&path, &Key::for_tests()).unwrap();
    assert_eq!(db.by_meaning(&[0.9, 0.1], 5, 0.3), vec![waiting[0].0]);
    let counts = db.counts().unwrap();
    assert_eq!((counts.files, counts.problems, counts.chunks, counts.embedded), (1, 1, 2, 2));

    // A changed file replaces its old text everywhere
    db.save_file("/a/rent_deed.pdf", "rent_deed.pdf", 2, 11, &Ok(vec![section("new words")])).unwrap();
    assert!(db.by_words("\"salary\"", 5).unwrap().is_empty());
    assert!(db.by_meaning(&[0.9, 0.1], 5, 0.3).is_empty());
    // An embedding that finishes after its file changed is dropped
    db.save_embeddings(vec![(waiting[0].0, waiting[0].1, vec![1.0, 0.0])]).unwrap();
    assert!(db.by_meaning(&[0.9, 0.1], 5, 0.3).is_empty());

    let id = db.stamps().unwrap()["/a/rent_deed.pdf"].id;
    db.remove_file(id).unwrap();
    assert!(db.by_words("\"new\"", 5).unwrap().is_empty());
    assert_eq!(db.counts().unwrap().chunks, 0);
    drop(db);
    std::fs::remove_dir_all(&folder).unwrap();
}
