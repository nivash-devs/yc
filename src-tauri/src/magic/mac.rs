//! Everything the shortcuts need from a Mac: the shortcut, the text around the box, and typing into it.
use super::page::{self, Page, main_part, plain};
use super::talk::{self, Said};
use super::taps::Taps;
use crate::apps::node::{Area, Kind, View};
use crate::apps::{self, system};
use crate::mac::{self, COMMAND, Element, Rect};
use anyhow::{Result, bail};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};
use tauri::{LogicalPosition, Manager, WebviewWindow};

/// How the shortcuts are called on this system
pub const KEY: &str = "right Option";
pub const PASTE: &str = "Cmd V";
pub const TRAY: &str = "the icon at the top of the screen";

const NOT_ALLOWED: &str = "Your Mac doesn't let me read windows yet. Open Entopia and allow it there";

/// The box the user is typing in.
pub struct Place {
    window: isize,
    element: Element,
    /// Text the user selected in it, as notes for the reply
    pub selected: String,
    /// All that stands in it
    pub written: String,
    /// What stands around it, in reading order
    pub around: String,
    /// The messages above it, if this is a chat
    pub said: Vec<Said>,
    /// If this is an app for chats, so nothing here is a mail
    pub is_chat: bool,
}

pub enum Key {
    /// Just went down, which can still become a tap
    Down,
    Tapped,
    /// The key for an answer was tapped
    Answer,
    /// Still down, longer than a tap takes
    Held,
    /// Let go, after a tap too
    Up,
    Other,
}

/// Runs until the app ends. It asks for these two keys many times a second, which costs next to nothing, needs no
/// permission and cannot slow down or change what the user types.
pub fn watch_keys(mut on_key: impl FnMut(Key) + 'static) {
    mac::stay_quick();
    let (mut taps, start) = (Taps::default(), Instant::now());
    let (mut count, mut is_held) = (mac::count_of_keys(), false);
    let (mut left, mut is_left, mut clicks) = (Taps::default(), false, 0);
    loop {
        // Nobody is there, so it can look less often
        let is_quiet = mac::idle() > 60.0;
        std::thread::sleep(Duration::from_millis(if is_quiet { 40 } else { 15 }));
        let at = start.elapsed().as_millis() as u64 + 10_000;
        let now = mac::count_of_keys();
        if now != count {
            count = now;
            taps.other();
            left.other();
            on_key(Key::Other);
        }
        if mac::is_down(mac::LEFT_OPTION) != is_left {
            is_left = !is_left;
            // Option and a click mean something in many apps
            let clicked = std::mem::replace(&mut clicks, mac::count_of_clicks()) != clicks;
            if left.key(is_left, at) && !clicked {
                on_key(Key::Answer);
            }
        }
        let is_down = mac::is_down(mac::RIGHT_OPTION);
        if is_down == taps.is_pressed() {
            if is_down && !is_held && taps.is_held(at) {
                is_held = true;
                on_key(Key::Held);
            }
            continue;
        }
        if taps.key(is_down, at) {
            on_key(Key::Tapped);
        }
        is_held = false;
        on_key(if is_down { Key::Down } else { Key::Up });
    }
}

/// The first window with such a title, from the front to the back.
pub fn find(is_it: impl Fn(&str) -> bool) -> Option<isize> {
    system::windows().into_iter().find(|w| is_it(&w.title)).map(|w| w.id)
}

/// The start of the page in a window, like the newest mails of an inbox.
pub fn read_start(window: isize, most: usize) -> Result<String> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(6) {
        let view = system::snapshot(window)?.view;
        let edge = view.0.first().map_or(0, |n| n.area.left);
        // The menu on the side is one or two words a line
        let is_menu = |l: &talk::Line| l.text.split_whitespace().count() < 3 && l.right - edge < 260;
        let lines = page::lines(&view, 0..view.0.len(), 0);
        let text = plain(&lines.into_iter().filter(|l| !is_menu(l)).collect::<Vec<_>>());
        if text.len() > 600 {
            return Ok(text.chars().take(most).collect());
        }
        std::thread::sleep(Duration::from_millis(400));
    }
    bail!("I couldn't read your inbox. Check that you are signed in, then ask again")
}

/// The window in front, as a number.
pub fn front() -> isize {
    mac::front() as isize
}

pub fn to_front(window: isize) -> bool {
    mac::to_front(window as u32)
}

pub fn is_in_front(panel: &WebviewWindow) -> bool {
    panel.is_focused().unwrap_or(false)
}

pub fn focus(panel: &WebviewWindow) {
    let _ = panel.set_focus();
}

/// Shows the drawer without taking the cursor away from anyone.
pub fn show(panel: &WebviewWindow) {
    let shown = panel.clone();
    let _ = panel.app_handle().run_on_main_thread(move || {
        learn_keys();
        if let Ok(window) = shown.ns_window() {
            mac::show_over_all(window);
        }
    });
}

/// Moves the drawer to the left edge of the screen `over` is on, or keeps the screen it has.
pub fn put(panel: &WebviewWindow, height: f64, over: Option<isize>) {
    static LAST: Mutex<Option<Rect>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_none() || over.is_some() {
        let (x, y) = over.map(|w| system::area(w).middle()).unwrap_or_default();
        let displays = mac::displays();
        let is_on = |r: &Rect| {
            let (x, y) = (x as f64 - r.origin.x, y as f64 - r.origin.y);
            (0.0..r.size.width).contains(&x) && (0.0..r.size.height).contains(&y)
        };
        *last = displays.iter().find(|d| is_on(&d.area)).or(displays.first()).map(|d| d.room);
    }
    let Some(room) = *last else { return };
    let down = (room.size.height * 0.3).min((room.size.height - height).max(0.0));
    let _ = panel.set_position(LogicalPosition::new(room.origin.x, room.origin.y + down));
}

/// The box the user is in, if there is one.
pub fn look() -> Result<Option<Place>> {
    if !mac::may_read_windows() {
        mac::ask_to_read_windows();
        bail!(NOT_ALLOWED);
    }
    let start = Instant::now();
    let (window, element) = loop {
        let is_waking = wake_front();
        if let Some((window, element)) = focused() {
            if element.text("AXSubrole") == "AXSecureTextField" {
                bail!("This looks like a password box, so I stay out of it");
            }
            if can_write(&element) {
                break (window, element);
            }
        }
        // Browsers only describe their pages once someone asks, so the first try can come too early
        if start.elapsed() > Duration::from_millis(if is_waking { 8000 } else { 3500 }) {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    place(window, element).map(Some)
}

fn focused() -> Option<(isize, Element)> {
    let process = mac::front_app()?;
    if process == std::process::id() as i32 {
        return None;
    }
    let app = Element::app(process);
    Some((front(), app.element("AXFocusedUIElement")?))
}

fn wake_front() -> bool {
    let Some(window) = mac::listed_window(front() as u32) else { return false };
    window.process != std::process::id() as i32 && system::wake(&Element::app(window.process), window.process, &window.app)
}

fn can_write(element: &Element) -> bool {
    let role = element.text("AXRole");
    // The box for a mail can be a whole page
    let is_box = ["AXTextArea", "AXTextField", "AXComboBox"].contains(&role.as_str());
    is_box && element.can_set("AXValue") || is_box && element.can_set("AXFocused") && is_in_page(element)
        || element.get("AXHighestEditableAncestor").is_some()
        || element.get("AXEditableAncestor").is_some()
}

fn is_in_page(element: &Element) -> bool {
    element.get("AXDOMIdentifier").is_some() || element.get("AXDOMClassList").is_some()
}

fn place(window: isize, element: Element) -> Result<Place> {
    let selected = element.text("AXSelectedText");
    let mut written = element.text("AXValue");
    let chat = apps::chat_in(window);
    let is_chat = chat.is_some();
    let told = chat.map(|(is_direct, messages)| talk::from_app(is_direct, messages)).unwrap_or_default();
    let mut around = String::new();
    let mut said = told;
    if said.is_empty() {
        let area = element.area();
        if let Ok(shot) = system::snapshot(window) {
            // The box itself, or what is at the same place
            let same = |i: &usize| {
                let there = shot.view.0[*i].area;
                shot.view.0[*i].kind == Kind::Box
                    && (there.left - area.origin.x as i32).abs() < 4
                    && (there.top - area.origin.y as i32).abs() < 4
            };
            let at = shot.find(&element).or_else(|| (0..shot.view.0.len()).find(same));
            if let Some(at) = at {
                (around, said) = page::around(&shot.view, at);
                if written.is_empty() {
                    written = shot.view.text(shot.view.whole(at));
                }
            }
        }
        if said.is_empty() && around.trim().chars().count() < 20 {
            // Some apps draw their own text, so read it off the screen like a person would
            around = text_on_screen(window, Some(area)).unwrap_or_default();
        }
    }
    Ok(Place { window, element, selected, written, around, said, is_chat })
}

/// What a window shows, or only what is selected in it. It does not have to be in front.
pub fn read(window: isize) -> Result<Page> {
    if !mac::may_read_windows() {
        mac::ask_to_read_windows();
        bail!(NOT_ALLOWED);
    }
    if let Some((is_direct, messages)) = apps::chat_in(window).filter(|(_, m)| !m.is_empty()) {
        return Ok(Page::Chat(talk::from_app(is_direct, messages)));
    }
    if let Some(selected) = selection_in(window).filter(|s| s.split_whitespace().count() > 3) {
        return Ok(Page::Text(selected));
    }
    if let Ok(shot) = system::snapshot(window) {
        // The message box is the last one, a search box comes before it
        if let Some(last) = shot.view.0.iter().rposition(|n| n.kind == Kind::Box) {
            let (_, said) = page::around(&shot.view, last);
            if !said.is_empty() {
                return Ok(Page::Chat(said));
            }
        }
        let text = text_of(&shot.view);
        if text.len() > 200 {
            return Ok(Page::Text(main_part(&text)));
        }
    }
    text_on_screen(window, None).map(|text| Page::Text(main_part(&text)))
}

fn text_of(view: &View) -> String {
    plain(&page::lines(view, 0..view.0.len(), 0))
}

fn selection_in(window: isize) -> Option<String> {
    let process = mac::listed_window(window as u32)?.process;
    let element = Element::app(process).element("AXFocusedUIElement")?;
    Some(element.text("AXSelectedText")).filter(|s| !s.trim().is_empty())
}

fn text_on_screen(window: isize, place: Option<Rect>) -> Result<String> {
    if !mac::may_see_screen() {
        mac::ask_to_see_screen();
        bail!("Allow Entopia to see the screen in your Mac's settings, then try again");
    }
    let picture = picture(window)?;
    let mut pieces = crate::ocr::read(&picture)?;
    pieces.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.left.total_cmp(&b.left)));
    // Messages stand above the box. A box at the top has them below.
    let area: Area = system::area(window);
    let sharp = picture.height() as f32 / area.height().max(1) as f32;
    let (top, bottom) = place.map_or((f32::MAX, 0.0), |p| {
        let top = (p.origin.y as f32 - area.top as f32) * sharp;
        (top, top + p.size.height as f32 * sharp)
    });
    let is_above = top > picture.height() as f32 / 3.0;
    pieces.retain(|p| if is_above { p.y < top } else { p.y > bottom });
    let text = pieces.into_iter().map(|p| p.text).collect::<Vec<_>>().join("\n");
    Ok(if is_above { page::join(&text, "") } else { page::join("", &text) })
}

/// Only this window, so nothing else on the screen is ever seen.
fn picture(window: isize) -> Result<image::DynamicImage> {
    let file = std::env::temp_dir().join(format!("entopia-{}-{window}.png", std::process::id()));
    let taken = take_picture(window, &file);
    let picture = std::fs::read(&file);
    let _ = std::fs::remove_file(&file);
    if !taken {
        bail!("The screen could not be read");
    }
    Ok(image::load_from_memory(&picture?)?)
}

fn take_picture(window: isize, to: &Path) -> bool {
    let mut command = std::process::Command::new("/usr/sbin/screencapture");
    command.args(["-x", "-o", "-t", "png", "-l", &window.to_string()]).arg(to);
    command.status().is_ok_and(|s| s.success())
}

/// Where A and V are. That depends on the keyboard, and people have many kinds.
static KEY_A: AtomicU16 = AtomicU16::new(0);
static KEY_V: AtomicU16 = AtomicU16::new(9);

/// Has to run on the main thread.
fn learn_keys() {
    use std::ffi::c_void;
    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        static kTISPropertyUnicodeKeyLayoutData: *const c_void;
        fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> *const c_void;
        fn TISGetInputSourceProperty(source: *const c_void, key: *const c_void) -> *const c_void;
        fn CFDataGetBytePtr(data: *const c_void) -> *const c_void;
        fn CFRelease(it: *const c_void);
        fn LMGetKbdType() -> u8;
        fn UCKeyTranslate(
            layout: *const c_void,
            key: u16,
            action: u16,
            modifiers: u32,
            keyboard: u32,
            options: u32,
            dead: *mut u32,
            room: usize,
            length: *mut usize,
            out: *mut u16,
        ) -> i32;
    }
    const WITHOUT_DEAD_KEYS: u32 = 1;
    unsafe {
        let source = TISCopyCurrentASCIICapableKeyboardLayoutInputSource();
        if source.is_null() {
            return;
        }
        let layout = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
        if !layout.is_null() {
            let layout = CFDataGetBytePtr(layout);
            for key in 0..50u16 {
                let (mut dead, mut length, mut out) = (0, 0, [0u16; 4]);
                let kind = LMGetKbdType() as u32;
                let dead = &mut dead;
                UCKeyTranslate(layout, key, 0, 0, kind, WITHOUT_DEAD_KEYS, dead, 4, &mut length, out.as_mut_ptr());
                match (length, out[0]) {
                    (1, 0x61) => KEY_A.store(key, Ordering::Relaxed),
                    (1, 0x76) => KEY_V.store(key, Ordering::Relaxed),
                    _ => {}
                }
            }
        }
        CFRelease(source);
    }
}

/// Pastes what was copied, but only if the user is still in the same box. False if they moved on.
/// With `over_all` it replaces everything in the box.
pub fn paste_into(place: &Place, over_all: bool) -> bool {
    if focused().is_none_or(|(window, element)| window != place.window || element != place.element) {
        return false;
    }
    if over_all {
        mac::press(KEY_A.load(Ordering::Relaxed), COMMAND);
        std::thread::sleep(Duration::from_millis(200));
        // Some apps select more than the box, and that must not be replaced
        let letters = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
        if letters(&place.element.text("AXSelectedText")) != letters(&place.written) {
            return false;
        }
    }
    mac::press(KEY_V.load(Ordering::Relaxed), COMMAND);
    true
}

#[cfg(test)]
impl Place {
    pub fn number(&self) -> isize {
        self.window
    }
}

/// The box in a window with this title, for tests.
#[cfg(test)]
pub fn look_at(title: &str) -> Result<Place> {
    let window = find(|t| t.contains(title)).ok_or_else(|| anyhow::anyhow!("There is no {title}"))?;
    to_front(window);
    std::thread::sleep(Duration::from_millis(800));
    look()?.ok_or_else(|| anyhow::anyhow!("There is no box in {title}"))
}

#[cfg(test)]
#[path = "mac_tests.rs"]
mod tests;
