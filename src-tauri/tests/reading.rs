//! Reads the sample files in testdata the same way the app does.
use local_search_lib::extract::{Section, page_picture, passages};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn pdfium() -> PathBuf {
    root().join("engine").join(if cfg!(windows) { "pdfium.dll" } else { "libpdfium.dylib" })
}

fn read(name: &str) -> Vec<Section> {
    passages(&root().join("testdata/files").join(name), &pdfium()).unwrap()
}

fn all(name: &str) -> String {
    read(name).into_iter().map(|s| s.text + "\n").collect()
}

fn error(name: &str) -> String {
    passages(&root().join("testdata/broken").join(name), &pdfium()).unwrap_err().to_string()
}

#[test]
fn pdf_text_keeps_its_page() {
    let hit = read("Rent_Agreement_Indiranagar.pdf").into_iter().find(|s| s.text.contains("28 February 2027")).unwrap();
    assert_eq!((hit.page, hit.label.as_str()), (Some(3), "Page 3"));
}

#[test]
fn scanned_pdf_is_read() {
    let text = all("scan0007.pdf");
    assert!(text.contains("22 August 2026") && text.contains("77341"), "{text}");
}

#[test]
fn sideways_photo_is_read() {
    let text = all("IMG_20260511.jpg");
    assert!(text.contains("9,840") && text.contains("Sagar"), "{text}");
}

#[test]
fn screenshot_is_read() {
    let text = all("Screenshot 2026-06-02.png");
    assert!(text.contains("192.168.1.47"), "{text}");
}

#[test]
fn spreadsheet_rows_keep_header_and_place() {
    let rows = read("office_2026.xlsx");
    let salary = rows.iter().find(|s| s.text.contains("Karthik Rao")).unwrap();
    assert!(salary.label.starts_with("Sheet Salaries, rows "));
    assert!(salary.text.contains("Monthly salary") && salary.text.contains("41000"));
    assert!(salary.text.contains("03 Jan 2024"), "{}", salary.text);
    let client = rows.iter().find(|s| s.text.contains("Client 087")).unwrap();
    assert!(client.text.starts_with("Client | City | Contact | PAN"), "{}", client.text);
}

#[test]
fn word_file_keeps_symbols_and_tables() {
    let text = all("HR policy.docx");
    assert!(text.contains("Leave & Work Policy") && text.contains("Wednesdays & Saturdays"), "{text}");
    assert!(text.contains("Kannada Rajyotsava | 1 November 2026"), "{text}");
}

#[test]
fn slides_follow_the_order_people_see() {
    let slides = read("partner meeting.pptx");
    let targets = slides.iter().find(|s| s.text.contains("Mysuru branch")).unwrap();
    assert_eq!(targets.label, "Slide 3");
}

#[test]
fn csv_and_hindi_text_are_read() {
    let cash = read("petty_cash.csv");
    assert!(cash[0].label.starts_with("Rows ") && cash[0].text.contains("tube lights | 2275"), "{cash:?}");
    assert!(all("बैठक नोट्स.txt").contains("1,35,000 रुपये"));
}

#[test]
fn broken_files_explain_themselves() {
    assert_eq!(error("locked.pdf"), "The PDF is locked with a password");
    assert_eq!(error("damaged.pdf"), "The PDF is damaged or not really a PDF");
    for name in ["damaged.docx", "damaged.xlsx", "damaged.png"] {
        assert!(!error(name).is_empty());
    }
    assert!(passages(&root().join("testdata/broken/empty.txt"), &pdfium()).unwrap().is_empty());
}

#[test]
fn long_text_is_split_without_losing_anything() {
    let folder = std::env::temp_dir().join(format!("local-search-split-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let text: String = (0..900).map(|i| format!("word{i} ")).collect();
    let unbroken = "अ".repeat(5000);
    std::fs::write(folder.join("words.txt"), &text).unwrap();
    std::fs::write(folder.join("unbroken.txt"), &unbroken).unwrap();
    let words = passages(&folder.join("words.txt"), &pdfium()).unwrap();
    let solid = passages(&folder.join("unbroken.txt"), &pdfium()).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(words.len() > 3 && words.iter().all(|s| s.text.chars().count() <= 1250));
    let joined: Vec<&str> = words.iter().flat_map(|s| s.text.split_whitespace()).collect();
    assert!((0..900).all(|i| joined.contains(&format!("word{i}").as_str())));
    assert!(solid.iter().map(|s| s.text.chars().count()).sum::<usize>() >= 5000);
}

#[test]
fn page_pictures_are_jpegs() {
    for (name, page) in [("Rent_Agreement_Indiranagar.pdf", Some(3)), ("IMG_20260511.jpg", None)] {
        let picture = page_picture(&root().join("testdata/files").join(name), page, &pdfium()).unwrap();
        assert!(picture.starts_with(&[0xff, 0xd8]) && picture.len() > 10_000);
    }
}

#[test]
fn rotated_pages_keep_all_their_text() {
    let parts = passages(&root().join("testdata/odd/sideways.pdf"), &pdfium()).unwrap();
    let text: String = parts.into_iter().map(|s| s.text + "\n").collect();
    assert!(text.starts_with("Line 1 of the sideways page"), "{text}");
    for line in 1..=20 {
        assert!(text.contains(&format!("column end {line}\n")), "line {line} is missing from\n{text}");
    }
}

#[test]
fn long_numbers_are_exact() {
    let text = passages(&root().join("testdata/odd/long numbers.xlsx"), &pdfium()).unwrap().remove(0).text;
    assert!(text.contains("A | 910000037891 | 1180\n") && text.contains("B | 910000038445 | 0.125"), "{text}");
}
