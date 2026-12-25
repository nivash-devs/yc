//! Asking to see pictures, over a real folder and without the AI models.
use image::{Rgb, RgbImage, Rgba, RgbaImage};
use local_search_lib::chat::{self, Turn};
use local_search_lib::core::Core;
use local_search_lib::extract::page_picture;
use local_search_lib::paths::Paths;
use std::path::Path;

const TODAY: &str = "Friday, 25 December 2026";

#[tokio::test]
async fn pictures_are_found_and_shown() {
    let base = std::env::temp_dir().join(format!("local-search-pictures-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let files = base.join("files");
    std::fs::create_dir_all(files.join("Goa trip")).unwrap();
    // Photos have no text in them, so nothing but their name and folder tells what they are
    for name in ["Goa trip/IMG_20260214_101500.jpg", "Goa trip/IMG_20260215_181000.jpg", "IMG_20250301.jpg"] {
        RgbImage::from_fn(320, 200, |x, y| Rgb([(x / 2) as u8, y as u8, 120])).save(files.join(name)).unwrap();
    }
    std::fs::write(files.join("broken.jpg"), "not a picture").unwrap();
    std::fs::write(files.join("goa.txt"), "Goa hotel is booked").unwrap();
    let whiteboard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../testdata/files/Screenshot 2026-06-02.png");
    std::fs::copy(whiteboard, files.join("Screenshot 2026-06-02.png")).unwrap();

    let core = Core::new(Paths::without_models(base.join("data"))).unwrap();
    core.db.add_folder(&files).unwrap();
    core.index_once(&|| {}).await.unwrap();

    let show = async |history: &[Turn], message: &str| {
        let prepared = chat::prepare(&core, history, message, TODAY).await.unwrap();
        assert!(prepared.is_ready(), "{message}");
        let mut answer = String::new();
        chat::reply(&core, &prepared, |text| answer.push_str(text)).await.unwrap();
        assert!(prepared.sources.iter().all(|s| s.shown), "{message}");
        Turn { question: message.into(), answer, sources: prepared.sources }
    };
    let names = |turn: &Turn| turn.sources.iter().map(|s| s.name.clone()).collect::<Vec<_>>();

    let goa = show(&[], "show me the photos from goa").await;
    assert_eq!(names(&goa), ["IMG_20260215_181000.jpg", "IMG_20260214_101500.jpg"]);
    assert_eq!(goa.answer, "Here are 2 pictures.");
    assert_eq!(names(&show(&[], "goa photos from 14 february").await), ["IMG_20260214_101500.jpg"]);
    assert_eq!(names(&show(&[], "find photos from 2025").await), ["IMG_20250301.jpg"]);
    assert_eq!(names(&show(&[], "show me my screenshots").await), ["Screenshot 2026-06-02.png"]);
    assert_eq!(show(&[], "show me all my photos").await.sources.len(), 4);
    let none = show(&[], "show me photos of a giraffe").await;
    assert!(none.sources.is_empty() && none.answer.starts_with("I found no picture like that."), "{}", none.answer);
    // What was just shown can be asked for again
    let again = show(&[goa.clone()], "can i see it").await;
    assert_eq!(names(&again), names(&goa));
    assert_eq!(core.db.counts().unwrap().problems, 1);
    let screenshot = show(&[goa.clone()], "show me the screenshot").await;
    assert_eq!(names(&screenshot), ["Screenshot 2026-06-02.png"]);
    // Questions about it are answered from it alone
    let about = chat::prepare(&core, &[screenshot], "what is written on it?", TODAY).await.unwrap();
    assert_eq!(about.sources.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Screenshot 2026-06-02.png"]);
    let photo = chat::prepare(&core, &[goa], "what is written on it?", TODAY).await.unwrap();
    assert!(photo.is_ready() && photo.sources.is_empty());
    let other = chat::prepare(&core, &[], "when is the goa hotel booked", TODAY).await.unwrap();
    assert!(!other.is_ready());

    drop(core);
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn see_through_parts_turn_white() {
    let path = std::env::temp_dir().join(format!("local-search-logo-{}.png", std::process::id()));
    RgbaImage::from_pixel(1200, 40, Rgba([0, 0, 0, 0])).save(&path).unwrap();
    let small = page_picture(&path, None, 900, Path::new("")).unwrap();
    std::fs::remove_file(&path).unwrap();
    let small = image::load_from_memory(&small).unwrap().into_rgb8();
    assert_eq!((small.width(), small.get_pixel(5, 5).0), (900, [255, 255, 255]));
}
