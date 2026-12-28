//! Real tries on a Mac, with a real TextEdit and a real browser. They need a screen and the permission to read windows,
//! and they run one after the other.
//!
//!     cargo test --lib on_a_mac -- --ignored --nocapture --test-threads=1
use super::*;
use crate::magic::open;
use std::process::{Command, Stdio};
use std::sync::mpsc;

fn run(program: &str, with: &[&str]) {
    assert!(Command::new(program).args(with).status().unwrap().success(), "{program} {with:?}");
}

fn copy(text: &str) {
    use std::io::Write;
    let mut child = Command::new("/usr/bin/pbcopy").stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    child.wait().unwrap();
}

fn wait_for<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(found) = look() {
            println!("{what} after {:.1?}", start.elapsed());
            return found;
        }
        if start.elapsed() > Duration::from_secs(40) {
            let app = Element::app(mac::front_app().unwrap_or(1));
            let it = app.element("AXFocusedUIElement");
            let about = it.as_ref().map(|e| (e.text("AXRole"), can_write(e), e.can_set("AXValue"), is_in_page(e)));
            println!("in focus {about:?}, asked {}", app.is("AXEnhancedUserInterface"));
            println!("the page {:?}", system::snapshot(front()).map(|s| s.view.text(0..s.view.0.len())));
            panic!("{what} never came");
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn page(name: &str) -> String {
    format!("{}/tests/pages/{name}.html", env!("CARGO_MANIFEST_DIR"))
}

/// Opens it in a browser and waits until it is in front.
fn show_page(browser: &str, name: &str, title: &str) -> isize {
    run("/usr/bin/open", &["-a", browser, &page(name)]);
    let window = wait_for(title, || find(|t| t.contains(title)));
    to_front(window);
    wait_for("in front", || (front() == window).then_some(()));
    window
}

#[test]
#[ignore = "needs a Mac with a screen"]
fn on_a_mac_a_note_is_read_and_written() {
    let folder = std::env::temp_dir().join("entopia-try");
    std::fs::create_dir_all(&folder).unwrap();
    let note = folder.join("Note for Riya.txt");
    std::fs::write(&note, "Hi, can you bring the blue folder on Friday?\n\n").unwrap();
    run("/usr/bin/open", &["-a", "TextEdit", note.to_str().unwrap()]);
    let window = wait_for("TextEdit", || find(|t| t.starts_with("Note for Riya")));
    println!("{:?}", system::window(window));
    let place = wait_for("the box", || look().unwrap());
    assert!(place.written.contains("blue folder"), "{:?}", place.written);
    copy("Yes, I will bring it.");
    assert!(paste_into(&place, false));
    wait_for("the reply", || look().unwrap().filter(|p| p.written.contains("I will bring it")));
    let place = look().unwrap().unwrap();
    copy("All of it is new");
    assert!(paste_into(&place, true));
    wait_for("the new text", || look().unwrap().filter(|p| p.written.trim() == "All of it is new"));
    run("/usr/bin/pkill", &["-x", "TextEdit"]);
}

fn a_chat_is_read_and_written(browser: &str) {
    let window = show_page(browser, "chat", "Mock chat");
    let place = wait_for("the box", || look().unwrap());
    println!("around {:?}\nsaid {} chat {}", place.around, place.said.len(), place.is_chat);
    let all = format!("{} {:?}", place.around, place.said.iter().map(|s| &s.text).collect::<Vec<_>>());
    assert!(all.contains("FB-1041"), "{all}");
    match read(window).unwrap() {
        Page::Chat(said) => println!("a chat with {} messages", said.len()),
        Page::Text(text) => println!("a page {text}"),
    }
    copy("It was 4,500 plus GST.");
    assert!(paste_into(&place, false));
    let after = wait_for("the reply", || look().unwrap().filter(|p| p.written.contains("4,500 plus")));
    println!("now {:?}", after.written);

    show_page(browser, "mail", "Inbox mock mail");
    let place = wait_for("the mail box", || look().unwrap());
    assert!(format!("{}{}", place.around, place.said.len()).contains("office lease end"), "{}", place.around);

    show_page(browser, "password", "Mock login");
    wait_for("the password box is left alone", || look().err());
}

#[test]
#[ignore = "needs a Mac with a screen"]
fn on_a_mac_chrome_is_read_and_written() {
    a_chat_is_read_and_written("Google Chrome");
}

#[test]
#[ignore = "needs a Mac with a screen"]
fn on_a_mac_safari_is_read_and_written() {
    a_chat_is_read_and_written("Safari");
}

#[test]
#[ignore = "needs a Mac with a screen"]
fn on_a_mac_the_key_is_noticed() {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        watch_keys(move |key| {
            let _ = send.send(match key {
                // Comes before every one of the others
                Key::Down => return,
                Key::Tapped(Tap::Once) => "one",
                Key::Tapped(Tap::Twice) => "two",
                Key::Held => "held",
                Key::Up => "up",
                Key::Other => "other",
            });
        })
    });
    let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
    let heard = || receive.try_iter().collect::<Vec<_>>();
    wait(2000);
    mac::hold_right_option(true);
    wait(60);
    mac::hold_right_option(false);
    wait(900);
    assert_eq!(heard(), ["one", "up"]);
    for _ in 0..2 {
        mac::hold_right_option(true);
        wait(60);
        mac::hold_right_option(false);
        wait(90);
    }
    wait(700);
    assert_eq!(heard(), ["one", "up", "two", "up"]);
    mac::hold_right_option(true);
    wait(900);
    mac::hold_right_option(false);
    wait(200);
    assert_eq!(heard(), ["held", "up"]);
}

#[test]
#[ignore = "needs a Mac with a screen"]
fn on_a_mac_apps_are_found_and_opened() {
    let things = open::all(Vec::new(), Vec::new());
    println!("{} things", things.len());
    for (said, name) in [
        ("safari", "Safari"),
        ("textedit", "TextEdit"),
        ("the calculator", "Calculator"),
        ("chrome", "Google Chrome"),
        ("system settings", "System Settings"),
        ("terminal", "Terminal"),
    ] {
        let found = open::meant(said, &things);
        assert!(found.iter().any(|t| t.name == name), "{said} {found:?}");
    }
    println!("{:?}", open::open(&open::meant("calculator", &things), None));
    wait_for("Calculator", || find(|t| t == "Calculator"));
    run("/usr/bin/pkill", &["-x", "Calculator"]);
    for display in mac::displays() {
        println!("{:?} {:?}", display.area, display.room);
    }
}

#[test]
#[ignore = "needs a Mac with a screen"]
fn on_a_mac_a_picture_of_a_window_is_read() {
    let window = show_page("Safari", "mail", "Inbox mock mail");
    std::thread::sleep(Duration::from_secs(1));
    let text = text_on_screen(window, None).unwrap();
    println!("{text}");
    assert!(text.contains("office lease"), "{text}");
}

/// Presses the key for the app that runs beside this. MAGIC_PRESS is once, twice or hold.
#[test]
#[ignore = "needs a Mac with a screen"]
fn press_the_key() {
    let how = std::env::var("MAGIC_PRESS").unwrap();
    let long = if how == "hold" { 1500 } else { 60 };
    for _ in 0..if how == "twice" { 2 } else { 1 } {
        mac::hold_right_option(true);
        std::thread::sleep(Duration::from_millis(long));
        mac::hold_right_option(false);
        std::thread::sleep(Duration::from_millis(90));
    }
}
