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
    assert_eq!(error("damaged.png"), "The picture is damaged");
    assert_eq!(error("damaged.docx"), "The file is damaged or was not fully downloaded");
    assert_eq!(error("damaged.xlsx"), "The spreadsheet is damaged or not really a spreadsheet");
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
        let picture = page_picture(&root().join("testdata/files").join(name), page, 2000, &pdfium()).unwrap();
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

fn odd(name: &str) -> Vec<Section> {
    passages(&root().join("testdata/odd").join(name), &pdfium()).unwrap()
}

fn all_odd(name: &str) -> String {
    odd(name).into_iter().map(|s| s.text + "\n").collect()
}

/// Reads a file that is made up on the spot.
fn made(name: &str, bytes: &[u8]) -> anyhow::Result<Vec<Section>> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let count = COUNT.fetch_add(1, Ordering::SeqCst);
    let folder = std::env::temp_dir().join(format!("local-search-made-{}-{count}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(name), bytes).unwrap();
    let result = passages(&folder.join(name), &pdfium());
    std::fs::remove_dir_all(&folder).unwrap();
    result
}

fn made_text(name: &str, bytes: &[u8]) -> String {
    made(name, bytes).unwrap().into_iter().map(|s| s.text + "\n").collect()
}

fn zipped(parts: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn pdf_table_rows_stay_together() {
    for name in ["drawn by column.pdf", "filled form.pdf"] {
        let text = all_odd(name);
        assert!(text.contains("Tube light 20W | 8539 | 12 | 180.00 | 2,160.00"), "{name}\n{text}");
        assert!(text.contains("Grand total | 11,416.50"), "{name}\n{text}");
    }
    assert!(all_odd("filled form.pdf").contains("Due date: | 30 April 2026"));
    let text = all_odd("wrapped cells.pdf");
    assert!(text.contains("spare parts and visits | Paid half yearly in advance by the tenant to the vendor | 48,000"), "{text}");
}

#[test]
fn text_columns_are_read_one_after_the_other() {
    let text = all_odd("two columns.pdf");
    let place = |word: &str| text.find(word).unwrap();
    assert!(place("LEFTSTART") < place("LEFTEND") && place("LEFTEND") < place("RIGHTSTART"), "{text}");
}

#[test]
fn bank_statement_keeps_debit_and_credit_apart() {
    let parts = odd("bank statement.pdf");
    let names = "Date | Narration | Chq/Ref No | Withdrawal | Deposit | Balance";
    assert!(parts.iter().all(|s| s.text.contains(names)), "{parts:?}");
    let text = all_odd("bank statement.pdf");
    assert!(text.contains("| 00007000 |  | 5,450.00 | 55,450.00"), "{text}");
    assert!(text.contains("| 00007001 | 2,150.00 |  | 53,300.00"), "{text}");
    // The line at the bottom of every page is only kept once
    assert_eq!(text.matches("computer generated statement").count(), 1);
}

#[test]
fn scan_under_a_digital_signature_is_read() {
    let parts = odd("stamped scan.pdf");
    let page = |number| parts.iter().find(|s| s.page == Some(number)).unwrap().text.clone();
    assert!(page(1).starts_with("Covering letter"));
    assert!(page(2).contains("Cement bags | 20 | 7,800"), "{}", page(2));
    assert!(page(3).contains("Tank Road") && page(3).contains("11:20:41"), "{}", page(3));
}

#[test]
fn scan_on_its_side_is_read() {
    let text = all_odd("bill on its side.png");
    assert!(text.contains("Cement bags | 20 | 7,800"), "{text}");
}

#[test]
fn word_file_keeps_everything_people_see() {
    let parts = odd("agreement.docx");
    let text = all_odd("agreement.docx");
    for expected in [
        "GSTIN 29ABCDE1234F1Z5",
        "2. Late payment carries interest.",
        "refundable (note: Less two months of rent) after exit",
        "The fee is Rs 55,000\n",
        "Block A | Cleaning of floor 1 with machine | Weekly | 1010",
        "Boxed note: keys are with the guard\n",
        "Regd office 14 Tank Road",
    ] {
        assert!(text.contains(expected), "{expected} is missing from\n{text}");
    }
    assert!(!text.contains("40,000") && !text.contains("MOVEDAWAY"), "{text}");
    assert!(parts[1].text.starts_with("Schedule of charges\nArea | Work | Frequency | Charge\nBlock"), "{}", parts[1].text);
}

#[test]
fn old_word_and_open_document_files_are_read() {
    let text = all_odd("old agreement.doc");
    assert!(text.contains("Café and ₹24,000.") && text.contains("किराया") && text.contains("April | 24,000 | 5 April\n"), "{text}");
    let text = all_odd("notice.odt");
    assert!(text.contains("Water supply stops on 9 June") && text.contains("A-101 | 2,300"), "{text}");
}

#[test]
fn slides_keep_tables_notes_titles_and_pictures() {
    let slides = odd("review.pptx");
    assert!(slides[0].text.contains("West | 30 lakh | 21 lakh"), "{slides:?}");
    assert!(slides[0].text.contains("Speaker notes: Explain that West lost"), "{slides:?}");
    assert!(slides.iter().filter(|s| s.page == Some(2)).all(|s| s.text.starts_with("Hiring plan\n")), "{slides:?}");
    assert!(slides.last().unwrap().text.contains("Hosur"), "{slides:?}");
}

#[test]
fn spreadsheet_cells_look_like_in_excel() {
    let parts = odd("register.xlsx");
    let week = parts.iter().filter(|s| s.label.starts_with("Sheet Attendance"));
    assert!(week.clone().count() > 1);
    for part in week {
        assert!(part.text.starts_with("Name | Week 1 In | Week 1 Out | Week 2 In | Week 2 Out\n"), "{}", part.text);
        assert!(part.text.contains("| 09:00 | 17:30"), "{}", part.text);
    }
    let text = all_odd("register.xlsx");
    assert!(text.contains("Paint | 18% | ₹1180.5 | €99 | 05 Mar 2026 14:30 | 36:00 | true | 12.55% | Rs. 2361"), "{text}");
    // A second table on the same sheet has its own names
    assert!(parts.iter().any(|s| s.text.starts_with("Vendor | Phone | City\nOrbit Tiles | 9845012345")), "{text}");
    // A stray cell in the very last row must not hide the sheet
    assert!(text.contains("Vega Motors | 45000"), "{text}");
    assert!(text.contains("Column heading 70: r3c70"), "{text}");
}

#[test]
fn csv_files_with_other_separators_and_encodings_are_read() {
    let expected = "Naam | Shehar | Amount\nLotus, Pharma | Pune | 1.250,50";
    let rows = |sign: &str| format!("Naam{sign}Shehar{sign}Amount\nLotus, Pharma{sign}Pune{sign}1.250,50\n");
    let wide: Vec<u8> = rows("\t").encode_utf16().flat_map(u16::to_le_bytes).collect();
    for bytes in [rows(";").into_bytes(), rows("\t").into_bytes(), format!("sep=|\n{}", rows("|")).into_bytes(), wide] {
        let text = made_text("list.csv", &bytes);
        assert!(text.starts_with(expected), "{text}");
    }
    assert!(made_text("bill.txt", b"Caf\xe9 bill \xa320").contains("Café bill £20"));
}

#[test]
fn files_with_the_wrong_ending_are_read() {
    let invoice = std::fs::read(root().join("testdata/odd/drawn by column.pdf")).unwrap();
    assert!(made_text("invoice.docx", &invoice).contains("Grand total | 11,416.50"));
    let page = "<html><style>td{}</style><table><tr><th>Date</th><th>Details</th><th>Debit</th></tr>\
                <tr><td>01/03/2026<td>NEFT &amp; charges<td>&#8377;5,000</table></html>";
    assert!(made_text("statement.xls", page.as_bytes()).contains("Date | Details | Debit\n01/03/2026 | NEFT & charges | ₹5,000"));
    assert!(made_text("export.xls", b"Date\tDetails\n01/03/2026\tRent\n").contains("01/03/2026 | Rent"));
}

#[test]
fn rtf_web_pages_and_mails_are_read() {
    let rtf = br"{\rtf1\ansi\ansicpg1252{\fonttbl{\f0 Arial;}}{\*\generator x;}\pard Received \u8377?24,000 from Caf\'e9\par\trowd\intbl March\cell 24,000\cell\row}";
    let text = made_text("receipt.rtf", rtf);
    assert_eq!(text, "Received ₹24,000 from Café\nMarch | 24,000\n");
    let page = "<title>Order</title><script>var x = '<p>no</p>'</script><p>Ships on 4&nbsp;May</p><ul><li>Fan<li>Lamp</ul>";
    let text = made_text("order.html", page.as_bytes());
    assert!(text.contains("Ships on 4 May") && text.contains("- Fan\n- Lamp") && !text.contains("no"), "{text}");
    let mail = "From: Meera <meera@example.com>\r\nSubject: =?utf-8?B?4oK5IHJhdGVz?=\r\nMIME-Version: 1.0\r\n\
                Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\
                Content-Transfer-Encoding: quoted-printable\r\n\r\nThe rate is =E2=82=B946=\r\n per foot\r\n--b\r\n\
                Content-Type: application/pdf; name=\"list.pdf\"\r\n\r\nx\r\n--b--\r\n";
    let text = made_text("rates.eml", mail.as_bytes());
    assert!(text.starts_with("Subject: ₹ rates\nFrom: Meera <meera@example.com>"), "{text}");
    assert!(text.contains("Attachments: list.pdf") && text.contains("The rate is ₹46 per foot"), "{text}");
}

#[test]
fn whatsapp_exports_keep_sender_and_date() {
    let android = "25/03/26, 8:59\u{202f}pm - Messages and calls are end-to-end encrypted.\n\
                   25/03/26, 9:00\u{202f}pm - Asha: Final rate 372\nper bag\n26/03/26, 9:00\u{202f}am - Asha: <Media omitted>\n";
    let text = made_text("WhatsApp Chat with Asha Traders.txt", android.as_bytes());
    assert_eq!(text, "WhatsApp chat with Asha Traders\n[25 Mar 2026, 21:00] Asha: Final rate 372\nper bag\n");
    let iphone = "[05/04/26, 9:42:05\u{202f}AM] Suresh: Slab work starts Monday\r\n\u{200e}[05/04/26, 9:43:05\u{202f}AM] Anil: \u{200e}image omitted\r\n";
    let zip = zipped(&[("_chat.txt", iphone.as_bytes())]);
    let text = made_text("WhatsApp Chat - Site Team.zip", &zip);
    assert_eq!(text, "WhatsApp chat with Site Team\n[5 Apr 2026, 09:42] Suresh: Slab work starts Monday\n");
    assert!(local_search_lib::extract::kind_of(Path::new("holiday photos.zip")).is_none());
}

#[test]
fn bad_files_give_a_clear_message() {
    let problem = |name: &str, bytes: &[u8]| made(name, bytes).unwrap_err().to_string();
    let mut locked = cfb::CompoundFile::create(std::io::Cursor::new(Vec::new())).unwrap();
    locked.create_stream("/EncryptedPackage").unwrap();
    let locked = locked.into_inner().into_inner();
    for name in ["salary.xlsx", "salary.docx", "salary.pptx"] {
        assert_eq!(problem(name, &locked), "The file is locked with a password");
    }
    let whole = std::fs::read(root().join("testdata/odd/agreement.docx")).unwrap();
    assert_eq!(problem("half.docx", &whole[..whole.len() / 2]), "The file is damaged or was not fully downloaded");
    assert_eq!(problem("nothing.pdf", b""), "The file is empty");
    let noise: Vec<u8> = (0..5000u32).map(|i| (i * i % 251) as u8).collect();
    assert_eq!(problem("noise.txt", &noise), "This is not a text file");
    let bomb = zipped(&[("word/document.xml", &vec![b' '; 101 * 1024 * 1024])]);
    assert_eq!(problem("bomb.docx", &bomb), "The file has too much text in it");
}
