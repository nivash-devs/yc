//! Runs the real indexer over a real folder, without the AI models.
use local_search_lib::core::Core;
use local_search_lib::db::CRASHED;
use local_search_lib::paths::Paths;
use std::path::Path;

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[tokio::test]
async fn index_follows_the_folders() {
    let base = std::env::temp_dir().join(format!("local-search-folders-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (one, two) = (base.join("one"), base.join("two"));
    write(&one.join("a.txt"), "the apple contract");
    write(&one.join("deep/b.md"), "the banana contract");
    write(&one.join("empty.txt"), "");
    write(&one.join("node_modules/c.txt"), "should be ignored");
    write(&one.join(".hidden/d.txt"), "should be ignored");
    write(&two.join("e.txt"), "the cherry contract");

    // Only reads, since this pretend app has no models next to it
    let core = Core::new(Paths::without_models(base.join("data"))).unwrap();
    core.db.add_folder(&one).unwrap();
    core.db.add_folder(&two).unwrap();
    let count = |word: &str| core.db.by_words(&format!("\"{word}\""), 50).unwrap().len();

    core.index_once(&|| {}).await.unwrap();
    let counts = core.db.counts().unwrap();
    assert_eq!((counts.files, counts.problems, count("contract"), count("ignored")), (3, 1, 3, 0));

    // A changed file is read again and keeps its id
    let key = one.join("a.txt").to_string_lossy().into_owned();
    let id = core.db.stamps().unwrap()[&key].id;
    write(&one.join("a.txt"), "now about avocado instead");
    std::fs::remove_file(one.join("deep/b.md")).unwrap();
    core.index_once(&|| {}).await.unwrap();
    assert_eq!((count("apple"), count("avocado"), count("banana")), (0, 1, 0));
    assert_eq!(core.db.stamps().unwrap()[&key].id, id);

    // An unplugged drive does not wipe what was learned from it
    std::fs::rename(&two, base.join("away")).unwrap();
    core.index_once(&|| {}).await.unwrap();
    assert_eq!(count("cherry"), 1);
    std::fs::rename(base.join("away"), &two).unwrap();

    // A removed folder is gone at once
    core.db.remove_folder(&two.to_string_lossy()).unwrap();
    assert_eq!(count("cherry"), 0);

    // A file that never finished reading twice is left alone until it changes
    let bad = one.join("bad.txt");
    write(&bad, "the poison contract");
    let modified = bad.metadata().unwrap().modified().unwrap();
    let modified = modified.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let bad_key = bad.to_string_lossy().into_owned();
    core.db.begin_reading(&bad_key, modified).unwrap();
    core.db.begin_reading("another file", 1).unwrap();
    core.db.end_reading("another file").unwrap();
    core.db.begin_reading(&bad_key, modified).unwrap();
    core.index_once(&|| {}).await.unwrap();
    assert_eq!(count("poison"), 0);
    assert!(core.db.problems().unwrap().iter().any(|p| p.name == "bad.txt" && p.error == CRASHED));
    core.rescan();
    core.index_once(&|| {}).await.unwrap();
    assert_eq!(count("poison"), 0);
    write(&bad, "the poison contract, now fixed");
    core.index_once(&|| {}).await.unwrap();
    assert_eq!(count("poison"), 1);

    drop(core);
    std::fs::remove_dir_all(&base).unwrap();
}
