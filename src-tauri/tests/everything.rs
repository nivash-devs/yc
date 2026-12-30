//! Reads a made-up computer without being told where the files are.
use entopia_lib::core::Core;
use entopia_lib::everywhere;
use entopia_lib::paths::Paths;
use std::path::Path;
use std::time::Instant;

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[tokio::test]
async fn it_reads_everything_without_being_told() {
    let base = tempfile::tempdir().unwrap();
    let home = base.path().join("Tara");
    for (file, text) in [
        ("Documents/lease.txt", "the apple contract"),
        ("Documents/Private/diary.txt", "the secret contract"),
        ("Documents/passwords.txt", "the poison contract"),
        ("Falcon/plan.md", "the banana contract"),
        ("AppData/cache.txt", "the poison contract"),
        ("Documents/shop/package.json", "{}"),
        ("Documents/shop/dist/a.txt", "the poison contract"),
        ("Downloads/Game/play.exe", "x"),
        ("Downloads/Game/one.dll", "x"),
        ("Downloads/Game/two.dll", "x"),
        ("Downloads/Game/readme.txt", "the poison contract"),
        ("Downloads/setup.exe", "x"),
        ("Downloads/bill.txt", "the cherry contract"),
    ] {
        write(&home.join(file), text);
    }
    // Only this test runs in this program
    unsafe { std::env::set_var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, &home) };
    let core = Core::new(Paths::without_models(base.path().join("data"))).unwrap();
    let count = |word: &str| core.db.by_words(&format!("\"{word}\""), 50).unwrap().len();

    core.index_once(&|| {}).await.unwrap();
    assert_eq!(core.db.counts().unwrap().files, 0, "it waits for the user to press Start");

    // A folder that was picked before becomes part of everything
    core.db.add_folder(&home.join("Documents").join("Private")).unwrap();
    everywhere::turn_on(&core.db).unwrap();
    assert!(!core.db.folders().unwrap().contains(&home.join("Documents").join("Private")));
    // Another drive of the computer that runs this has nothing to do with Tara
    for folder in core.db.folders().unwrap().into_iter().filter(|f| !f.starts_with(&home)) {
        everywhere::leave_out(&core.db, folder).unwrap();
    }
    core.index_once(&|| {}).await.unwrap();
    let found = ["apple", "secret", "banana", "cherry", "poison"].map(count);
    assert_eq!(found, [1, 1, 1, 1, 0]);

    // What is left out is forgotten, and comes back only when asked
    let private = home.join("Documents").join("Private");
    everywhere::leave_out(&core.db, private.clone()).unwrap();
    core.index_once(&|| {}).await.unwrap();
    assert_eq!(count("secret"), 0);
    everywhere::take_back(&core.db, &private).unwrap();
    core.index_once(&|| {}).await.unwrap();
    assert_eq!(count("secret"), 1);

    // New folders are found by themselves
    write(&home.join("Kaveri/offer.txt"), "the mango contract");
    core.index_once(&|| {}).await.unwrap();
    assert_eq!(count("mango"), 1);
}

#[test]
#[ignore = "makes 60,000 files to see how long a look at them takes"]
fn a_full_computer_is_looked_through_quickly() {
    let base = tempfile::tempdir().unwrap();
    let home = base.path().join("Tara");
    for folder in 0..600 {
        let place = home.join(format!("Documents/{}/{folder}", folder % 20));
        std::fs::create_dir_all(&place).unwrap();
        for file in 0..100 {
            std::fs::write(place.join(format!("{file}.{}", if file < 5 { "txt" } else { "bin" })), "x").unwrap();
        }
    }
    unsafe { std::env::set_var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, &home) };
    let core = Core::new(Paths::without_models(base.path().join("data"))).unwrap();
    everywhere::turn_on(&core.db).unwrap();
    let work = tokio::runtime::Runtime::new().unwrap();
    for _ in 0..3 {
        let start = Instant::now();
        work.block_on(core.index_once(&|| {})).unwrap();
        println!("LOOK {:?} for {} files", start.elapsed(), core.db.counts().unwrap().files);
    }
}
