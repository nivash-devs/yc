use super::{SECRET, Window};
use crate::apps::node::{Area, Kind, Node, View};
use crate::mac::{self, Cf, Element, Names, Point};
use anyhow::{Context, Result, bail};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// What a window showed at one moment.
pub struct Snapshot {
    pub view: View,
    /// Macs count in points everywhere, so nothing has to be changed
    pub scale: f32,
    elements: Vec<Element>,
}

impl Snapshot {
    /// Presses a button or opens a row without the mouse, if the app allows that.
    pub fn press(&self, at: usize) -> bool {
        self.elements.get(at).is_some_and(|e| e.act("AXPress"))
    }

    pub fn pick(&self, at: usize) -> bool {
        self.press(at)
    }

    /// If something is on or picked, or what is written in a box.
    pub fn state(&self, at: usize) -> Option<String> {
        let element = self.elements.get(at)?;
        match self.view.0.get(at)?.kind {
            Kind::Box if element.text("AXSubrole") == "AXSecureTextField" => Some(SECRET.into()),
            Kind::Box => Some(element.text("AXValue")).filter(|v| !v.trim().is_empty()),
            Kind::Choice => match element.get("AXValue")?.as_number()? as i64 {
                0 => Some("off".into()),
                _ => Some("on".into()),
            },
            _ => None,
        }
    }

    /// Not tried on a Mac yet, see `READS_COVERED`.
    pub fn show(&self, _: usize) -> bool {
        false
    }

    pub fn find(&self, element: &Element) -> Option<usize> {
        self.elements.iter().position(|e| e == element)
    }

    pub fn element(&self, at: usize) -> Option<&Element> {
        self.elements.get(at)
    }
}

/// Every window a person could use, from the front to the back.
pub fn windows() -> Vec<Window> {
    let mut found: Vec<Window> = Vec::new();
    let mut asked: Vec<i32> = Vec::new();
    let own = std::process::id() as i32;
    for listed in mac::on_screen().into_iter().chain(mac::everywhere()) {
        if listed.process == own || asked.contains(&listed.process) {
            continue;
        }
        asked.push(listed.process);
        for window in Element::app(listed.process).elements("AXWindows") {
            found.extend(describe(&window, &listed.app));
        }
    }
    found
}

/// One window by its number.
pub fn window(id: isize) -> Option<Window> {
    let app = mac::listed_window(id as u32)?.app;
    describe(&mac::window(id as u32)?, &app)
}

fn describe(window: &Element, app: &str) -> Option<Window> {
    let title = window.text("AXTitle");
    let is_minimized = window.is("AXMinimized");
    // WhatsApp and Messages leave the title empty at times
    let title = if title.is_empty() { app.to_string() } else { title };
    Some(Window { id: window.number()? as isize, title, program: app.to_string(), is_minimized })
}

const ASKED: &[&str] = &[
    "AXRole",
    "AXSubrole",
    "AXTitle",
    "AXValue",
    "AXDescription",
    "AXPosition",
    "AXSize",
    "AXDOMIdentifier",
    "AXDOMClassList",
    "AXChildren",
];

/// Browsers and apps made like web pages only describe a page once someone asks for it. True while a browser is still
/// getting ready for it.
pub fn wake(app: &Element, process: i32, name: &str) -> bool {
    const LIKE_CHROME: &[&str] =
        &["Google Chrome", "Brave Browser", "Microsoft Edge", "Arc", "Vivaldi", "Opera", "Chromium"];
    static ASKED: Mutex<Vec<(i32, Instant)>> = Mutex::new(Vec::new());
    if !LIKE_CHROME.iter().any(|n| name.starts_with(n)) {
        app.turn_on("AXManualAccessibility");
        return false;
    }
    // A browser waits two seconds before it does it, and starts to wait again each time it is asked
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, at)) = asked.iter().find(|(p, _)| *p == process) {
        return at.elapsed() < Duration::from_secs(8);
    }
    asked.push((process, Instant::now()));
    app.turn_on("AXEnhancedUserInterface");
    true
}

/// Everything in a window, also while it is behind others.
pub fn snapshot(window: isize) -> Result<Snapshot> {
    look(window, true)
}

/// With the tabs, menus and buttons around the page.
pub fn snapshot_whole(window: isize) -> Result<Snapshot> {
    look(window, false)
}

fn look(window: isize, only_page: bool) -> Result<Snapshot> {
    const FEW: usize = 12;
    if !mac::may_read_windows() {
        bail!("Your Mac doesn't let me read windows yet. Open Entopia and allow it there");
    }
    let start = Instant::now();
    let listed = mac::listed_window(window as u32).context("That window is gone")?;
    let app = Element::app(listed.process);
    let is_waking = wake(&app, listed.process, &listed.app);
    let most = Duration::from_secs(if is_waking { 8 } else { 3 });
    let names = Names::new(ASKED);
    loop {
        if let Some(top) = mac::window(window as u32) {
            let page = page_of(&top, 0);
            // Until then a browser only shows its own buttons
            let is_ready = page.is_some() || !is_waking;
            let top = page.filter(|_| only_page).unwrap_or(top);
            let mut snapshot = Snapshot { view: View::default(), scale: 1.0, elements: Vec::new() };
            collect(&top, 0, &names, Instant::now(), &mut snapshot);
            if is_ready && snapshot.view.0.len() > FEW || start.elapsed() > most {
                return Ok(snapshot);
            }
        } else if start.elapsed() > most {
            bail!("That window could not be read");
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The web page in a window, without the tabs and buttons around it.
fn page_of(element: &Element, depth: usize) -> Option<Element> {
    if element.text("AXRole") == "AXWebArea" {
        return Some(element.clone());
    }
    if depth > 14 {
        return None;
    }
    element.elements("AXChildren").iter().take(40).find_map(|e| page_of(e, depth + 1))
}

fn collect(element: &Element, depth: usize, names: &Names, start: Instant, into: &mut Snapshot) {
    const MOST: usize = 12_000;
    if into.elements.len() > MOST || depth > 120 || start.elapsed() > Duration::from_secs(8) {
        return;
    }
    let values = element.get_all(names);
    let value = |at: usize| values.get(at).and_then(Option::as_ref);
    let text = |at: usize| value(at).and_then(Cf::as_text).unwrap_or_default();
    let (role, part) = (text(0), text(1));
    let kind = kind(&role, &part);
    let at = value(5).and_then(Cf::as_point).unwrap_or_default();
    let size = value(6).and_then(Cf::as_size).unwrap_or_default();
    let (title, written, about) = (text(2), text(3), text(4));
    let name = match kind {
        Kind::Text => [written, title, about],
        // What someone types is not the name of a box
        Kind::Box => [title, about, String::new()],
        _ => [title, about, written],
    };
    let classes = value(8).map(|c| c.as_list().iter().filter_map(Cf::as_text).collect::<Vec<_>>()).unwrap_or_default();
    into.view.0.push(Node {
        depth,
        kind,
        name: name.into_iter().find(|n| !n.trim().is_empty()).unwrap_or_default(),
        id: text(7),
        class: classes.join(" "),
        area: Area {
            left: at.x.round() as i32,
            top: at.y.round() as i32,
            right: (at.x + size.width).round() as i32,
            bottom: (at.y + size.height).round() as i32,
        },
        is_hidden: false,
    });
    into.elements.push(element.clone());
    // A piece of text has its lines inside once more
    if kind == Kind::Text {
        return;
    }
    for child in value(9).map(Element::all_of).unwrap_or_default() {
        collect(&child, depth + 1, names, start, into);
    }
}

fn kind(role: &str, part: &str) -> Kind {
    match (role, part) {
        (_, "AXLandmarkBanner") => Kind::Banner,
        ("AXWebArea", _) => Kind::Page,
        ("AXTable" | "AXGrid" | "AXOutline", _) => Kind::Grid,
        ("AXRow" | "AXCell", _) => Kind::Row,
        ("AXButton" | "AXPopUpButton" | "AXMenuButton", _) => Kind::Button,
        ("AXRadioButton" | "AXCheckBox" | "AXMenuItem" | "AXMenuBarItem" | "AXSwitch", _) => Kind::Choice,
        ("AXLink", _) => Kind::Link,
        ("AXStaticText", _) => Kind::Text,
        ("AXImage", _) => Kind::Picture,
        ("AXTextArea" | "AXTextField" | "AXComboBox", _) => Kind::Box,
        ("AXHeading", _) => Kind::Heading,
        _ => Kind::Other,
    }
}

/// When the last click or scroll of this app was, in milliseconds since the first one.
static OWN: AtomicU64 = AtomicU64::new(0);
static OWN_CURSOR: Mutex<Option<Point>> = Mutex::new(None);

fn now() -> u64 {
    static FIRST: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    // A day ahead, so what the user did before can be counted too
    FIRST.get_or_init(Instant::now).elapsed().as_millis() as u64 + 86_400_000
}

fn remember(at: Option<Point>) {
    *OWN_CURSOR.lock().unwrap_or_else(|e| e.into_inner()) = at;
    OWN.store(now(), Ordering::SeqCst);
}

pub fn cursor() -> (i32, i32) {
    let at = mac::cursor();
    (at.x.round() as i32, at.y.round() as i32)
}

pub fn move_to((x, y): (i32, i32)) -> bool {
    let at = Point { x: x as f64, y: y as f64 };
    let is_done = mac::move_to(at);
    remember(Some(at));
    is_done
}

pub fn click((x, y): (i32, i32)) -> bool {
    let at = Point { x: x as f64, y: y as f64 };
    let is_done = mac::click(at);
    remember(Some(at));
    is_done
}

/// Up is positive.
pub fn scroll((x, y): (i32, i32), notches: i32) -> bool {
    let at = Point { x: x as f64, y: y as f64 };
    let is_done = mac::scroll(at, notches * 5);
    remember(Some(at));
    is_done
}

/// How long nobody touched the computer.
pub fn idle() -> Duration {
    Duration::from_secs_f64(mac::idle().clamp(0.0, 1e8))
}

/// If the user touched the mouse or the keyboard after the last click of this app.
pub fn user_is_back() -> bool {
    let last = now().saturating_sub(idle().as_millis() as u64);
    if last > OWN.load(Ordering::SeqCst) + 60 {
        return true;
    }
    let (now, own) = (mac::cursor(), *OWN_CURSOR.lock().unwrap_or_else(|e| e.into_inner()));
    own.is_some_and(|own| (own.x - now.x).abs() > 3.0 || (own.y - now.y).abs() > 3.0)
}

/// If the user took the mouse somewhere else since the last click of this app. A hand that only rests on it wobbles.
pub fn mouse_was_taken() -> bool {
    const WOBBLE: f64 = 160.0;
    let (now, own) = (mac::cursor(), *OWN_CURSOR.lock().unwrap_or_else(|e| e.into_inner()));
    own.is_some_and(|own| (own.x - now.x).abs() > WOBBLE || (own.y - now.y).abs() > WOBBLE)
}

/// What to put back when the reading is over.
pub struct Before {
    front: isize,
    cursor: Point,
    was_minimized: bool,
}

/// Brings a window to the front. The user does not mind, because they asked for it or are not there.
pub fn raise(window: &Window) -> Option<Before> {
    let before = Before { front: mac::front() as isize, cursor: mac::cursor(), was_minimized: window.is_minimized };
    mac::to_front(window.id as u32);
    remember(None);
    std::thread::sleep(Duration::from_millis(900));
    is_in_front(window).then_some(before)
}

/// A window on a Mac can't be behind the Dock and stay clickable, and nothing tells what lies over it.
pub fn is_over(_: isize, _: (i32, i32)) -> bool {
    true
}

pub fn put_back(window: &Window, before: Before, user_is_back: bool) {
    if before.was_minimized
        && let Some(window) = mac::window(window.id as u32)
    {
        window.turn_on("AXMinimized");
    }
    if user_is_back {
        return;
    }
    mac::put_cursor(before.cursor);
    mac::to_front(before.front as u32);
}

/// If the chats of a window can be opened while it is behind others. Nobody tried that on a Mac yet, and WhatsApp and
/// Messages are read from their files there.
pub const READS_COVERED: bool = false;

pub fn open_behind(_: &Window) {}

/// Windows only, see `READS_COVERED`.
pub struct Veil;

impl Veil {
    pub fn over(_: &Window) -> Option<Self> {
        None
    }
}

pub fn make_solid(_: &Window) {}

/// It comes to the front on a Mac, because reading needs it there anyway.
pub fn start_behind(start: impl FnOnce() -> bool, is_it: impl Fn(&Window) -> bool) -> Option<Window> {
    const TURNS: usize = 80;
    if !start() {
        return None;
    }
    (0..TURNS).find_map(|_| {
        std::thread::sleep(std::time::Duration::from_millis(500));
        windows().into_iter().find(&is_it)
    })
}

pub fn minimize(_: &Window) {}

pub fn is_seen(_: &Window) -> bool {
    true
}

pub fn is_in_front(window: &Window) -> bool {
    mac::front() as isize == window.id
}

pub fn is_locked() -> bool {
    mac::is_locked()
}

/// If the mouse can be used without disturbing anyone. Not while the screen is locked or off, and not while a film
/// or a call runs.
pub fn may_use_mouse() -> bool {
    mac::may_read_windows() && !mac::is_locked() && mac::is_screen_on() && !mac::is_watching()
}

/// Where the user lives, for the way dates are written.
pub fn region() -> Option<String> {
    use objc2::rc::Retained;
    use objc2::{class, msg_send, runtime::AnyObject};
    use objc2_foundation::NSString;
    objc2::rc::autoreleasepool(|_| unsafe {
        let locale: Option<Retained<AnyObject>> = msg_send![class!(NSLocale), currentLocale];
        let code: Option<Retained<NSString>> = msg_send![&*locale?, countryCode];
        code.map(|c| c.to_string())
    })
}

/// Copying a window needs one more permission here, and the apps keep their pictures as files anyway.
pub fn picture(_: isize) -> Option<image::RgbaImage> {
    None
}

/// The size of a window on the screen.
pub fn area(window: isize) -> Area {
    let area = mac::listed_window(window as u32).map(|w| w.area).unwrap_or_default();
    let (left, top) = (area.origin.x as i32, area.origin.y as i32);
    Area { left, top, right: left + area.size.width as i32, bottom: top + area.size.height as i32 }
}

pub use crate::mac::may_read_windows;
