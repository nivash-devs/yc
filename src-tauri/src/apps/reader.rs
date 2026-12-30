//! "Read my WhatsApp" and the like. The first time it goes through the chats the user picked. After that it keeps
//! looking at what the window shows, and catches up on the rest while nobody is at the computer.
use super::files::{self, Source};
use super::node::{Area, Kind, View, bare, is_same_title};
use super::system::{self, Window};
use super::{App, Entry, List, Open, Way, app_of, by_name, list, mail, marked, open_chat};
use crate::core::Core;
use crate::magic::open;
use crate::db::Db;
use crate::messages::{Kept, Known, Talk};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

const DAY: i64 = 24 * 60 * 60 * 1000;
/// How far back the first read of a chat goes
const FAR_BACK: i64 = 180 * DAY;
const MOST_MESSAGES: usize = 600;
const MOST_SCROLLS: usize = 40;
const MOST_MAILS: usize = 200;
/// How often it looks at windows that are open anyway
const EVERY: Duration = Duration::from_secs(30);
/// Nobody touched the computer for this long, so nobody minds
const AWAY: Duration = Duration::from_secs(60);
/// A shorter break is enough when the user asked for it themself
const SHORT_BREAK: Duration = Duration::from_secs(15);
const CATCH_UP_EVERY: Duration = Duration::from_secs(10 * 60);

/// What the user chose for one app.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Choice {
    pub on: bool,
    /// When the user last had it read, in milliseconds
    pub read: i64,
    /// Chats that were unread. They are read once the user opened them.
    pub later: Vec<String>,
}

/// What the window shows about an app.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    name: &'static str,
    /// Reads by itself, or only what the user looks at
    opens: bool,
    /// Tried on the real app, not only on made-up windows
    is_tested: bool,
    is_mail: bool,
    is_open: bool,
    /// On this computer the messages can be read without the app
    from_files: bool,
    /// Read behind other windows, while the user goes on working
    stays_behind: bool,
    /// It can be opened by itself when the user wants it read
    is_installed: bool,
    on: bool,
    read: i64,
    chats: i64,
    messages: i64,
    site: Option<&'static str>,
    /// What a Mac has to be told first, `disk` or `windows`
    needs: Option<&'static str>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub app: String,
    /// looking, reading, paused, asks, done or failed. Empty if nothing goes on. With "asks" the rest only works in
    /// front, and it waits until the user allows that.
    pub state: &'static str,
    pub done: usize,
    pub total: usize,
    pub messages: usize,
    /// Chats that were left alone because they are unread
    pub unread: usize,
    /// Chats that were opened and gave nothing
    pub missed: Vec<String>,
    /// Chats that were not in the list any more
    pub gone: usize,
    /// If the app is in front now and the mouse is used, because the user said so
    pub in_front: bool,
    /// The chat it is in, or what went wrong
    pub text: String,
}

/// A chat the user can tick.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Pick {
    /// What to ask for it with. Two chats can have the same title.
    pub key: String,
    pub title: String,
    pub unread: bool,
    pub quiet: bool,
    pub never: bool,
}

struct Job {
    app: &'static App,
    /// The chats that are left
    wanted: Vec<String>,
    done: usize,
    messages: usize,
    unread: Vec<String>,
    missed: Vec<String>,
    gone: usize,
    /// Those that were read now
    read: Vec<String>,
    /// Asked for by the user, or found while nobody was there
    asked: bool,
    /// The user said it may open unread chats too, although that marks them as read
    unread_too: bool,
    /// The user pressed the button that lets it come to the front and use the mouse. Nothing else may.
    in_front: bool,
}

impl Job {
    fn new(app: &'static App, wanted: Vec<String>, asked: bool) -> Self {
        Self {
            app,
            wanted,
            asked,
            unread_too: false,
            in_front: false,
            done: 0,
            messages: 0,
            unread: Vec::new(),
            missed: Vec::new(),
            gone: 0,
            read: Vec::new(),
        }
    }
}

#[derive(Default)]
pub struct Reader {
    job: Mutex<Option<Job>>,
    /// What only works in front, until the user says that it may
    rest: Mutex<Option<Job>>,
    progress: Mutex<Progress>,
    /// Chats with something new that the list does not show in full
    behind: Mutex<HashMap<&'static str, Vec<String>>>,
    caught_up: Mutex<HashMap<&'static str, Instant>>,
    /// When the files of an app last changed
    stamps: Mutex<HashMap<&'static str, i64>>,
    stop: AtomicBool,
    wake: Notify,
    /// Apps whose chats could not be opened behind other windows, and since when. For a while they need the mouse again.
    needs_mouse: Mutex<HashMap<&'static str, Instant>>,
    /// Only one thing can use the mouse
    hands: tokio::sync::Mutex<()>,
}

/// The screen and the mouse, so tests can bring their own.
pub trait Desk {
    fn window(&self, app: &App) -> Option<Window>;
    fn look(&self, window: &Window) -> Result<View>;
    /// What the window is called now. Many apps write the open chat there.
    fn title(&self, window: &Window) -> String {
        window.title.clone()
    }
    /// Copies parts of the window as JPEGs, as they were at the last look.
    fn copy(&self, _: &Window, areas: &[Area], _sharp: bool) -> Vec<Option<Vec<u8>>> {
        vec![None; areas.len()]
    }
    /// Presses something from the last look, without the mouse.
    fn press(&self, at: usize) -> bool;
    /// Opens a chat of the list from the last look, without the mouse.
    fn pick(&self, at: usize) -> bool {
        self.press(at)
    }
    /// Scrolls something from the last look into sight, without the mouse.
    fn show(&self, _: usize) -> bool {
        false
    }
    fn click(&self, at: (i32, i32)) -> bool;
    fn scroll(&self, at: (i32, i32), notches: i32) -> bool;
    fn raise(&self, window: &Window) -> bool;
    /// From now on the window is used where it is, behind whatever the user looks at. False if it can't be.
    fn stay_behind(&self, _: &Window) -> bool {
        false
    }
    fn is_behind(&self) -> bool {
        false
    }
    /// If the window shows what is really there. Most apps stop painting messages while nobody can see them.
    fn is_fresh(&self, _: &Window) -> bool {
        true
    }
    /// If the user said that the window may come to the front.
    fn may_raise(&self) -> bool {
        true
    }
    /// Makes an app think its window can be seen, because it keeps its chats to itself while it is covered. False if
    /// that was done before or can't be done.
    fn insist(&self, _: &Window) -> bool {
        false
    }
    fn put_back(&self, window: &Window);
    fn user_is_back(&self) -> bool;
    fn wait(&self, time: Duration);
}

#[derive(Default)]
struct RealDesk {
    last: RefCell<Option<system::Snapshot>>,
    /// Single lines of text and where they have to be in a picture of the window
    lines: RefCell<Vec<(String, Area)>>,
    before: RefCell<Option<system::Before>>,
    /// The window that was brought to the front
    front: Cell<Option<isize>>,
    /// The window that is used behind the others, and if it was minimized
    behind: RefCell<Option<(Window, bool)>>,
    /// Lets that window load older messages although nobody sees it
    veil: RefCell<Option<system::Veil>>,
    /// The user just pressed a button for this and waits for it
    is_asked: bool,
    /// The user asked for these chats, so they may change in front of them
    is_wanted: bool,
    /// The user said it may come to the front and use the mouse. Never true for anything that starts by itself.
    may_take: bool,
}

impl RealDesk {
    /// From the sizes in a view to pixels of the screen.
    fn on_screen(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let scale = self.last.borrow().as_ref().map_or(1.0, |s| s.scale);
        ((x as f32 * scale).round() as i32, (y as f32 * scale).round() as i32)
    }

    /// Nothing else gets clicked, like a message that popped up over the window.
    fn is_free(&self, at: (i32, i32)) -> bool {
        self.front.get().is_none_or(|window| system::is_over(window, at))
    }
}

impl Desk for RealDesk {
    fn window(&self, app: &App) -> Option<Window> {
        system::windows().into_iter().find(|w| app_of(&w.program, &w.title).is_some_and(|a| a.name == app.name))
    }

    fn look(&self, window: &Window) -> Result<View> {
        let mut shot = system::snapshot(window.id)?;
        let view = std::mem::take(&mut shot.view);
        *self.lines.borrow_mut() = lines_of(&view);
        *self.last.borrow_mut() = Some(shot);
        Ok(view)
    }

    fn title(&self, window: &Window) -> String {
        system::window(window.id).map_or_else(|| window.title.clone(), |w| w.title)
    }

    fn copy(&self, window: &Window, areas: &[Area], sharp: bool) -> Vec<Option<Vec<u8>>> {
        let Some(picture) = system::picture(window.id) else { return vec![None; areas.len()] };
        let whole = system::area(window.id);
        let to_picture = |a: &Area| {
            let ((left, top), (right, bottom)) = (self.on_screen((a.left, a.top)), self.on_screen((a.right, a.bottom)));
            Area { left: left - whole.left, top: top - whole.top, right: right - whole.left, bottom: bottom - whole.top }
        };
        if sharp && !is_painted(&picture, areas, &self.lines.borrow(), to_picture) {
            return vec![None; areas.len()];
        }
        let cut = |area: &Area| {
            let (left, top) = self.on_screen((area.left, area.top));
            let (right, bottom) = self.on_screen((area.right, area.bottom));
            let size = (u32::try_from(right - left).ok()?, u32::try_from(bottom - top).ok()?);
            cut_out(&picture, (left - whole.left, top - whole.top), size, sharp)
        };
        areas.iter().map(cut).collect()
    }

    fn press(&self, at: usize) -> bool {
        self.last.borrow().as_ref().is_some_and(|s| s.press(at))
    }

    fn pick(&self, at: usize) -> bool {
        self.last.borrow().as_ref().is_some_and(|s| s.pick(at))
    }

    fn show(&self, at: usize) -> bool {
        self.last.borrow().as_ref().is_some_and(|s| s.show(at))
    }

    fn click(&self, at: (i32, i32)) -> bool {
        let at = self.on_screen(at);
        !self.is_behind() && self.is_free(at) && system::click(at)
    }

    fn scroll(&self, at: (i32, i32), notches: i32) -> bool {
        let at = self.on_screen(at);
        !self.is_behind() && self.is_free(at) && system::scroll(at, notches)
    }

    fn stay_behind(&self, window: &Window) -> bool {
        let is_away = system::idle() > AWAY;
        // Nobody wants the chats to change while they look at them
        let is_in_use = !system::is_locked() && (system::is_seen(window) || window.is_minimized);
        let is_rude = is_in_use && !is_away && !self.is_wanted;
        if !system::READS_COVERED || self.may_take || !works_now(window) || is_rude {
            return false;
        }
        if window.is_minimized {
            system::open_behind(window);
        }
        if !self.is_fresh(window) {
            let veil = system::Veil::over(window);
            if veil.is_none() {
                return false;
            }
            *self.veil.borrow_mut() = veil;
        }
        *self.behind.borrow_mut() = Some((window.clone(), window.is_minimized));
        true
    }

    fn is_behind(&self) -> bool {
        self.behind.borrow().is_some()
    }

    fn is_fresh(&self, window: &Window) -> bool {
        !system::READS_COVERED || loads_behind(window) || system::is_seen(window)
    }

    fn may_raise(&self) -> bool {
        self.may_take && system::may_use_mouse()
    }

    fn insist(&self, window: &Window) -> bool {
        if !self.is_behind() || self.veil.borrow().is_some() || system::is_locked() || system::is_seen(window) {
            return false;
        }
        let veil = system::Veil::over(window);
        let is_new = veil.is_some();
        *self.veil.borrow_mut() = veil;
        is_new
    }

    fn raise(&self, window: &Window) -> bool {
        // The one place where a window comes to the front, so nothing gets past what the user said
        if !self.is_asked && !self.may_take {
            return false;
        }
        let before = system::raise(window);
        let worked = before.is_some();
        self.front.set(worked.then_some(window.id));
        *self.before.borrow_mut() = before;
        worked
    }

    fn put_back(&self, window: &Window) {
        self.veil.borrow_mut().take();
        if let Some((window, was_minimized)) = self.behind.borrow_mut().take() {
            if was_minimized && !system::is_in_front(&window) {
                system::minimize(&window);
            }
            return;
        }
        if let Some(before) = self.before.borrow_mut().take() {
            system::put_back(window, before, system::user_is_back());
        }
    }

    fn user_is_back(&self) -> bool {
        const NOW: Duration = Duration::from_secs(3);
        if let Some((window, _)) = &*self.behind.borrow() {
            // Whatever they do in another window is no reason to stop
            return !works_now(window) || system::is_in_front(window) && system::idle() < NOW;
        }
        if self.is_asked { system::mouse_was_taken() } else { system::user_is_back() }
    }

    fn wait(&self, time: Duration) {
        std::thread::sleep(time);
    }
}

/// How a pass over the chats ended.
#[derive(Debug, PartialEq)]
enum End {
    Done,
    /// The user came back or pressed stop. These are left.
    Left(Vec<String>),
    /// These could not be opened behind other windows, so they need the mouse.
    Stuck(Vec<String>),
    /// Only the newest messages of these were there behind other windows. The older ones need the mouse.
    Deep(Vec<String>),
}

/// WhatsApp for Windows always loads older messages. Others can stop while nobody could see them.
fn loads_behind(window: &Window) -> bool {
    window.program.eq_ignore_ascii_case("WhatsApp.Root.exe")
}

/// While the screen is locked, most apps stop loading and would show old messages. They are read once it is unlocked.
fn works_now(window: &Window) -> bool {
    loads_behind(window) || !system::is_locked()
}

/// Follows a pass while it goes on.
trait Follow {
    fn chat(&mut self, title: &str, new: usize);
    /// It was left alone because it is unread.
    fn unread(&mut self, _key: &str) {}
    /// It was opened and gave nothing.
    fn missed(&mut self, _title: &str) {}
    /// It is not in the list any more.
    fn gone(&mut self) {}
    fn read(&mut self, _key: &str) {}
    fn is_stopped(&self) -> bool;
    /// Only if the user said so, because it marks them as read.
    fn may_open_unread(&self) -> bool {
        false
    }
}

/// If an app says that older messages are still on their way.
fn is_loading(view: &View) -> bool {
    view.0.iter().any(|n| n.class.contains("list__loading"))
}

/// Goes down the list once and opens every chat that is wanted.
fn read_chats(desk: &dyn Desk, db: &Db, app: &App, wanted: Vec<String>, follow: &mut dyn Follow) -> Result<End> {
    let window = desk.window(app).with_context(|| format!("Open {} first", app.name))?;
    let mut wanted = wanted;
    if desk.stay_behind(&window) {
        let before = desk.look(&window).ok().and_then(|view| open_chat(app, &view, &desk.title(&window)));
        let mut way = None;
        let all = wanted.clone();
        let mut end = pass(desk, db, app, &window, wanted, &mut way, follow);
        // It shows no list behind other windows, not even when it thinks it can be seen
        let has_list = |view: View| list(app, &view).is_some_and(|l| !l.entries.is_empty());
        if end.is_err() && desk.look(&window).is_ok_and(|view| !has_list(view)) {
            end = Ok(End::Stuck(all));
        }
        if let Some(before) = before
            && !desk.user_is_back()
        {
            let _ = go_back(desk, app, &window, &before, &mut way);
        }
        desk.put_back(&window);
        match end? {
            End::Stuck(left) | End::Deep(left) if desk.may_raise() => wanted = left,
            end => return Ok(end),
        }
    }
    if !desk.may_raise() {
        return Ok(End::Stuck(wanted));
    }
    if !desk.raise(&window) {
        bail!("{} did not come to the front. Click on it, then try again", app.name);
    }
    let end = pass(desk, db, app, &window, wanted, &mut None, follow);
    desk.put_back(&window);
    end
}

/// The parts of a chat in the list that may open it without the mouse. Which one does depends on the app. Never a button
/// that stands in it, like the one to close the chat.
fn ways(view: &View, entry: &Entry) -> Vec<usize> {
    const MOST: usize = 6;
    let whole = view.whole(entry.at);
    let inside = whole.start + 1..whole.end;
    let buttons = view.all(inside.clone(), |n| n.kind == Kind::Button);
    let is_wide = |i: &usize| view.0[*i].area.width() * 2 > entry.area.width();
    let is_free = |i: &usize| !buttons.iter().any(|b| view.whole(*b).contains(i));
    // The innermost part is the one that listens. Those around it often say they can be pressed, and do nothing.
    let mut ways: Vec<usize> = std::iter::once(entry.at).chain(inside.filter(is_wide).filter(is_free)).take(MOST).collect();
    ways.reverse();
    ways
}

/// Opens a chat without the mouse and waits for it. The way that worked for the last one comes first.
fn press_chat(
    desk: &dyn Desk,
    app: &App,
    window: &Window,
    entry: &Entry,
    before: Option<&Open>,
    way: &mut Option<usize>,
) -> Result<Came> {
    const MOST: usize = 6;
    let last = *way;
    for turn in last.into_iter().chain((0..MOST).filter(|t| Some(*t) != last)) {
        let view = desk.look(window)?;
        let now = list(app, &view).and_then(|l| l.entries.into_iter().find(|e| is_same(e, entry)));
        let Some(now) = now else { return Ok(Came::Nothing) };
        let Some(at) = ways(&view, &now).get(turn).copied() else { continue };
        if !desk.pick(at) {
            continue;
        }
        let came = wait_for(desk, app, window, entry, before)?;
        if came != Came::Nothing {
            *way = Some(turn);
            return Ok(came);
        }
        if desk.user_is_back() {
            break;
        }
    }
    Ok(Came::Nothing)
}

/// Opens the chat again that was open before, so the user finds the app the way they left it.
fn go_back(desk: &dyn Desk, app: &App, window: &Window, before: &Open, way: &mut Option<usize>) -> Result<()> {
    const MOST: usize = 4;
    let is_before = |o: &Open| if o.talk.id.is_empty() { o.talk.title == before.talk.title } else { o.talk.id == before.talk.id };
    let now = open_chat(app, &desk.look(window)?, &desk.title(window));
    let is_there = now.as_ref().is_some_and(is_before);
    let mut walk = Walk::start(desk, app, window)?;
    for _ in 0..MOST {
        if is_there {
            break;
        }
        let is_it = |e: &&Entry| if before.talk.id.is_empty() { e.title == before.talk.title } else { e.id == before.talk.id };
        if let Some(entry) = walk.visible().iter().find(is_it) {
            press_chat(desk, app, window, entry, now.as_ref(), way)?;
            Walk::start(desk, app, window)?;
            break;
        }
        if !walk.further()? {
            break;
        }
    }
    Ok(())
}

/// What a chat is remembered by in the list of an app.
fn key(entry: &Entry) -> String {
    if entry.id.is_empty() { entry.title.clone() } else { entry.id.clone() }
}

fn is_it(entry: &Entry, key: &str) -> bool {
    !entry.id.is_empty() && entry.id == key || is_same_title(&entry.title, key)
}

/// Whether two looks at a list show the same chat. Titles can be shared.
fn is_same(a: &Entry, b: &Entry) -> bool {
    let text = |e: &Entry| e.newest.as_ref().map(|m| m.text.clone());
    if !a.id.is_empty() || !b.id.is_empty() {
        return a.id == b.id;
    }
    a.title == b.title && a.last == b.last && text(a) == text(b)
}

fn pass(
    desk: &dyn Desk,
    db: &Db,
    app: &App,
    window: &Window,
    wanted: Vec<String>,
    way: &mut Option<usize>,
    follow: &mut dyn Follow,
) -> Result<End> {
    /// After so many chats in a row that gave nothing something is wrong
    const MOST_MISSED: usize = 3;
    /// Once others could be read it takes more to give up
    const MOST_MISSED_LATER: usize = 8;
    let mut left: Vec<String> = wanted;
    let mut deep: Vec<String> = Vec::new();
    let mut opened: Vec<Entry> = Vec::new();
    let mut works = false;
    let mut missed: Vec<String> = Vec::new();
    let mut is_second = false;
    let mut walk = Walk::start(desk, app, window)?;
    loop {
        for seen in walk.visible() {
            let Some(place) = left.iter().position(|t| is_it(&seen, t)) else { continue };
            if opened.iter().any(|e| is_same(e, &seen)) {
                continue;
            }
            if desk.user_is_back() || follow.is_stopped() {
                return Ok(End::Left(left));
            }
            // The view can be older than the last click. Something new may have come in since, and moved the list.
            let view = desk.look(window)?;
            let entries = list(app, &view).map(|l| l.entries).unwrap_or_default();
            let Some(entry) = entries.iter().find(|e| is_same(e, &seen)).filter(|e| walk.is_visible(e)).cloned() else {
                continue;
            };
            if entry.unread && !follow.may_open_unread() {
                // Opening it would tell the others that it was read. It is read after the user opened it.
                follow.unread(&key(&entry));
                left.remove(place);
                opened.push(entry);
                continue;
            }
            if is_known(db, app, &entries, &entry)? {
                follow.chat(&entry.title, 0);
                follow.read(&key(&entry));
                left.remove(place);
                opened.push(entry);
                continue;
            }
            let named = |t: &&String| is_it(&entry, t);
            let shown = entries.iter().filter(|e| e.title == entry.title).count().max(left.iter().filter(named).count());
            let before = open_chat(app, &view, &desk.title(window));
            let name = left.remove(place);
            opened.push(entry.clone());
            let mut came = if desk.is_behind() {
                let mut came = press_chat(desk, app, window, &entry, before.as_ref(), way)?;
                if came == Came::Nothing && !desk.user_is_back() && !follow.is_stopped() && desk.insist(window) {
                    desk.wait(Duration::from_millis(1500));
                    came = press_chat(desk, app, window, &entry, before.as_ref(), way)?;
                }
                if came == Came::Nothing {
                    left.insert(place.min(left.len()), name);
                    let is_over = desk.user_is_back() || follow.is_stopped();
                    return Ok(if is_over { End::Left(left) } else { End::Stuck(left) });
                }
                came
            } else {
                desk.click(free_spot(&view, &entry));
                wait_for(desk, app, window, &entry, before.as_ref())?
            };
            // The first click can get lost, like when the window just came to the front
            if came == Came::Nothing && !desk.user_is_back() && !follow.is_stopped() {
                let view = desk.look(window)?;
                let again = list(app, &view).and_then(|l| l.entries.into_iter().find(|e| is_same(e, &entry)));
                let may = |e: &Entry| walk.is_visible(e) && (!e.unread || follow.may_open_unread());
                if let Some(again) = again.filter(may) {
                    desk.click(free_spot(&view, &again));
                    came = wait_for(desk, app, window, &entry, before.as_ref())?;
                }
            }
            let found = if came == Came::Chat {
                // Slack opens a chat where it was left, and what is newer than that would be missed
                if entry.unread || app.name == "Slack" {
                    go_to_end(desk, app, window)?;
                }
                let found = read_open(desk, db, app, window, entry.quiet, shown, follow)?;
                if found.is_none() {
                    left.insert(place.min(left.len()), name);
                    return Ok(End::Left(left));
                }
                found
            } else {
                None
            };
            if let Some(Read { new, any: true, is_whole }) = found {
                works = true;
                missed.clear();
                if !is_whole {
                    deep.push(name);
                    continue;
                }
                follow.chat(&entry.title, new);
                follow.read(&key(&entry));
                continue;
            }
            // It is open, and there are only calls or people who joined. That is no fault as soon as others could be read.
            missed.push(entry.title.clone());
            if came == Came::Empty && works {
                follow.chat(&entry.title, 0);
                follow.read(&key(&entry));
            } else {
                follow.missed(&entry.title);
            }
            if missed.len() >= if works { MOST_MISSED_LATER } else { MOST_MISSED } {
                bail!("{}", nothing_in(&missed, app, works));
            }
        }
        if left.is_empty() {
            break;
        }
        if !walk.further()? {
            // A new message can move a chat to where the walk was already
            if is_second || opened.is_empty() {
                left.iter().for_each(|_| follow.gone());
                break;
            }
            is_second = true;
            walk = Walk::start(desk, app, window)?;
        }
        if desk.user_is_back() || follow.is_stopped() {
            return Ok(End::Left(left));
        }
    }
    if !works && !missed.is_empty() {
        bail!("{}", nothing_in(&missed, app, false));
    }
    Ok(if deep.is_empty() { End::Done } else { End::Deep(deep) })
}

/// If nothing came since the chat was read, so there is no reason to open it.
fn is_known(db: &Db, app: &App, all: &[Entry], entry: &Entry) -> Result<bool> {
    let is_alone = || all.iter().filter(|e| e.title == entry.title).count() < 2;
    if entry.last == 0 || entry.id.is_empty() && !(is_alone() && !db.is_shared_title(app.name, &entry.title)?) {
        return Ok(false);
    }
    let talk = Talk { id: entry.id.clone(), title: entry.title.clone(), app: app.name.into(), direct: !entry.is_group, ..Default::default() };
    if !db.has_chat(&talk)? {
        return Ok(false);
    }
    let seen = db.seen(&talk)?;
    Ok(seen > 0 && is_older(entry.last, seen, db.looked(&talk)?))
}

/// If what the list says is surely not newer than what was seen. For older chats it only says the day, and more can have
/// come on that day after it was looked at.
fn is_older(last: i64, seen: i64, looked: i64) -> bool {
    let local = |time: i64| chrono::DateTime::from_timestamp_millis(time).map(|t| t.with_timezone(&chrono::Local).naive_local());
    let (Some(last), Some(seen), Some(looked)) = (local(last), local(seen), local(looked)) else { return false };
    let is_day = last.time() == chrono::NaiveTime::MIN;
    if is_day { last.date() < seen.date().max(looked.date()) } else { last <= seen }
}

/// Why it stopped.
fn nothing_in(missed: &[String], app: &App, works: bool) -> String {
    let names = match missed {
        [one] => one.clone(),
        [first, second, rest @ ..] if rest.len() > 1 => format!("{first}, {second} and {} others", rest.len()),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    };
    let end = if works { "What I read before that is saved" } else { "If they are empty, untick them and try again" };
    format!("I opened {names} in {} but couldn't read anything there, so I stopped. {end}", app.name)
}

/// Walks down the list of chats, which only holds what is near the visible part.
struct Walk<'a> {
    desk: &'a dyn Desk,
    app: &'a App,
    window: &'a Window,
    entries: Vec<Entry>,
    /// Where the list starts and ends on the screen
    top: i32,
    bottom: i32,
    middle: (i32, i32),
    /// How far one step goes
    notches: i32,
}

impl<'a> Walk<'a> {
    fn start(desk: &'a dyn Desk, app: &'a App, window: &'a Window) -> Result<Self> {
        let nothing = || {
            format!("I couldn't see a list of chats in {}. Make its window bigger and check that you are signed in", app.name)
        };
        // An app that was just opened takes a while until its list is there
        let mut view = desk.look(window)?;
        for turn in 0..40 {
            if list(app, &view).is_some_and(|l| !l.entries.is_empty()) {
                break;
            }
            // Some keep the list to themselves for as long as nobody can see it
            if turn == 4 {
                desk.insist(window);
            }
            desk.wait(Duration::from_millis(500));
            view = desk.look(window)?;
        }
        let page = view.page();
        let first = list(app, &view).with_context(nothing)?;
        let near = first.entries.iter().map(|e| e.area).find(|a| a.top > page.top && a.bottom < page.bottom);
        let middle = (near.unwrap_or(first.area).middle().0, (page.top + page.bottom) / 2);
        // However far the wheel turns, a long list only goes up by a part of it
        const LONGEST: usize = 60;
        let mut now = first;
        for _ in 0..LONGEST {
            let before = places(&now.entries);
            scroll_list(desk, &now.entries, middle, 300);
            desk.wait(Duration::from_millis(300));
            now = list(app, &desk.look(window)?).with_context(nothing)?;
            for _ in 0..5 {
                desk.wait(Duration::from_millis(150));
                let next = list(app, &desk.look(window)?).with_context(nothing)?;
                let is_still = places(&now.entries) == places(&next.entries);
                now = next;
                if is_still {
                    break;
                }
            }
            if places(&now.entries) == before || desk.user_is_back() {
                break;
            }
        }
        let top = now.entries.iter().map(|e| e.area.top).filter(|t| *t > page.top).min().unwrap_or(now.area.top);
        let notches = ((page.bottom - top) / 100 - 1).max(1);
        Ok(Self { desk, app, window, entries: now.entries, top, bottom: page.bottom, middle, notches })
    }

    fn visible(&self) -> Vec<Entry> {
        self.entries.iter().filter(|e| self.is_visible(e)).cloned().collect()
    }

    fn is_visible(&self, entry: &Entry) -> bool {
        // Without the mouse a chat can also be opened while it is out of sight
        if self.desk.is_behind() {
            return !entry.area.is_empty();
        }
        !entry.is_hidden && entry.area.top >= self.top - 4 && entry.area.middle().1 < self.bottom - 6
    }

    /// Looks until the list moved and stands still again. A slow computer takes a while to tell. False if it stays as
    /// it was.
    fn settle(&mut self, before: &[Entry]) -> Result<bool> {
        const MOST: usize = 12;
        let old = places(before);
        let mut last = None;
        for turn in 0..MOST {
            self.desk.wait(Duration::from_millis(250));
            let view = self.desk.look(self.window)?;
            self.entries = list(self.app, &view).map(|l| l.entries).unwrap_or_default();
            let now = places(&self.visible());
            if now.is_empty() || now == old {
                if turn >= 5 && now == old {
                    return Ok(false);
                }
                continue;
            }
            if last.as_ref() == Some(&now) {
                return Ok(true);
            }
            last = Some(now);
        }
        Ok(last.is_some())
    }

    /// Goes on by one screen. False at the end of the list.
    fn further(&mut self) -> Result<bool> {
        if self.desk.is_behind() {
            // What was seen before the last chats were read is not there any more
            self.entries = list(self.app, &self.desk.look(self.window)?).map(|l| l.entries).unwrap_or_default();
            let before = self.visible();
            scroll_list(self.desk, &self.entries, self.middle, -self.notches);
            self.settle(&before)?;
            return Ok(self.visible().iter().any(|e| !before.iter().any(|b| is_same(b, e))));
        }
        let before = self.visible();
        for _ in 0..3 {
            self.desk.scroll(self.middle, -self.notches);
            if !self.settle(&before)? {
                return Ok(false);
            }
            let now = self.visible();
            // Without one that was there before, some in between were jumped over
            let is_joined = before.is_empty() || now.iter().any(|e| before.iter().any(|b| is_same(b, e)));
            if is_joined || self.notches == 1 {
                if now.iter().any(|e| !before.iter().any(|b| is_same(b, e))) {
                    return Ok(true);
                }
                // It only went on by a bit
                continue;
            }
            self.desk.scroll(self.middle, self.notches);
            self.settle(&now)?;
            self.notches = (self.notches / 2).max(1);
        }
        self.desk.scroll(self.middle, -self.notches);
        self.settle(&before)?;
        Ok(self.visible().iter().any(|e| !before.iter().any(|b| is_same(b, e))))
    }
}

/// Scrolls the list of chats. The wheel only works in front, so behind other windows the first or the last chat it has is
/// brought into sight. Those next to it come along.
fn scroll_list(desk: &dyn Desk, entries: &[Entry], middle: (i32, i32), notches: i32) {
    if !desk.is_behind() {
        desk.scroll(middle, notches);
        return;
    }
    let up = entries.iter().min_by_key(|e| e.area.top);
    let down = entries.iter().max_by_key(|e| e.area.top);
    if let Some(end) = if notches > 0 { up } else { down } {
        desk.show(end.at);
    }
}

/// The highest or the lowest part of the messages, to bring it into sight.
fn end_of(view: &View, open: &Open, highest: bool) -> Option<usize> {
    let is_message = |i: &usize| {
        let n = &view.0[*i];
        matches!(n.kind, Kind::Row | Kind::Text)
            && !n.area.is_empty()
            && n.area.left >= open.area.left
            && n.area.right <= open.area.right
            && n.area.top >= open.top - 4
    };
    let mut parts = (0..view.0.len()).filter(is_message);
    if highest { parts.min_by_key(|i| view.0[*i].area.top) } else { parts.by_ref().max_by_key(|i| view.0[*i].area.bottom) }
}

/// Where to click on a chat. A button can float over the list, like "Unread mentions" in Slack.
fn free_spot(view: &View, entry: &Entry) -> (i32, i32) {
    let area = entry.area;
    let (middle, y) = area.middle();
    let own = view.whole(entry.at);
    let is_covered = |x: i32| {
        view.0.iter().enumerate().any(|(i, n)| {
            let a = n.area;
            n.kind == Kind::Button
                && !n.is_hidden
                && !own.contains(&i)
                && !view.whole(i).contains(&entry.at)
                && (a.left..=a.right).contains(&x)
                && (a.top..=a.bottom).contains(&y)
        })
    };
    let spots = [middle, area.left + area.width() / 8, area.right - area.width() / 8];
    (spots.into_iter().find(|x| !is_covered(*x)).unwrap_or(middle), y)
}

/// An unread chat opens where the user stopped reading, so it goes down to the newest message first.
fn go_to_end(desk: &dyn Desk, app: &App, window: &Window) -> Result<()> {
    let mut last = None;
    let mut still = 0;
    for _ in 0..20 {
        let view = desk.look(window)?;
        let Some(open) = open_chat(app, &view, &desk.title(window)) else { break };
        let end = open.messages.last().map(|m| (m.time, m.text.clone()));
        still = if last.as_ref() == Some(&end) { still + 1 } else { 0 };
        if still >= 2 || desk.user_is_back() {
            break;
        }
        last = Some(end);
        if desk.is_behind() {
            let _ = end_of(&view, &open, false).is_some_and(|at| desk.show(at));
        } else {
            desk.scroll(open.area.middle(), -60);
        }
        desk.wait(Duration::from_millis(400));
    }
    Ok(())
}

/// What stands where, to see if a list moved.
fn places(entries: &[Entry]) -> Vec<(String, i32)> {
    entries.iter().map(|e| (key(e), e.area.top)).collect()
}

/// What came up after a click on a chat.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Came {
    Chat,
    /// The chat, but without a message in it
    Empty,
    Nothing,
}

fn wait_for(
    desk: &dyn Desk,
    app: &App,
    window: &Window,
    entry: &Entry,
    before: Option<&Open>,
) -> Result<Came> {
    /// It is there by then, or it has another name than in the list
    const SOON: usize = 6;
    let mut came = Came::Nothing;
    for turn in 0..22 {
        desk.wait(Duration::from_millis(300));
        let view = desk.look(window)?;
        let Some(open) = open_chat(app, &view, &desk.title(window)) else { continue };
        let is_other = before.is_none_or(|b| open.talk.title != b.talk.title);
        let is_named = match (open.talk.id.is_empty(), entry.id.is_empty()) {
            (false, false) => open.talk.id == entry.id,
            _ => {
                let is_marked = !entry.id.is_empty() && marked::picked(app.name, &view).as_ref() == Some(&entry.id);
                is_same_title(&open.talk.title, &entry.title) || is_marked && is_other
            }
        };
        // Two chats can share a title, then it has to show something else than before the click
        let ends = |o: &Open| o.messages.last().map(|m| (m.time, m.text.clone()));
        let is_old = before.is_some_and(|b| b.talk.title == open.talk.title && ends(b) == ends(&open));
        // Slack can show the new name over the old messages for as long as nobody sees its window. They would be saved
        // as if someone else had written them.
        if is_other && before.is_some_and(|b| is_left_over(&open.messages, &b.messages)) {
            continue;
        }
        // Some lists shorten the name. A chat that was not open before the click is the right one too.
        let is_new = turn > SOON && is_other;
        if !(is_named && (!is_old || turn > SOON) || is_new) {
            continue;
        }
        if !open.messages.is_empty() {
            return Ok(Came::Chat);
        }
        came = Came::Empty;
        if turn > SOON * 2 {
            break;
        }
    }
    Ok(came)
}

/// If these are nothing but messages of the chat that was open before.
fn is_left_over(shown: &[crate::messages::Message], before: &[crate::messages::Message]) -> bool {
    !shown.is_empty() && shown.iter().all(|m| before.iter().any(|b| (b.time, &b.text) == (m.time, &m.text)))
}

/// What reading a chat gave.
struct Read {
    new: usize,
    /// If there were any messages at all
    any: bool,
    /// If it got as far back as it should
    is_whole: bool,
}

/// Reads the open chat upwards until it meets what is known. Nothing if it had to stop.
fn read_open(
    desk: &dyn Desk,
    db: &Db,
    app: &App,
    window: &Window,
    quiet: bool,
    shown: usize,
    follow: &mut dyn Follow,
) -> Result<Option<Read>> {
    /// Photos are only there while they are in sight, so for the newest ones it goes slower
    const MOST_STEPS: usize = 24;
    const PATIENCE: u64 = 14;
    /// Without a paid plan Slack hides what is older, and looks as if it still loads
    const SLACK_KEEPS: i64 = 89 * DAY;
    const RECENT: i64 = 14 * DAY;
    let mut new = 0;
    let mut newest = 0;
    let mut stuck = 0;
    let mut steps = 0;
    let mut loads = !desk.is_behind() || loads_behind(window);
    let mut is_whole = true;
    let mut first: Option<(i64, usize)> = None;
    let now = chrono::Utc::now().timestamp_millis();
    let mut talk: Option<Talk> = None;
    let today = now;
    let mut seen = 0;
    for _ in 0..MOST_SCROLLS + MOST_STEPS {
        let view = desk.look(window)?;
        let Some(mut open) = open_chat(app, &view, &desk.title(window)) else { break };
        open.talk.quiet |= quiet;
        if let Some(talk) = &talk {
            // Someone else's chat came up
            if talk.title != open.talk.title {
                break;
            }
            open.talk.id.clone_from(&talk.id);
        } else {
            if !db.tell_apart(&mut open.talk, &open.messages, shown)? {
                return Ok(Some(Read { new: 0, any: true, is_whole: true }));
            }
            db.saw_user(app.name, &open.user)?;
            seen = db.seen(&open.talk)?;
            talk = Some(open.talk.clone());
        }
        let kept = db.keep_all(&open.talk, &open.messages)?;
        new += kept.new;
        copy_photos(desk, db, app, window, &open, &kept)?;
        newest = open.messages.iter().map(|m| m.time).max().unwrap_or(0).max(newest);
        let Some(oldest) = open.messages.first().map(|m| m.time) else { break };
        // The next photo over what can be seen
        let is_over = |m: &&crate::messages::Message| {
            m.time > now - RECENT && m.photo.is_some_and(|p| p.top < open.area.top)
        };
        let over = kept.without_photo.iter().map(|(i, _)| &open.messages[*i]).filter(is_over);
        let photo = over.filter_map(|m| m.photo).max_by_key(|p| p.top);
        let has_photo = photo.is_some();
        let height = open.area.height();
        let notches = if has_photo && steps < MOST_STEPS {
            steps += 1;
            (height / 200).max(2)
        } else {
            let is_enough = open.messages.len() >= MOST_MESSAGES || oldest < now - FAR_BACK;
            if is_enough || seen > 0 && oldest <= seen {
                break;
            }
            let now = (oldest, open.messages.len());
            // Far up an app forgets what is below, so only something older counts
            let is_older = first.is_none_or(|f| oldest < f.0 || oldest == f.0 && now.1 > f.1);
            if !is_older {
                stuck += 1;
                // Nothing older comes, so this is where the chat starts. Behind other windows an app takes its time, and
                // as long as it says that more is on its way it is worth the wait.
                if stuck > if desk.is_behind() && is_loading(&view) && oldest > today - SLACK_KEEPS { PATIENCE } else { 3 } {
                    // Slack shows when there is more, so without that this is where the chat starts
                    is_whole = loads || app.name == "Slack" && (!is_loading(&view) || oldest <= today - SLACK_KEEPS);
                    break;
                }
            } else {
                loads |= first.is_some_and(|f| now.0 < f.0);
                stuck = 0;
            }
            if is_older {
                first = Some(now);
            }
            // Apps empty what is far away, so it goes on where the oldest message can still be seen after it
            ((open.area.top - open.top + height * 3 / 4) / 100).clamp(3, 30)
        };
        if desk.user_is_back() || follow.is_stopped() {
            return Ok(None);
        }
        if desk.is_behind() {
            let photo = photo.filter(|_| stuck == 0).and_then(|p| view.0.iter().position(|n| n.area == p));
            // At the top nothing moves any more, and only what moves loads more. So it goes down and up again.
            let is_up = loads_behind(window) || stuck % 2 == 0;
            let _ = photo.or_else(|| end_of(&view, &open, is_up)).is_some_and(|at| desk.show(at));
            // The picture has to stand still before it is taken
            desk.wait(Duration::from_millis(if photo.is_some() { 700 } else { 0 }));
        } else {
            desk.scroll(open.area.middle(), notches);
        }
        desk.wait(Duration::from_millis(350 + 250 * stuck.min(4)));
    }
    if let Some(talk) = talk.filter(|_| is_whole) {
        db.set_seen(&talk, newest)?;
    }
    Ok(Some(Read { new, any: newest > 0, is_whole }))
}

/// Keeps the photos that can be seen in full, the way the window shows them. What moved in the meantime is left out,
/// because it could be another one.
fn copy_photos(desk: &dyn Desk, db: &Db, app: &App, window: &Window, open: &Open, kept: &Kept) -> Result<()> {
    let is_in = |a: &Area| !a.is_empty() && a.top >= open.area.top && a.bottom <= open.area.bottom;
    let wanted: Vec<(&crate::messages::Message, &String, Area)> = kept
        .without_photo
        .iter()
        .map(|(i, name)| (&open.messages[*i], name))
        .filter_map(|(m, name)| Some((m, name, m.photo.filter(is_in)?)))
        .collect();
    if wanted.is_empty() {
        return Ok(());
    }
    let copies = desk.copy(window, &wanted.iter().map(|w| w.2).collect::<Vec<_>>(), true);
    if copies.iter().all(Option::is_none) {
        return Ok(());
    }
    let view = desk.look(window)?;
    let Some(after) = open_chat(app, &view, &desk.title(window)) else { return Ok(()) };
    if after.talk.title != open.talk.title {
        return Ok(());
    }
    for ((message, name, area), copy) in wanted.into_iter().zip(copies) {
        let is_still = |m: &&crate::messages::Message| {
            m.photo == Some(area) && m.text == message.text && m.sender == message.sender && m.id == message.id
        };
        if let Some(jpeg) = copy.filter(|_| after.messages.iter().any(|m| is_still(&m))) {
            db.keep_photo(&kept.chat, name, &jpeg)?;
        }
    }
    Ok(())
}

/// Keeps the small pictures in the list, for the chats that have none yet.
fn copy_faces(desk: &dyn Desk, db: &Db, app: &App, window: &Window, view: &View, all: &List) -> Result<()> {
    const MOST: usize = 12;
    let page = view.page();
    // The top of the list is under the search box as soon as it is scrolled
    if all.area.top <= page.top {
        return Ok(());
    }
    let mut wanted: Vec<(&Entry, Area)> = Vec::new();
    for entry in all.entries.iter().filter(|e| !e.is_hidden && e.area.bottom < page.bottom) {
        if let Some(face) = entry.face
            && wanted.len() < MOST
            && db.is_faceless(app.name, &entry.title)?
        {
            wanted.push((entry, face));
        }
    }
    if wanted.is_empty() {
        return Ok(());
    }
    let copies = desk.copy(window, &wanted.iter().map(|w| w.1).collect::<Vec<_>>(), false);
    let after = list(app, &desk.look(window)?).map(|l| l.entries).unwrap_or_default();
    for ((entry, face), copy) in wanted.into_iter().zip(copies) {
        if let Some(jpeg) = copy.filter(|_| after.iter().any(|e| e.title == entry.title && e.face == Some(face))) {
            db.keep_face(app.name, &entry.title, &jpeg)?;
        }
    }
    Ok(())
}

/// The words that can be told apart in a picture.
fn long_words(text: &str) -> Vec<String> {
    let words = text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 3 && w.bytes().all(|b| b.is_ascii_alphabetic()));
    words.map(str::to_lowercase).collect()
}

fn lines_of(view: &View) -> Vec<(String, Area)> {
    let is_line = |n: &&super::node::Node| {
        n.kind == Kind::Text && !n.is_hidden && !n.area.is_empty() && n.area.height() < 32 && !long_words(&n.name).is_empty()
    };
    view.0.iter().filter(is_line).map(|n| (n.name.clone(), n.area)).collect()
}

/// Windows says what stands in a window before that is painted, and a covered window can show the old chat for long. So the
/// text around the photos is read in the picture, and has to be there and in its place.
fn is_painted(
    picture: &image::RgbaImage,
    photos: &[Area],
    lines: &[(String, Area)],
    to_picture: impl Fn(&Area) -> Area,
) -> bool {
    const NEAR: usize = 14;
    let Some(left) = photos.iter().map(|p| p.left).min() else { return false };
    let far = |a: &Area| photos.iter().map(|p| (p.middle().1 - a.middle().1).abs()).min().unwrap_or(i32::MAX);
    let from = beside_list(left, lines);
    let mut near: Vec<&(String, Area)> = lines.iter().filter(|(_, a)| a.left > from).collect();
    near.sort_by_key(|(_, a)| far(a));
    near.truncate(NEAR);
    let places: Vec<(Vec<String>, Area)> = near.iter().map(|(t, a)| (long_words(t), to_picture(a))).collect();
    let edge = |of: fn(&Area) -> i32| places.iter().map(move |(_, a)| of(a));
    let (Some(x), Some(y), Some(right), Some(bottom)) =
        (edge(|a| a.left).min(), edge(|a| a.top).min(), edge(|a| a.right).max(), edge(|a| a.bottom).max())
    else {
        return false;
    };
    let (x, y) = ((x - 12).max(0) as u32, (y - 12).max(0) as u32);
    let (right, bottom) = ((right + 12).max(0) as u32, (bottom + 12).max(0) as u32);
    let (right, bottom) = (right.min(picture.width()), bottom.min(picture.height()));
    if right <= x || bottom <= y {
        return false;
    }
    let part = image::DynamicImage::ImageRgba8(image::imageops::crop_imm(picture, x, y, right - x, bottom - y).to_image());
    let scale = crate::ocr::enlarged(&part);
    let Ok(read) = crate::ocr::read(&part) else { return false };
    let seen: Vec<(Vec<String>, f32)> = read.iter().map(|p| (long_words(&p.text), p.y / scale + y as f32)).collect();
    is_in_place(&places, &seen)
}

/// Where the messages start. The list of chats left of them is painted on its own, and cuts its lines off. Photos of the
/// user stand on the right, with a lot of the chat left of them.
fn beside_list(photo: i32, lines: &[(String, Area)]) -> i32 {
    let right = lines.iter().map(|(_, a)| a.right).max().unwrap_or(photo);
    (photo - 50).min(right * 2 / 5)
}

/// At least half of the lines have to be where they belong, give or take half a line.
fn is_in_place(places: &[(Vec<String>, Area)], seen: &[(Vec<String>, f32)]) -> bool {
    let is_there = |(words, area): &&(Vec<String>, Area)| {
        let (middle, most) = (area.middle().1 as f32, (area.height() as f32 * 0.6).max(8.0));
        seen.iter().any(|(read, y)| (y - middle).abs() <= most && words.iter().any(|w| read.contains(w)))
    };
    !places.is_empty() && places.iter().filter(is_there).count() * 2 >= places.len()
}

/// A part of a picture as a JPEG. Nothing if it is blank, or blurry while a sharp one is wanted.
fn cut_out(picture: &image::RgbaImage, (left, top): (i32, i32), (width, height): (u32, u32), sharp: bool) -> Option<Vec<u8>> {
    let (left, top) = (u32::try_from(left).ok()?, u32::try_from(top).ok()?);
    if width < 16 || height < 16 || left + width > picture.width() || top + height > picture.height() {
        return None;
    }
    let part = image::imageops::crop_imm(picture, left, top, width, height).to_image();
    let grey = image::imageops::grayscale(&part);
    let at = |x: u32, y: u32| f64::from(grey.get_pixel(x, y).0[0]);
    let spread = |values: &mut dyn Iterator<Item = f64>| {
        let (mut count, mut sum, mut squares) = (0.0, 0.0, 0.0);
        for value in values {
            count += 1.0;
            sum += value;
            squares += value * value;
        }
        squares / count - (sum / count) * (sum / count)
    };
    // One colour is what a window shows that could not be copied
    if spread(&mut grey.pixels().map(|p| f64::from(p.0[0]))) < 4.0 {
        return None;
    }
    // How much a pixel differs from those around it. The middle is enough, where no button or time stands.
    let middle = (height / 4..height * 3 / 4).flat_map(|y| (width / 4..width * 3 / 4).map(move |x| (x, y)));
    let mut edges = middle.map(|(x, y)| 4.0 * at(x, y) - at(x - 1, y) - at(x + 1, y) - at(x, y - 1) - at(x, y + 1));
    if sharp && spread(&mut edges) < 6.0 {
        return None;
    }
    let mut jpeg = Vec::new();
    let part = image::DynamicImage::ImageRgba8(part).to_rgb8();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 86).encode_image(&part).ok()?;
    Some(jpeg)
}

/// Mails are read one after the other with the button for the next older one, which needs no mouse.
fn read_mails(desk: &dyn Desk, db: &Db, app: &App, follow: &mut dyn Follow) -> Result<()> {
    let lost = || format!("Keep {} open in front of your other tabs, then try again", app.name);
    let mut window = desk.window(app).with_context(lost)?;
    let mut view = desk.look(&window)?;
    let mut waited = 0;
    while open_chat(app, &view, &window.title).is_none() {
        // Only mails that were read already, so none is marked as read by this
        if let Some(entry) = list(app, &view).and_then(|l| l.entries.into_iter().find(|e| !e.unread)) {
            let inside = view.find(entry.at + 1..view.whole(entry.at).end, |n| n.kind == Kind::Link);
            let _ = inside.is_some_and(|i| desk.press(i)) || desk.press(entry.at);
        }
        waited += 1;
        if waited > 25 || follow.is_stopped() {
            bail!("I couldn't open your mails. Check that you are signed in to {}", app.name);
        }
        desk.wait(Duration::from_millis(700));
        window = desk.window(app).with_context(lost)?;
        view = desk.look(&window)?;
    }
    let year = chrono::Utc::now().timestamp_millis() - 365 * DAY;
    let mut known = 0;
    for _ in 0..MOST_MAILS {
        let Some(open) = open_chat(app, &view, &window.title) else { break };
        let new = db.keep(&open.talk, &open.messages)?;
        follow.chat(&open.talk.title, new);
        known = if new == 0 { known + 1 } else { 0 };
        let is_old = open.messages.iter().map(|m| m.time).max().is_some_and(|t| t < year);
        if known >= 8 || is_old || follow.is_stopped() {
            break;
        }
        let Some(older) = mail::older(&view) else { break };
        if !desk.press(older) {
            break;
        }
        let mut is_next = false;
        for _ in 0..20 {
            desk.wait(Duration::from_millis(250));
            window = desk.window(app).with_context(lost)?;
            view = desk.look(&window)?;
            if open_chat(app, &view, &window.title).is_some_and(|o| o.talk.id != open.talk.id && !o.messages.is_empty())
            {
                is_next = true;
                break;
            }
        }
        if !is_next {
            break;
        }
    }
    Ok(())
}

/// New mails, also those the user did not read yet. They are marked as unread again right after, and nobody else can
/// see that a mail was opened. Only while the user is away and the inbox is what the page shows.
fn read_inbox(
    desk: &dyn Desk,
    db: &Db,
    app: &App,
    rows: &mut Vec<String>,
    may_open_unread: &mut bool,
    follow: &mut dyn Follow,
) -> Result<()> {
    const MOST: usize = 25;
    let lost = || format!("Keep {} open in front of your other tabs, then try again", app.name);
    for _ in 0..MOST {
        let window = desk.window(app).with_context(lost)?;
        let view = desk.look(&window)?;
        if open_chat(app, &view, &window.title).is_some() {
            return Ok(());
        }
        let Some(list) = list(app, &view) else { return Ok(()) };
        let new = |e: &&Entry| !rows.contains(&row(&view, e)) && (!e.unread || *may_open_unread);
        let Some(entry) = list.entries.iter().take(MOST).find(new) else { return Ok(()) };
        if desk.user_is_back() || follow.is_stopped() {
            return Ok(());
        }
        rows.push(row(&view, entry));
        let inside = view.find(entry.at + 1..view.whole(entry.at).end, |n| n.kind == Kind::Link);
        if !(inside.is_some_and(|i| desk.press(i)) || desk.press(entry.at)) {
            continue;
        }
        let Some((view, open)) = opened(desk, app)? else { return Ok(()) };
        let new = db.keep(&open.talk, &open.messages)?;
        follow.chat(&open.talk.title, new);
        // This one goes back to the inbox by itself
        let back = if entry.unread { mail::mark_unread(&view) } else { mail::back(&view) };
        if entry.unread && back.is_none() {
            *may_open_unread = false;
        }
        let Some(back) = back.or_else(|| mail::back(&view)) else { return Ok(()) };
        desk.press(back);
        for _ in 0..20 {
            desk.wait(Duration::from_millis(250));
            let window = desk.window(app).with_context(lost)?;
            let view = desk.look(&window)?;
            if open_chat(app, &view, &window.title).is_none() && self::list(app, &view).is_some() {
                break;
            }
        }
    }
    Ok(())
}

/// What a row of the inbox says, to know it again. It changes when something new comes in.
fn row(view: &View, entry: &Entry) -> String {
    let text = view.text(view.whole(entry.at));
    // The time turns into a day tomorrow, and that is no new mail
    bare(&format!("{}{}", entry.title, text.lines().filter(|l| l.len() > 24).collect::<String>()))
}

fn opened(desk: &dyn Desk, app: &App) -> Result<Option<(View, Open)>> {
    for _ in 0..24 {
        desk.wait(Duration::from_millis(250));
        let Some(window) = desk.window(app) else { continue };
        let view = desk.look(&window)?;
        if let Some(open) = open_chat(app, &view, &window.title).filter(|o| !o.messages.is_empty()) {
            return Ok(Some((view, open)));
        }
    }
    Ok(None)
}

/// Brings a chat to the front with the cursor in its box, because the user wants to put a reply there.
pub async fn open_box(core: &Core, app: &'static App, title: String, from: String) -> Result<()> {
    let _hands = core.reader.hands.lock().await;
    let open = move || {
        let desk = RealDesk { is_asked: true, ..Default::default() };
        if app.is_mail { open_reply(&desk, app, &title, &from) } else { open_box_of(&desk, app, &title) }
    };
    tokio::task::spawn_blocking(open).await?
}

/// Where to look for a mail in the browser. It goes to the account that is open there already.
pub fn mail_link(title: &str, from: &str) -> String {
    let gmail = by_name("Gmail").expect("Gmail is one of the apps");
    let window = RealDesk::default().window(gmail).map(|w| w.title).unwrap_or_default();
    let own = window.split(" - ").find(|p| p.contains('@')).unwrap_or("").trim().to_string();
    let account = if own.is_empty() { "u/0/".to_string() } else { format!("?authuser={}", files::encoded(&own)) };
    let quoted = |text: &str| text.replace('"', " ");
    let search = format!("subject:(\"{}\") from:(\"{}\")", quoted(title), quoted(from));
    format!("https://mail.google.com/mail/{account}#search/{}", files::encoded(&search))
}

fn open_box_of(desk: &dyn Desk, app: &App, title: &str) -> Result<()> {
    let lost = || format!("I couldn't find {title} in {}", app.name);
    let window = desk.window(app).with_context(|| format!("{} is not open", app.name))?;
    if !desk.raise(&window) {
        bail!("{} did not come to the front", app.name);
    }
    let is_open =
        |view: &View| open_chat(app, view, &desk.title(&window)).is_some_and(|o| bare(&o.talk.title) == bare(title));
    if !is_open(&desk.look(&window)?) {
        let press = |entry: &Entry| {
            if desk.user_is_back() {
                bail!("I stopped because you moved the mouse");
            }
            desk.click(entry.area.middle());
            Ok(())
        };
        let seen = |walk: &Walk| walk.visible().into_iter().find(|e| bare(&e.title) == bare(title));
        let view = desk.look(&window)?;
        let page = view.page();
        let is_visible = |e: &Entry| !e.is_hidden && e.area.top > page.top && e.area.bottom < page.bottom;
        let near = list(app, &view).and_then(|l| l.entries.into_iter().find(|e| bare(&e.title) == bare(title)));
        if let Some(entry) = near.filter(is_visible) {
            press(&entry)?;
        } else {
            // Apps that don't want programs in them are never scrolled
            if app.way == Way::Watches {
                bail!(lost());
            }
            let mut walk = Walk::start(desk, app, &window)?;
            let entry = loop {
                if let Some(entry) = seen(&walk) {
                    break entry;
                }
                if desk.user_is_back() || !walk.further()? {
                    bail!(lost());
                }
            };
            press(&entry)?;
        }
        let mut tries = 0;
        while !is_open(&desk.look(&window)?) {
            tries += 1;
            if tries > 16 {
                bail!(lost());
            }
            desk.wait(Duration::from_millis(300));
        }
    }
    let view = desk.look(&window)?;
    let page = view.page();
    let is_box = |i: &usize| {
        let node = &view.0[*i];
        node.kind == Kind::Box && node.area.middle().1 > (page.top + page.bottom) / 2
    };
    let at = (0..view.0.len()).rev().find(is_box).context("The box for your message is missing")?;
    if desk.user_is_back() {
        bail!("I stopped because you moved the mouse");
    }
    desk.click(view.0[at].area.middle());
    desk.wait(Duration::from_millis(350));
    Ok(())
}

/// The first mail of a search, with its reply open.
fn open_reply(desk: &dyn Desk, app: &App, title: &str, from: &str) -> Result<()> {
    let lost = || format!("I couldn't find that mail from {from}");
    let is_it = |open: &Open| bare(&open.talk.title) == bare(title);
    let mut pressed = false;
    let mut found = None;
    for _ in 0..70 {
        desk.wait(Duration::from_millis(350));
        let Some(window) = desk.window(app) else { continue };
        let view = desk.look(&window)?;
        if let Some(open) = open_chat(app, &view, &window.title) {
            if is_it(&open) {
                found = Some((window, view));
                break;
            }
            continue;
        }
        let subject = |e: &Entry| e.title.split_once('\n').map(|t| bare(t.1)).unwrap_or_default();
        let first = list(app, &view).and_then(|l| l.entries.into_iter().find(|e| subject(e) == bare(title)));
        if let Some(entry) = first.filter(|_| !pressed) {
            let inside = view.find(entry.at + 1..view.whole(entry.at).end, |n| n.kind == Kind::Link);
            pressed = inside.is_some_and(|i| desk.press(i)) || desk.press(entry.at);
        }
    }
    let (window, view) = found.with_context(lost)?;
    desk.raise(&window);
    let reply = mail::reply(&view).with_context(lost)?;
    desk.press(reply);
    desk.wait(Duration::from_millis(1200));
    Ok(())
}

/// Every chat of the list, by scrolling through it once.
fn all_chats(desk: &dyn Desk, app: &App, most: usize) -> Result<Vec<Entry>> {
    // It can still be on its way after "Open"
    let mut window = desk.window(app);
    for _ in 0..10 {
        if window.is_some() {
            break;
        }
        desk.wait(Duration::from_millis(500));
        window = desk.window(app);
    }
    let window = window.with_context(|| format!("Open {} first", app.name))?;
    let is_behind = desk.stay_behind(&window);
    if !is_behind {
        if !desk.may_raise() {
            return Ok(Vec::new());
        }
        if !desk.raise(&window) {
            bail!("{} did not come to the front. Click on it, then try again", app.name);
        }
    }
    let walk = || -> Result<Vec<Entry>> {
        let mut walk = Walk::start(desk, app, &window)?;
        let mut all: Vec<Entry> = Vec::new();
        loop {
            for entry in std::mem::take(&mut walk.entries) {
                if !all.iter().any(|e| is_same(e, &entry)) {
                    all.push(entry.clone());
                }
                walk.entries.push(entry);
            }
            if all.len() >= most || desk.user_is_back() || !walk.further()? {
                if desk.is_behind() {
                    Walk::start(desk, app, &window)?;
                } else {
                    desk.scroll(walk.middle, 300);
                }
                return Ok(all);
            }
        }
    };
    let all = walk();
    desk.put_back(&window);
    // An app can keep its list to itself while nobody sees it. Then the user decides if it may come to the front.
    if is_behind && !desk.may_raise() { Ok(all.unwrap_or_default()) } else { all }
}

/// What a look at a window told.
#[derive(Default)]
struct Glance {
    new: usize,
    /// The chats it only knows a part of
    behind: Vec<String>,
    /// Chats that have to wait until the user opened them
    later: Vec<String>,
}

/// Keeps what a window shows anyway, without touching it.
fn glance(desk: &dyn Desk, db: &Db, app: &App, window: &Window, later: &[String]) -> Result<Glance> {
    let view = desk.look(window)?;
    let mut new = 0;
    let title = desk.title(window);
    let all = if app.is_mail { None } else { list(app, &view) };
    let shown = |title: &str| all.iter().flat_map(|l| &l.entries).filter(|e| e.title == title).count();
    if let Some(mut open) = open_chat(app, &view, &title).filter(|o| !o.messages.is_empty() && desk.is_fresh(window))
        && {
            let count = shown(&open.talk.title);
            db.tell_apart(&mut open.talk, &open.messages, count)?
        }
    {
        db.saw_user(app.name, &open.user)?;
        let kept = db.keep_all(&open.talk, &open.messages)?;
        new += kept.new;
        copy_photos(desk, db, app, window, &open, &kept)?;
        let (first, last) = (open.messages[0].time, open.messages.iter().map(|m| m.time).max().unwrap_or(0));
        let seen = db.seen(&open.talk)?;
        if seen > 0 && first <= seen {
            db.set_seen(&open.talk, last)?;
        }
    }
    let (mut behind, mut wait) = (Vec::new(), Vec::new());
    // Something in the inbox that was not looked at yet
    if app.name == "Gmail" && open_chat(app, &view, &title).is_none() {
        let rows = db.inbox_rows()?;
        let is_new = |e: &Entry| !rows.contains(&row(&view, e));
        if list(app, &view).is_some_and(|l| l.entries.iter().any(is_new)) {
            behind.push(String::new());
        }
    }
    if app.way == Way::Opens && !app.is_mail {
        for entry in all.iter().flat_map(|l| l.entries.clone()) {
            if db.is_never(app.name, &entry.title)? {
                continue;
            }
            // The user picked it while it was unread, and has seen it now
            let was_unread = later.iter().any(|k| is_it(&entry, k));
            if was_unread && !entry.unread {
                behind.push(key(&entry));
                continue;
            }
            let talk = Talk {
                id: entry.id.clone(),
                title: entry.title.clone(),
                app: app.name.into(),
                direct: !entry.is_group,
                quiet: entry.quiet,
                ..Default::default()
            };
            // Chats the user did not pick stay out
            if !db.has_chat(&talk)? {
                continue;
            }
            // Some lists don't tell when something came in, only that it is unread
            if entry.unread && entry.last == 0 && !was_unread {
                wait.push(key(&entry));
            }
            // Which of them it is can't be seen here
            if entry.id.is_empty() && (shown(&entry.title) > 1 || db.is_shared_title(app.name, &entry.title)?) {
                continue;
            }
            // In a group a line without a name is not from someone called like the group
            let is_clear = entry.is_group || db.is_direct(app.name, &entry.title)? != Some(false);
            if let Some(newest) = entry.newest.as_ref().filter(|_| is_clear) {
                new += db.keep(&talk, std::slice::from_ref(newest))?;
            }
            if !entry.unread && entry.last > db.seen(&talk)? {
                behind.push(key(&entry));
            }
        }
        if let Some(all) = &all {
            copy_faces(desk, db, app, window, &view, all)?;
        }
    }
    Ok(Glance { new, behind, later: wait })
}

struct Following<'a> {
    core: &'a Core,
    changed: &'a (dyn Fn() + Send + Sync),
    job: &'a mut Job,
}

impl Follow for Following<'_> {
    fn chat(&mut self, title: &str, new: usize) {
        self.job.done += 1;
        self.job.messages += new;
        self.core.reader.tell(self.job, "reading", title);
        self.core.nudge();
        (self.changed)();
    }

    fn unread(&mut self, key: &str) {
        self.job.unread.push(key.into());
        self.core.reader.tell(self.job, "reading", "");
    }

    fn missed(&mut self, title: &str) {
        self.job.missed.push(title.into());
        self.core.reader.tell(self.job, "reading", "");
    }

    fn gone(&mut self) {
        self.job.gone += 1;
        self.core.reader.tell(self.job, "reading", "");
    }

    fn read(&mut self, key: &str) {
        self.job.read.push(key.into());
    }

    fn is_stopped(&self) -> bool {
        self.core.reader.stop.load(Ordering::SeqCst)
    }

    fn may_open_unread(&self) -> bool {
        self.job.unread_too
    }
}

impl Reader {
    pub fn progress(&self) -> Progress {
        self.progress.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn tell(&self, job: &Job, state: &'static str, text: &str) {
        if !job.asked {
            return;
        }
        *self.progress.lock().unwrap_or_else(|e| e.into_inner()) = Progress {
            app: job.app.name.into(),
            state,
            done: job.done,
            total: job.done + job.missed.len() + job.gone + job.wanted.len(),
            messages: job.messages,
            unread: job.unread.len(),
            missed: job.missed.clone(),
            gone: job.gone,
            in_front: job.in_front,
            text: text.into(),
        };
    }

    /// Keeps what is left until the user says that the app may come to the front.
    fn ask_for_front(&self, job: Job) {
        self.tell(&job, "asks", "");
        *self.rest.lock().unwrap_or_else(|e| e.into_inner()) = Some(job);
    }

    fn set(&self, progress: Progress) {
        *self.progress.lock().unwrap_or_else(|e| e.into_inner()) = progress;
    }

    /// Stops what is going on. What was read stays.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        *self.job.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.rest.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.set(Progress::default());
        self.wake.notify_one();
    }

    fn start(&self, job: Job) {
        self.stop.store(false, Ordering::SeqCst);
        self.tell(&job, "reading", "");
        *self.job.lock().unwrap_or_else(|e| e.into_inner()) = Some(job);
        self.wake.notify_one();
    }
}

/// Where the chats of an app are on this computer, if it keeps them in a way others can read.
fn files_of(app: &App) -> Option<Source> {
    Source::of(app.name).filter(Source::exists)
}

/// Takes the chats from the app's own files. That needs no window and leaves unread chats unread.
fn read_files(
    db: &Db,
    source: &Source,
    scratch: &Path,
    wants: &dyn Fn(&files::Chat) -> bool,
    follow: &mut dyn Follow,
) -> Result<()> {
    let reading = source.open(scratch)?;
    let mut read = || -> Result<()> {
        let start = chrono::Utc::now().timestamp_millis() - FAR_BACK;
        for chat in reading.chats()? {
            if follow.is_stopped() {
                break;
            }
            let seen = db.seen(&chat.talk)?;
            if chat.last <= seen || !wants(&chat) || db.is_never(&chat.talk.app, &chat.talk.title)? {
                continue;
            }
            let messages = reading.messages(&chat, seen.max(start), MOST_MESSAGES * 2)?;
            let new = db.keep(&chat.talk, &messages)?;
            db.set_seen(&chat.talk, chat.last)?;
            follow.chat(&chat.talk.title, new);
        }
        Ok(())
    };
    let done = read();
    Source::close(reading, scratch);
    done
}

fn choices(db: &Db) -> Result<HashMap<String, Choice>> {
    Ok(serde_json::from_str(&db.setting("reads")?).unwrap_or_default())
}

fn choose(db: &Db, app: &str, change: impl FnOnce(&mut Choice)) -> Result<()> {
    let mut all = choices(db)?;
    change(all.entry(app.to_string()).or_default());
    db.save_setting("reads", &serde_json::to_string(&all)?)
}

pub fn is_on(db: &Db, app: &str) -> bool {
    choices(db).is_ok_and(|c| c.get(app).is_some_and(|c| c.on))
}

/// The apps that can be started. Asking the start menu takes a moment, so that is not done every time.
fn installed() -> HashSet<&'static str> {
    const FOR: Duration = Duration::from_secs(60);
    static LAST: Mutex<Option<(Instant, HashSet<&'static str>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, known)) = last.as_ref().filter(|(at, _)| at.elapsed() < FOR) {
        return known.clone();
    }
    let programs = open::programs();
    let known: HashSet<&str> =
        super::APPS.iter().map(|a| a.name).filter(|n| open::installed(n, &programs).is_some()).collect();
    *last = Some((Instant::now(), known.clone()));
    known
}

/// Opens an app behind the others if it is not open yet.
fn open_app(app: &App) {
    let is_it = |w: &Window| app_of(&w.program, &w.title).is_some_and(|a| a.name == app.name);
    if !system::windows().iter().any(is_it)
        && let Some(thing) = open::installed(app.name, &open::programs())
    {
        system::start_behind(move || open::open(&[thing], None).is_ok(), is_it);
    }
}

/// The apps with their switches, those that are open first.
pub fn apps(core: &Core) -> Result<Vec<AppState>> {
    let choices = choices(&core.db)?;
    let counts = core.db.app_counts()?;
    let windows = system::windows();
    let installed = installed();
    let named = |w: &Window| app_of(&w.program, &w.title).map(|a| a.name);
    let open: HashSet<&str> = windows.iter().filter_map(named).collect();
    let mut apps: Vec<AppState> = super::APPS
        .iter()
        .filter(|app| app.is_here())
        .map(|app| {
            let choice = choices.get(app.name).cloned().unwrap_or_default();
            let count = counts.iter().find(|c| c.app == app.name);
            let files = files_of(app);
            AppState {
                name: app.name,
                opens: app.way == Way::Opens,
                is_tested: app.is_tested || files.is_some(),
                is_mail: app.is_mail,
                is_open: open.contains(app.name),
                from_files: files.is_some(),
                stays_behind: works_behind(core, app),
                is_installed: installed.contains(app.name),
                needs: match &files {
                    Some(files) => (!files.may_read()).then_some("disk"),
                    None => (!system::may_read_windows()).then_some("windows"),
                },
                on: choice.on,
                read: choice.read,
                chats: count.map_or(0, |c| c.chats),
                messages: count.map_or(0, |c| c.messages),
                site: app.site,
            }
        })
        .collect();
    apps.sort_by_key(|a| (!(a.is_open || a.from_files), !a.on));
    Ok(apps)
}

/// The chats of an app, for the user to tick. Nothing if they can only be seen in front, which the user has to allow.
pub async fn picks(core: &Arc<Core>, app: &str, in_front: bool) -> Result<Option<Vec<Pick>>> {
    const MOST: usize = 150;
    let app = by_name(app).context("There is no such app")?;
    let _hands = core.reader.hands.lock().await;
    core.reader.set(Progress { app: app.name.into(), state: "looking", in_front, ..Default::default() });
    let start = Instant::now();
    let scratch = core.paths.data.clone();
    let look = move || -> Result<Vec<Pick>> {
        let pick = |key, title, unread, quiet| Pick { key, title, unread, quiet, never: false };
        if let Some(files) = files_of(app) {
            let reading = files.open(&scratch)?;
            let chats = reading.chats();
            Source::close(reading, &scratch);
            // Nothing is opened, so nobody sees that it was read
            return Ok(chats?.into_iter().take(MOST * 2).map(|c| pick(c.talk.title.clone(), c.talk.title, false, false)).collect());
        }
        open_app(app);
        let found = all_chats(&RealDesk { is_wanted: true, may_take: in_front, ..Default::default() }, app, MOST)?;
        Ok(found.into_iter().map(|e| pick(key(&e), e.title, e.unread, e.quiet)).collect())
    };
    let found = tokio::task::spawn_blocking(look).await;
    core.reader.set(Progress::default());
    let known: Vec<Known> = core.db.known_chats()?;
    let is_never = |title: &str| known.iter().any(|k| k.never && k.app == app.name && k.title == title);
    let found = found.ok().with_context(|| format!("Something went wrong while I looked at {}", app.name)).flatten();
    let count = found.as_ref().map_or(0, Vec::len);
    let error = found.as_ref().err().map(|e| format!(", {e:#}")).unwrap_or_default();
    note(core, &format!("{} list, {count} chats, in front {in_front}, {:.0?}{error}", app.name, start.elapsed()));
    let found = found?;
    if found.is_empty() && !in_front && files_of(app).is_none() {
        core.reader.set(Progress { app: app.name.into(), state: "asks", ..Default::default() });
        return Ok(None);
    }
    Ok(Some(found.into_iter().map(|p| Pick { never: is_never(&p.title), ..p }).collect()))
}

/// Starts reading. For mail and for apps that only watch there is nothing to pick.
pub fn read(core: &Core, app: &str, chats: Vec<String>, unread_too: bool) -> Result<()> {
    let app = by_name(app).context("There is no such app")?;
    let now = chrono::Utc::now().timestamp_millis();
    // Whether it stays up to date is for the user to say. An app that only watches does nothing else.
    choose(&core.db, app.name, |c| {
        c.on |= app.way == Way::Watches;
        c.read = now;
    })?;
    core.reader.needs_mouse.lock().unwrap_or_else(|e| e.into_inner()).remove(app.name);
    if app.way == Way::Watches {
        core.reader.wake.notify_one();
        return Ok(());
    }
    core.reader.start(Job { unread_too, ..Job::new(app, chats, true) });
    Ok(())
}

/// The user said that the app may come to the front now, so what is left is read there.
pub fn go_on_in_front(core: &Core) {
    let rest = core.reader.rest.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(job) = rest {
        core.reader.start(Job { in_front: true, ..job });
    }
}

/// Writes down how reading went, without any name or word from a chat, so a problem can be found later.
fn note(core: &Core, text: &str) {
    const MOST: u64 = 200_000;
    let logs = core.paths.data.join("logs");
    let file = logs.join("reading.log");
    let _ = std::fs::create_dir_all(&logs);
    let is_long = std::fs::metadata(&file).is_ok_and(|m| m.len() > MOST);
    let open = std::fs::OpenOptions::new().create(true).write(true).append(!is_long).truncate(is_long).open(file);
    if let Ok(mut file) = open {
        let _ = std::io::Write::write_all(&mut file, format!("{} {text}\n", chrono::Local::now().format("%F %T")).as_bytes());
    }
}

/// Turns the constant checking of an app on or off. What was read stays.
pub fn switch(core: &Core, app: &str, on: bool) -> Result<()> {
    choose(&core.db, app, |c| c.on = on)?;
    core.reader.wake.notify_one();
    Ok(())
}

/// Forgets an app and stops looking at it.
pub fn forget_app(core: &Core, app: &str) -> Result<()> {
    choose(&core.db, app, |c| *c = Choice::default())?;
    core.db.forget_app(app)
}

/// Runs as long as the app does.
pub async fn run(core: &Arc<Core>, changed: impl Fn() + Send + Sync + 'static) {
    let changed: Arc<dyn Fn() + Send + Sync> = Arc::new(changed);
    let mut looked: Option<Instant> = None;
    // The computer can go off while a window is see-through, and nobody would find it again
    system::windows().iter().for_each(system::make_solid);
    loop {
        let job = core.reader.job.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(job) = job {
            // Mails are opened without the mouse
            let is_free = job.app.is_mail && (job.asked || system::idle() > AWAY);
            // Only right after the user pressed the button for it
            let may_take = job.in_front && system::may_use_mouse();
            let may_behind = !job.in_front && may_stay_behind(core, job.app, job.asked);
            let is_gone = RealDesk::default().window(job.app).is_none();
            if files_of(job.app).is_some() || is_free || may_take || may_behind || is_gone {
                work(core, job, &changed).await;
                changed();
            } else if job.asked && !job.in_front && !works_behind(core, job.app) {
                core.reader.ask_for_front(job);
                changed();
            } else if job.asked || works_behind(core, job.app) {
                *core.reader.job.lock().unwrap_or_else(|e| e.into_inner()) = Some(job);
            }
            // Whatever starts by itself and only works in front is left alone
        } else if looked.is_none_or(|l| l.elapsed() >= EVERY) {
            looked = Some(Instant::now());
            let (worker, tell) = (core.clone(), changed.clone());
            let _ = tokio::task::spawn_blocking(move || look_around(&worker, &*tell)).await;
        }
        let is_waiting = core.reader.job.lock().unwrap_or_else(|e| e.into_inner()).is_some();
        let pause = if is_waiting { Duration::from_secs(2) } else { EVERY };
        let _ = tokio::time::timeout(pause, core.reader.wake.notified()).await;
    }
}

async fn work(core: &Arc<Core>, mut job: Job, changed: &Arc<dyn Fn() + Send + Sync>) {
    let (app, is_asked) = (job.app, job.asked);
    let _hands = core.reader.hands.lock().await;
    let (start, in_front, before) = (Instant::now(), job.in_front, job.done);
    let (worker, tell) = (core.clone(), changed.clone());
    let finished = tokio::task::spawn_blocking(move || {
        let desk = RealDesk { is_wanted: job.asked, may_take: job.in_front, ..Default::default() };
        let app = job.app;
        worker.reader.tell(&job, "reading", "");
        if let Some(files) = files_of(app) {
            let wanted: HashSet<String> = std::mem::take(&mut job.wanted).into_iter().collect();
            job.wanted = vec![String::new(); wanted.len()];
            let mut follow = Counting(Following { core: &worker, changed: &*tell, job: &mut job });
            let wants = |chat: &files::Chat| wanted.contains(&chat.talk.title);
            let result = read_files(&worker.db, &files, &worker.paths.data, &wants, &mut follow);
            return (job, result.map(|_| End::Done));
        }
        if app.is_mail && !job.asked {
            let mut rows = worker.db.inbox_rows().unwrap_or_default();
            let mut may_open_unread = worker.db.setting("unread_mails").is_ok_and(|s| s != "no");
            let mut follow = Following { core: &worker, changed: &*tell, job: &mut job };
            let result = read_inbox(&desk, &worker.db, app, &mut rows, &mut may_open_unread, &mut follow);
            let _ = worker.db.save_inbox_rows(&rows);
            if !may_open_unread {
                let _ = worker.db.save_setting("unread_mails", "no");
            }
            return (job, result.map(|_| End::Done));
        }
        if app.is_mail {
            let result =
                read_mails(&desk, &worker.db, app, &mut Following { core: &worker, changed: &*tell, job: &mut job });
            return (job, result.map(|_| End::Done));
        }
        // The list goes on while chats are opened, so the total stays what the user ticked
        let wanted = std::mem::take(&mut job.wanted);
        let total = wanted.len();
        job.wanted = vec![String::new(); total];
        let mut follow = Counting(Following { core: &worker, changed: &*tell, job: &mut job });
        let result = read_chats(&desk, &worker.db, app, wanted, &mut follow);
        (job, result)
    });
    let reader = &core.reader;
    let Ok((mut job, result)) = finished.await else {
        let text = format!("Something went wrong while I read {}. What I read before that is saved", app.name);
        if is_asked {
            reader.set(Progress { app: app.name.into(), state: "failed", text, ..Default::default() });
        }
        return;
    };
    let _ = choose(&core.db, job.app.name, |c| {
        c.later.retain(|k| !job.read.contains(k));
        c.later.extend(job.unread.iter().filter(|k| !c.later.contains(k)).cloned().collect::<Vec<_>>());
    });
    let stopped = reader.stop.swap(false, Ordering::SeqCst);
    let end = match &result {
        _ if stopped => "stopped by the user".to_string(),
        Ok(End::Done) => "done".into(),
        Ok(End::Left(left)) => format!("the user came back, {} left", left.len()),
        Ok(End::Stuck(left)) => format!("chats don't open behind other windows, {} left", left.len()),
        Ok(End::Deep(left)) => format!("older messages don't load behind other windows, {} left", left.len()),
        Err(_) if !job.missed.is_empty() => format!("gave up, nothing to read in {} chats", job.missed.len()),
        Err(error) => format!("{error:#}"),
    };
    let what = format!("asked {is_asked}, in front {in_front}, {} read, {:.0?}", job.done - before, start.elapsed());
    note(core, &format!("{} {what}, {end}", job.app.name));
    if matches!(result, Ok(End::Stuck(_))) {
        reader.needs_mouse.lock().unwrap_or_else(|e| e.into_inner()).insert(job.app.name, Instant::now());
    }
    match result {
        _ if stopped => reader.set(Progress::default()),
        Ok(End::Done) => {
            job.wanted.clear();
            // Nothing was opened, which is no failure if all of them are unread
            reader.tell(&job, "done", "");
            reader.caught_up.lock().unwrap_or_else(|e| e.into_inner()).insert(job.app.name, Instant::now());
        }
        // Also if they took the mouse back. It never takes it a second time by itself.
        Ok(End::Stuck(left) | End::Deep(left)) => {
            job.wanted = left;
            if job.asked {
                reader.ask_for_front(job);
            }
        }
        Ok(End::Left(left)) => {
            job.wanted = left;
            if job.asked && job.in_front {
                reader.ask_for_front(job);
            } else if job.asked {
                reader.tell(&job, "paused", "");
                *reader.job.lock().unwrap_or_else(|e| e.into_inner()) = Some(job);
            }
        }
        Err(error) => {
            job.wanted.clear();
            reader.tell(&job, "failed", &error.to_string());
        }
    }
}

fn needs_mouse(core: &Core, app: &App) -> bool {
    /// The app may just have been slow
    const FOR: Duration = Duration::from_secs(60 * 60);
    let all = core.reader.needs_mouse.lock().unwrap_or_else(|e| e.into_inner());
    all.get(app.name).is_some_and(|since| since.elapsed() < FOR)
}

/// If the chats of an app can be read behind other windows at all, as far as is known.
fn works_behind(core: &Core, app: &App) -> bool {
    system::READS_COVERED && app.way == Way::Opens && !app.is_mail && !needs_mouse(core, app)
}

/// If the chats of an app can be read now without the user noticing, also while they work.
fn may_stay_behind(core: &Core, app: &App, is_asked: bool) -> bool {
    works_behind(core, app)
        && RealDesk::default().window(app).filter(works_now).is_some_and(|w| {
            // Whoever asked for it may see it happen, but not while they use the app themselves
            let is_used = system::is_in_front(&w) && system::idle() < SHORT_BREAK;
            if is_asked { !is_used } else { system::is_locked() || !w.is_minimized && !system::is_seen(&w) }
        })
}

struct Counting<'a>(Following<'a>);

impl Follow for Counting<'_> {
    fn chat(&mut self, title: &str, new: usize) {
        self.0.job.wanted.pop();
        self.0.chat(title, new);
    }

    fn unread(&mut self, key: &str) {
        self.0.job.wanted.pop();
        self.0.unread(key);
    }

    fn missed(&mut self, title: &str) {
        self.0.job.wanted.pop();
        self.0.missed(title);
    }

    fn gone(&mut self) {
        self.0.job.wanted.pop();
        self.0.gone();
    }

    fn read(&mut self, key: &str) {
        self.0.read(key);
    }

    fn is_stopped(&self) -> bool {
        self.0.is_stopped()
    }

    fn may_open_unread(&self) -> bool {
        self.0.may_open_unread()
    }
}

/// What came in since the last look, from the apps that keep their chats in files.
fn look_into_files(core: &Core, choices: &HashMap<String, Choice>, changed: &(dyn Fn() + Send + Sync)) {
    struct Count(usize);
    impl Follow for Count {
        fn chat(&mut self, _: &str, new: usize) {
            self.0 += new;
        }
        fn is_stopped(&self) -> bool {
            false
        }
    }
    for app in super::APPS {
        let Some(choice) = choices.get(app.name).filter(|c| c.on) else { continue };
        let Some(files) = files_of(app).filter(Source::may_read) else { continue };
        let stamp = files.stamp();
        let mut stamps = core.reader.stamps.lock().unwrap_or_else(|e| e.into_inner());
        if stamps.insert(app.name, stamp) == Some(stamp) {
            continue;
        }
        drop(stamps);
        // What the user left out stays out until someone writes there again
        let wants = |chat: &files::Chat| chat.last > choice.read || core.db.has_chat(&chat.talk).unwrap_or(false);
        let mut count = Count(0);
        if let Err(error) = read_files(&core.db, &files, &core.paths.data, &wants, &mut count) {
            eprintln!("Could not read {}: {error:#}", app.name);
        }
        if count.0 > 0 {
            core.nudge();
            changed();
        }
    }
}

/// Looks at the windows of the apps that are switched on, and lines up what needs the mouse.
fn look_around(core: &Core, changed: &(dyn Fn() + Send + Sync)) {
    let Ok(choices) = choices(&core.db) else { return };
    if !choices.values().any(|c| c.on) {
        return;
    }
    look_into_files(core, &choices, changed);
    let desk = RealDesk::default();
    let has_mail = crate::connect::has_mail(&core.db);
    for window in system::windows() {
        let Some(app) = app_of(&window.program, &window.title) else { continue };
        // These mails come from the account itself
        if has_mail && app.name == "Gmail" {
            continue;
        }
        let Some(choice) = choices.get(app.name).filter(|c| c.on && files_of(app).is_none()) else { continue };
        let Ok(Glance { new, behind, later }) = glance(&desk, &core.db, app, &window, &choice.later) else { continue };
        if !later.is_empty() {
            let _ = choose(&core.db, app.name, |c| c.later.extend(later));
        }
        if new > 0 {
            core.nudge();
            changed();
        }
        core.reader.behind.lock().unwrap_or_else(|e| e.into_inner()).insert(app.name, behind);
    }
    let is_away = system::idle() >= AWAY;
    let mut behind = core.reader.behind.lock().unwrap_or_else(|e| e.into_inner());
    let caught_up = core.reader.caught_up.lock().unwrap_or_else(|e| e.into_inner());
    let next = behind
        .iter()
        .find(|(app, chats)| {
            let is_mail = by_name(app).is_some_and(|a| a.is_mail);
            let may = is_away && is_mail || by_name(app).is_some_and(|a| may_stay_behind(core, a, false));
            may && !chats.is_empty() && caught_up.get(*app).is_none_or(|at| at.elapsed() > CATCH_UP_EVERY)
        });
    if let Some(app) = next.map(|(app, _)| *app)
        && let (Some(chats), Some(app)) = (behind.remove(app), by_name(app))
    {
        drop((behind, caught_up));
        core.reader.caught_up.lock().unwrap_or_else(|e| e.into_inner()).insert(app.name, Instant::now());
        core.reader.stop.store(false, Ordering::SeqCst);
        *core.reader.job.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(Job::new(app, chats, false));
        core.reader.wake.notify_one();
    }
}

impl Db {
    /// The mails in the inbox that were looked at, by what their row says.
    fn inbox_rows(&self) -> Result<Vec<String>> {
        Ok(serde_json::from_str(&self.setting("inbox")?).unwrap_or_default())
    }

    fn save_inbox_rows(&self, rows: &[String]) -> Result<()> {
        const MOST: usize = 200;
        self.save_setting("inbox", &serde_json::to_string(&rows[rows.len().saturating_sub(MOST)..])?)
    }
}

#[cfg(test)]
mod tests {
    use super::super::node::made_up::view;
    use super::*;
    use crate::lock::Key;

    const ROW: i32 = 77;
    const TOP: i32 = 189;
    const HEIGHT: i32 = 672;

    struct Chat {
        name: String,
        /// What stands over its messages, if that is something else than in the list
        head: Option<String>,
        /// Only admins may write, so there is no box
        is_closed: bool,
        /// Nothing in it can be read
        is_empty: bool,
        unread: Cell<bool>,
        /// Messages from yesterday, one each minute
        messages: usize,
        loaded: Cell<usize>,
        opened: Cell<usize>,
    }

    /// A pretend WhatsApp. It shows only the chats near the visible part, and older messages after scrolling up.
    struct MadeUp {
        chats: Vec<Chat>,
        scrolled: Cell<i32>,
        open: Cell<Option<usize>>,
        /// The user comes back after this many clicks and scrolls
        patience: Cell<i32>,
        raised: Cell<i32>,
        scrolls: Cell<usize>,
        /// If the cursor is in the box for a message
        in_box: Cell<bool>,
        /// How far the wheel goes, which everyone can set
        notch: Cell<i32>,
        /// Clicks that do nothing
        lost: Cell<i32>,
        /// The user said unread chats may be opened
        unread_too: bool,
        /// Looks until the app is there
        starting: Cell<i32>,
        /// The furthest one turn of the wheel goes
        reach: Cell<i32>,
        /// If it can be used behind other windows, and if it is now
        works_behind: bool,
        behind: Cell<bool>,
        program: &'static str,
        /// The user works in another app, so nothing may come to the front
        is_busy: bool,
        /// Shows the name of a new chat over the messages of this one, until it is in front
        frozen: Option<usize>,
        /// Presses until chats don't open behind other windows any more
        presses: Cell<i32>,
        /// Shows its chats only while it thinks that someone can see it
        is_shy: bool,
        insisted: Cell<bool>,
        /// What the last look showed
        shown: RefCell<View>,
    }

    impl MadeUp {
        fn new(chats: usize, messages: usize) -> Self {
            let chat = |i: usize| Chat {
                name: format!("Friend {i:02}"),
                head: None,
                is_closed: false,
                is_empty: false,
                unread: Cell::new(i % 10 == 3),
                messages: messages + i,
                loaded: Cell::new(20),
                opened: Cell::new(0),
            };
            Self {
                chats: (0..chats).map(chat).collect(),
                scrolled: Cell::new(300),
                open: Cell::new(None),
                patience: Cell::new(i32::MAX),
                raised: Cell::new(0),
                scrolls: Cell::new(0),
                in_box: Cell::new(false),
                notch: Cell::new(100),
                lost: Cell::new(0),
                unread_too: false,
                starting: Cell::new(0),
                reach: Cell::new(i32::MAX),
                works_behind: false,
                program: "WhatsApp.Root.exe",
                is_busy: false,
                frozen: None,
                behind: Cell::new(false),
                presses: Cell::new(i32::MAX),
                is_shy: false,
                insisted: Cell::new(false),
                shown: RefCell::default(),
            }
        }

        fn furthest(&self) -> i32 {
            (self.chats.len() as i32 * ROW + 8 - (HEIGHT - TOP)).max(0)
        }

        fn top_of(&self, chat: usize) -> i32 {
            TOP + 8 + chat as i32 * ROW - self.scrolled.get()
        }

        fn open_at(&self, y: i32) {
            let chat = (0..self.chats.len()).find(|i| (self.top_of(*i)..self.top_of(*i) + ROW).contains(&y)).unwrap();
            assert!(!self.chats[chat].unread.get() || self.unread_too, "an unread chat was opened");
            self.chats[chat].unread.set(false);
            self.chats[chat].opened.set(self.chats[chat].opened.get() + 1);
            self.open.set(Some(chat));
        }

        fn read(&self) -> usize {
            self.chats.iter().filter(|c| c.opened.get() > 0).count()
        }
    }

    impl Desk for MadeUp {
        fn window(&self, _: &App) -> Option<Window> {
            Some(Window { id: 1, title: "WhatsApp".into(), program: self.program.into(), is_minimized: false })
        }

        fn look(&self, _: &Window) -> Result<View> {
            self.starting.set(self.starting.get() - 1);
            if self.starting.get() > 0 || self.is_shy && self.behind.get() && !self.insisted.get() {
                return Ok(view(&format!("page 0,0 1280x{HEIGHT} \"WhatsApp\"\n")));
            }
            let mut page = format!("page 0,0 1280x{HEIGHT} \"WhatsApp\"\n  box 80,100 340x30 \"Search\"\n");
            let first = TOP - self.scrolled.get();
            page += &format!("  grid 65,{first} 369x{} \"Chat list\"\n", self.chats.len() as i32 * ROW + 8);
            for (i, chat) in self.chats.iter().enumerate() {
                let top = self.top_of(i);
                if top < TOP - 300 || top > HEIGHT + 300 {
                    continue;
                }
                let unread = if chat.unread.get() { "text 151,0 15x314 \"2 unread messages\"" } else { "group 0,0 0x0" };
                page += &format!(
                    "    row 65,{top} 369x77\n      row 65,{top} 369x73\n        row 151,{0} 259x25\n          {unread}
          text 151,{0} 95x20 \"{1}\"\n          text 355,{0} 54x15 \"Yesterday\"\n        group 151,{2} 233x21
          text 151,{2} 60x17 \"see you\"\n",
                    top + 12,
                    chat.name,
                    top + 38
                );
            }
            if let Some(chat) = self.open.get().map(|i| &self.chats[i]) {
                page += &format!(
                    "  group 444,35 836x637\n    banner 444,35 836x65\n      text 515,47 121x20 \"{}\"\n    group 444,-985 826x2593\n      text 830,-999 54x15 \"Yesterday\"\n",
                    chat.head.as_ref().unwrap_or(&chat.name)
                );
                let chat = self.frozen.filter(|_| self.behind.get()).map_or(chat, |i| &self.chats[i]);
                let shown = if chat.is_empty { 0 } else { chat.loaded.get().min(chat.messages) };
                for i in chat.messages - shown..chat.messages {
                    let top = 560 - (chat.messages - i) as i32 * 45;
                    let time = format!("{}:{:02} {}", (8 + i / 60) % 12 + 1, i % 60, if i < 180 { "am" } else { "pm" });
                    page += &format!(
                        "      row 444,{top} 826x45\n        text 515,{top} 200x17 \"number {i}\"\n        text 720,{top} 51x15 \"{time}\"\n"
                    );
                }
                page += if chat.is_closed {
                    "  text 700,623 60x17 \"Only \"\n  button 760,623 90x17 \"Message admin\"\n  text 850,623 200x17 \" can send messages\"\n"
                } else {
                    "  box 547,623 670x23 \"Type a message\"\n"
                };
            }
            *self.shown.borrow_mut() = view(&page);
            Ok(view(&page))
        }

        /// Only the cell with the name opens a chat, like in the real one.
        fn press(&self, at: usize) -> bool {
            let shown = self.shown.borrow();
            let area = shown.0[at].area;
            if !self.behind.get() || shown.0[at].kind != Kind::Row || area.left != 151 {
                return false;
            }
            self.presses.set(self.presses.get() - 1);
            if self.presses.get() >= 0 {
                self.open_at(area.middle().1);
            }
            true
        }

        fn show(&self, at: usize) -> bool {
            let area = self.shown.borrow().0[at].area;
            assert!(self.behind.get(), "only behind other windows");
            if area.left > 434 {
                let loads = area.top < TOP && self.program == "WhatsApp.Root.exe";
                if let Some(chat) = self.open.get().filter(|_| loads) {
                    self.scrolls.set(self.scrolls.get() + 1);
                    self.chats[chat].loaded.set(self.chats[chat].loaded.get() + 20);
                }
            } else if area.top < TOP || area.bottom > HEIGHT {
                let to = self.scrolled.get() + area.top - (TOP + HEIGHT) / 2;
                self.scrolled.set(to.clamp(0, self.furthest()));
            }
            true
        }

        fn stay_behind(&self, _: &Window) -> bool {
            self.behind.set(self.works_behind);
            self.works_behind
        }

        fn is_behind(&self) -> bool {
            self.behind.get()
        }

        fn may_raise(&self) -> bool {
            !self.is_busy
        }

        fn insist(&self, _: &Window) -> bool {
            self.presses.set(i32::MAX);
            !self.insisted.replace(true)
        }

        fn click(&self, (x, y): (i32, i32)) -> bool {
            assert!(!self.behind.get(), "a click on whatever is in front");
            self.patience.set(self.patience.get() - 1);
            if x > 434 {
                assert!((623..646).contains(&y) && self.open.get().is_some(), "a click next to the box");
                self.in_box.set(true);
                return true;
            }
            if self.lost.get() > 0 {
                self.lost.set(self.lost.get() - 1);
                return true;
            }
            assert!((TOP..HEIGHT).contains(&y), "a click outside of the list");
            self.open_at(y);
            true
        }

        fn scroll(&self, (x, _): (i32, i32), notches: i32) -> bool {
            assert!(!self.behind.get(), "the wheel turns whatever is in front");
            self.patience.set(self.patience.get() - 1);
            if x < 434 {
                let step = (notches * self.notch.get()).clamp(-self.reach.get(), self.reach.get());
                self.scrolled.set((self.scrolled.get() - step).clamp(0, self.furthest()));
            } else if let Some(chat) = self.open.get().filter(|_| notches > 0) {
                self.scrolls.set(self.scrolls.get() + 1);
                self.chats[chat].loaded.set(self.chats[chat].loaded.get() + 20);
            }
            true
        }

        fn raise(&self, _: &Window) -> bool {
            self.raised.set(self.raised.get() + 1);
            true
        }

        fn put_back(&self, _: &Window) {
            if self.behind.replace(false) {
                return;
            }
            self.raised.set(self.raised.get() - 1);
        }

        fn user_is_back(&self) -> bool {
            self.patience.get() < 0
        }

        fn wait(&self, _: Duration) {}
    }

    #[test]
    fn chats_are_read_behind_other_windows() {
        let mut desk = MadeUp::new(40, 60);
        desk.works_behind = true;
        desk.open.set(Some(5));
        let all = all_chats(&desk, whatsapp(), 150).unwrap();
        assert_eq!(all.len(), 40);
        let (db, mut count) = (db(), Count::default());
        assert_eq!(read_chats(&desk, &db, whatsapp(), all.iter().map(key).collect(), &mut count).unwrap(), End::Done);
        // Every tenth is unread and stays that way
        assert_eq!((desk.read(), count.0, count.2.len(), count.3, desk.raised.get()), (36, 36, 4, 0, 0));
        let known = db.known_chats().unwrap();
        for (i, chat) in desk.chats.iter().enumerate().filter(|(_, c)| !c.unread.get()) {
            let read = known.iter().find(|k| k.title == chat.name).unwrap();
            assert_eq!(read.messages as usize, 60 + i, "{}", chat.name);
        }
        // The user finds the chat open that was open before
        assert_eq!((desk.open.get(), desk.scrolled.get()), (Some(5), 0));
    }

    #[test]
    fn an_app_that_hides_its_chats_while_covered_is_read_without_the_front() {
        for is_shy in [true, false] {
            let mut desk = MadeUp::new(12, 30);
            (desk.works_behind, desk.is_shy, desk.is_busy) = (true, is_shy, true);
            desk.presses.set(if is_shy { i32::MAX } else { 3 });
            let all = all_chats(&desk, whatsapp(), 150).unwrap();
            assert_eq!(all.len(), 12);
            let (db, mut count) = (db(), Count::default());
            desk.insisted.set(false);
            assert_eq!(read_chats(&desk, &db, whatsapp(), all.iter().map(key).collect(), &mut count).unwrap(), End::Done);
            assert_eq!((count.0, desk.raised.get()), (11, 0));
        }
    }

    #[test]
    fn a_window_comes_to_the_front_only_if_the_user_said_so() {
        // There is no such window, so nothing moves if this is wrong
        let window = Window { id: 0, title: "WhatsApp".into(), program: "WhatsApp.Root.exe".into(), is_minimized: false };
        for is_wanted in [true, false] {
            let desk = RealDesk { is_wanted, ..Default::default() };
            assert!(!desk.may_raise() && !desk.raise(&window));
        }
        // Without that the whole job waits for the user
        let mut desk = MadeUp::new(12, 30);
        (desk.is_shy, desk.is_busy) = (true, true);
        assert!(all_chats(&desk, whatsapp(), 150).unwrap().is_empty());
        let wanted: Vec<String> = desk.chats.iter().map(|c| c.name.clone()).collect();
        let end = read_chats(&desk, &db(), whatsapp(), wanted.clone(), &mut Count::default()).unwrap();
        assert_eq!((end, desk.raised.get()), (End::Stuck(wanted), 0));
    }

    #[test]
    fn a_chat_without_anything_new_is_not_opened_again() {
        let mut desk = MadeUp::new(12, 30);
        desk.works_behind = true;
        desk.chats.iter().for_each(|c| c.unread.set(false));
        let wanted: Vec<String> = desk.chats.iter().map(|c| c.name.clone()).collect();
        let db = db();
        for (opened, read) in [(12, 12), (0, 12)] {
            let mut count = Count::default();
            desk.chats.iter().for_each(|c| c.opened.set(0));
            desk.open.set(None);
            assert_eq!(read_chats(&desk, &db, whatsapp(), wanted.clone(), &mut count).unwrap(), End::Done);
            assert_eq!((desk.read(), count.0), (opened, read));
        }
        let at = |day: u32, hour: u32| {
            let day = chrono::NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(hour, 0, 0).unwrap();
            day.and_local_timezone(chrono::Local).unwrap().timestamp_millis()
        };
        assert!(is_older(at(3, 0), at(4, 9), at(4, 10)) && is_older(at(4, 9), at(4, 9), at(4, 10)));
        // On the day it was looked at more can have come later, and the list says no hour any more
        assert!(!is_older(at(4, 0), at(4, 9), at(4, 10)) && is_older(at(4, 0), at(4, 9), at(5, 10)));
        assert!(!is_older(at(4, 12), at(4, 9), at(4, 10)) && !is_older(at(5, 0), at(4, 9), at(4, 10)));
        // A call moves a chat up without a message
        assert!(is_older(at(5, 0), at(4, 9), at(6, 10)));
    }

    #[test]
    fn what_does_not_open_behind_other_windows_gets_the_mouse() {
        let mut desk = MadeUp::new(12, 30);
        desk.works_behind = true;
        desk.insisted.set(true);
        desk.presses.set(4);
        let wanted: Vec<String> = desk.chats.iter().filter(|c| !c.unread.get()).map(|c| c.name.clone()).collect();
        let (db, mut count) = (db(), Count::default());
        assert_eq!(read_chats(&desk, &db, whatsapp(), wanted.clone(), &mut count).unwrap(), End::Done);
        assert_eq!((desk.read(), count.0, count.3), (wanted.len(), wanted.len(), 0));
    }

    #[test]
    fn older_messages_that_only_load_in_front_are_not_forgotten() {
        let mut desk = MadeUp::new(6, 60);
        (desk.works_behind, desk.program) = (true, "chrome.exe");
        let wanted: Vec<String> = desk.chats.iter().filter(|c| !c.unread.get()).map(|c| c.name.clone()).collect();
        let (db, mut count) = (db(), Count::default());
        assert_eq!(read_chats(&desk, &db, whatsapp(), wanted, &mut count).unwrap(), End::Done);
        assert_eq!((count.0, count.3), (5, 0));
        let known = db.known_chats().unwrap();
        for (i, chat) in desk.chats.iter().enumerate().filter(|(_, c)| !c.unread.get()) {
            assert_eq!(known.iter().find(|k| k.title == chat.name).unwrap().messages as usize, 60 + i);
        }
    }

    #[test]
    fn messages_are_never_saved_under_the_name_of_another_chat() {
        let mut desk = MadeUp::new(3, 60);
        (desk.works_behind, desk.program, desk.frozen) = (true, "slack.exe", Some(0));
        desk.open.set(Some(0));
        let wanted: Vec<String> = desk.chats.iter().skip(1).map(|c| c.name.clone()).collect();
        let (db, mut count) = (db(), Count::default());
        desk.is_busy = true;
        assert_eq!(read_chats(&desk, &db, whatsapp(), wanted.clone(), &mut count).unwrap(), End::Stuck(wanted.clone()));
        assert!(db.known_chats().unwrap().is_empty());
        // In front they are really there
        desk.is_busy = false;
        assert_eq!(read_chats(&desk, &db, whatsapp(), wanted, &mut count).unwrap(), End::Done);
        let mut read: Vec<_> = db.known_chats().unwrap().iter().map(|k| (k.title.clone(), k.messages)).collect();
        read.sort();
        assert_eq!(read, [("Friend 01".into(), 61), ("Friend 02".into(), 62)]);
    }

    #[test]
    fn nothing_comes_to_the_front_while_the_user_works() {
        let mut desk = MadeUp::new(3, 60);
        (desk.works_behind, desk.program, desk.is_busy) = (true, "chrome.exe", true);
        let wanted: Vec<String> = desk.chats.iter().map(|c| c.name.clone()).collect();
        let (db, mut count) = (db(), Count::default());
        // The newest messages are saved, and the chats stay lined up for the older ones
        assert_eq!(read_chats(&desk, &db, whatsapp(), wanted.clone(), &mut count).unwrap(), End::Deep(wanted));
        assert_eq!((desk.raised.get(), count.0, db.known_chats().unwrap().len()), (0, 0, 3));
    }

    #[test]
    #[ignore = "opens the app READ_APP if it is closed"]
    fn a_closed_app_opens_behind_the_others() {
        let app = by_name(&std::env::var("READ_APP").unwrap()).unwrap();
        let find = || RealDesk::default().window(app);
        let front = || system::windows().into_iter().find(system::is_in_front).map(|w| w.id);
        println!("OPEN {} INSTALLED {}", find().is_some(), installed().contains(app.name));
        let (before, start) = (front(), Instant::now());
        open_app(app);
        let window = find().expect("it is open now");
        println!("TOOK {:.1?} SAME FRONT {} SEEN {}", start.elapsed(), front() == before, system::is_seen(&window));
    }

    /// The real app of the user where it is, into a database that is thrown away.
    struct Covered(RealDesk);

    impl Desk for Covered {
        fn window(&self, app: &App) -> Option<Window> {
            self.0.window(app)
        }
        fn look(&self, window: &Window) -> Result<View> {
            self.0.look(window)
        }
        fn title(&self, window: &Window) -> String {
            self.0.title(window)
        }
        fn copy(&self, window: &Window, areas: &[Area], sharp: bool) -> Vec<Option<Vec<u8>>> {
            let copies = self.0.copy(window, areas, sharp);
            if sharp {
                println!("PHOTOS {} of {}", copies.iter().flatten().count(), copies.len());
            }
            copies
        }
        fn press(&self, at: usize) -> bool {
            self.0.press(at)
        }
        fn pick(&self, at: usize) -> bool {
            self.0.pick(at)
        }
        fn show(&self, at: usize) -> bool {
            self.0.show(at)
        }
        fn click(&self, _: (i32, i32)) -> bool {
            panic!("the mouse is not needed here")
        }
        fn scroll(&self, _: (i32, i32), _: i32) -> bool {
            panic!("the mouse is not needed here")
        }
        fn raise(&self, _: &Window) -> bool {
            false
        }
        fn stay_behind(&self, window: &Window) -> bool {
            self.0.stay_behind(window)
        }
        fn is_behind(&self) -> bool {
            self.0.is_behind()
        }
        fn may_raise(&self) -> bool {
            false
        }
        fn put_back(&self, window: &Window) {
            self.0.put_back(window);
        }
        fn user_is_back(&self) -> bool {
            self.0.user_is_back()
        }
        fn wait(&self, time: Duration) {
            self.0.wait(time);
        }
    }

    /// READ_APP is the app and READ_MOST how many chats, only ones that were read already. Prints only numbers.
    #[test]
    #[ignore = "opens chats in the real app, but nothing is written or sent"]
    fn a_real_app_is_read_behind_other_windows() {
        #[cfg(windows)]
        {
            #[link(name = "user32")]
            unsafe extern "system" {
                fn SetProcessDpiAwarenessContext(context: isize) -> i32;
            }
            unsafe { SetProcessDpiAwarenessContext(-4) };
        }
        struct Tell(Instant);
        impl Follow for Tell {
            fn chat(&mut self, title: &str, new: usize) {
                println!("READ {} letters, {new} messages, {:.1?}", title.chars().count(), self.0.elapsed());
            }
            fn missed(&mut self, _: &str) {
                println!("MISSED {:.1?}", self.0.elapsed());
            }
            fn gone(&mut self) {
                println!("GONE");
            }
            fn is_stopped(&self) -> bool {
                self.0.elapsed() > Duration::from_secs(90)
            }
        }
        let app = by_name(&std::env::var("READ_APP").unwrap()).unwrap();
        let most = std::env::var("READ_MOST").ok().and_then(|m| m.parse().ok()).unwrap_or(4);
        let (desk, start) = (Covered(RealDesk { is_wanted: true, ..Default::default() }), Instant::now());
        let window = desk.window(app).unwrap();
        println!("SEEN {}", system::is_seen(&window));
        let title = || open_chat(app, &desk.look(&window).unwrap(), &desk.title(&window)).map(|o| o.talk.title);
        let before = title();
        let all = all_chats(&desk, app, 150).unwrap();
        println!("LIST {} in {:.1?}", all.len(), start.elapsed());
        let wanted = all.iter().filter(|e| !e.unread).take(most).map(key).collect();
        let (start, db) = (Instant::now(), db());
        let end = read_chats(&desk, &db, app, wanted, &mut Tell(start));
        println!("END {} in {:.1?}, back {}", matches!(end, Ok(End::Done)), start.elapsed(), title() == before);
        db.known_chats().unwrap().iter().for_each(|k| println!("KNOWN {}", k.messages));
    }

    /// The real mouse and the real screen, but only a page made for tests, never an app of the user.
    struct OnlyTests(RealDesk);

    impl Desk for OnlyTests {
        fn window(&self, app: &App) -> Option<Window> {
            system::windows().into_iter().find(|w| {
                w.program.eq_ignore_ascii_case("msedge.exe") && app_of(&w.program, &w.title).is_some_and(|a| a.name == app.name)
            })
        }

        fn look(&self, window: &Window) -> Result<View> {
            self.0.look(window)
        }

        fn title(&self, window: &Window) -> String {
            self.0.title(window)
        }

        fn copy(&self, window: &Window, areas: &[Area], sharp: bool) -> Vec<Option<Vec<u8>>> {
            self.0.copy(window, areas, sharp)
        }

        fn press(&self, at: usize) -> bool {
            self.0.press(at)
        }

        fn click(&self, at: (i32, i32)) -> bool {
            self.0.click(at)
        }

        fn scroll(&self, at: (i32, i32), notches: i32) -> bool {
            self.0.scroll(at, notches)
        }

        fn raise(&self, window: &Window) -> bool {
            self.0.raise(window)
        }

        fn put_back(&self, window: &Window) {
            self.0.put_back(window);
        }

        fn user_is_back(&self) -> bool {
            self.0.user_is_back()
        }

        fn wait(&self, time: Duration) {
            self.0.wait(time);
        }
    }

    /// READ_APP is the app the page in Edge copies.
    #[test]
    #[ignore = "needs a made-up page in Edge and the mouse"]
    fn a_page_is_read_with_the_mouse() {
        struct Tell;
        impl Follow for Tell {
            fn chat(&mut self, title: &str, new: usize) {
                println!("READ {title} {new}");
            }
            fn unread(&mut self, key: &str) {
                println!("UNREAD {key}");
            }
            fn missed(&mut self, title: &str) {
                println!("MISSED {title}");
            }
            fn gone(&mut self) {
                println!("GONE");
            }
            fn is_stopped(&self) -> bool {
                false
            }
        }
        let app = by_name(&std::env::var("READ_APP").unwrap()).unwrap();
        let desk = OnlyTests(RealDesk { is_asked: true, ..Default::default() });
        let start = Instant::now();
        let all = all_chats(&desk, app, 150).unwrap();
        println!("LIST {} in {:.1?}", all.len(), start.elapsed());
        all.iter().for_each(|e| println!("ENTRY {}", e.title));
        let (start, db) = (Instant::now(), db());
        let end = read_chats(&desk, &db, app, all.iter().map(key).collect(), &mut Tell);
        println!("END {end:?} in {:.1?}", start.elapsed());
        db.known_chats().unwrap().iter().for_each(|k| println!("KNOWN {} {}", k.messages, k.title));
    }

    /// Prints what stands in the page in Edge.
    #[test]
    fn a_picture_of_another_chat_is_noticed() {
        let area = |top: i32| Area { left: 10, top, right: 200, bottom: top + 20 };
        let line = |text: &str, top: i32| (long_words(text), area(top));
        let places = [line("Arvind Rao", 100), line("the tickets are here", 130), line("Forwarded", 400)];
        let seen = |text: &str, y: f32| (long_words(text), y);
        assert!(is_in_place(&places, &[seen("Arvind Rao", 111.0), seen("the tickets are herc", 139.0)]));
        // The same chat, but scrolled in the meantime
        assert!(!is_in_place(&places, &[seen("Arvind Rao", 171.0), seen("the tickets are here", 200.0)]));
        assert!(!is_in_place(&places, &[seen("Follow this link", 111.0), seen("Forwarded", 410.0)]));
        assert!(!is_in_place(&[], &[seen("Arvind", 111.0)]) && !is_in_place(&places, &[]));
    }

    #[test]
    fn the_list_of_chats_says_nothing_about_a_photo() {
        let line = |left: i32, right: i32| ("Yesterday".to_string(), Area { left, top: 100, right, bottom: 120 });
        let lines = [line(290, 340), line(407, 560), line(700, 1240)];
        let kept = |photo: i32| lines.iter().filter(|(_, a)| a.left > beside_list(photo, &lines)).count();
        // One from someone else on the left, and one of the user on the right
        assert_eq!((kept(407), kept(423), kept(1000)), (2, 2, 1));
    }

    #[test]
    #[ignore = "looks at the real windows and prints only numbers"]
    fn real_windows_are_painted() {
        // The app itself gets real pixels, a test only if it asks
        #[cfg(windows)]
        {
            #[link(name = "user32")]
            unsafe extern "system" {
                fn SetProcessDpiAwarenessContext(context: isize) -> i32;
            }
            unsafe { SetProcessDpiAwarenessContext(-4) };
        }
        for window in system::windows() {
            let Some(app) = app_of(&window.program, &window.title) else { continue };
            let desk = RealDesk::default();
            let Ok(view) = desk.look(&window) else { continue };
            let page = view.page();
            let middle = Area { left: page.left + page.width() / 2, top: page.top + page.height() / 3, right: page.right, bottom: page.bottom };
            let time = Instant::now();
            let copy = desk.copy(&window, &[middle], true);
            println!("{}: {} lines, painted {}, {:?}", app.name, desk.lines.borrow().len(), copy[0].is_some(), time.elapsed());
        }
    }

    #[test]
    #[ignore = "needs a made-up page in Edge"]
    fn a_page_is_shown() {
        let app = by_name(&std::env::var("READ_APP").unwrap()).unwrap();
        let desk = OnlyTests(RealDesk::default());
        let window = desk.window(app).unwrap();
        desk.look(&window).unwrap();
        desk.wait(Duration::from_secs(1));
        let view = desk.look(&window).unwrap();
        for n in &view.0 {
            println!("NODE {}{:?} {:?} {:?} {}", "  ".repeat(n.depth as usize), n.kind, n.area, n.name, n.is_hidden);
        }
        println!("OPEN {:?}", open_chat(app, &view, &desk.title(&window)).map(|o| (o.talk.title, o.messages.len())));
    }

    #[derive(Default)]
    struct Count(usize, usize, Vec<String>, usize);

    impl Follow for Count {
        fn chat(&mut self, _: &str, new: usize) {
            self.0 += 1;
            self.1 += new;
        }

        fn unread(&mut self, key: &str) {
            self.2.push(key.into());
        }

        fn missed(&mut self, _: &str) {
            self.3 += 1;
        }

        fn gone(&mut self) {
            self.3 += 1;
        }

        fn is_stopped(&self) -> bool {
            false
        }
    }

    fn db() -> Db {
        Db::open(Path::new(":memory:"), &Key::for_tests()).unwrap()
    }

    fn whatsapp() -> &'static App {
        by_name("WhatsApp").unwrap()
    }

    struct UnreadToo(Count);

    impl Follow for UnreadToo {
        fn chat(&mut self, title: &str, new: usize) {
            self.0.chat(title, new);
        }

        fn is_stopped(&self) -> bool {
            false
        }

        fn may_open_unread(&self) -> bool {
            true
        }
    }

    #[test]
    fn unread_chats_are_opened_if_the_user_says_so() {
        let (desk, db) = (MadeUp { unread_too: true, ..MadeUp::new(30, 50) }, db());
        let all = all_chats(&desk, whatsapp(), 150).unwrap();
        let mut follow = UnreadToo(Count::default());
        let end = read_chats(&desk, &db, whatsapp(), all.iter().map(key).collect(), &mut follow).unwrap();
        assert_eq!((end, desk.read(), follow.0.0), (End::Done, 30, 30));
    }

    #[test]
    fn an_app_that_is_still_starting_is_waited_for() {
        let desk = MadeUp { starting: Cell::new(8), ..MadeUp::new(5, 5) };
        assert_eq!(all_chats(&desk, whatsapp(), 150).unwrap().len(), 5);
    }

    #[test]
    fn a_long_list_is_read_from_its_top() {
        let desk = MadeUp { unread_too: true, reach: Cell::new(900), ..MadeUp::new(90, 5) };
        desk.scrolled.set(desk.furthest());
        let wanted = desk.chats.iter().map(|c| c.name.clone()).collect();
        let mut follow = UnreadToo(Count::default());
        let end = read_chats(&desk, &db(), whatsapp(), wanted, &mut follow).unwrap();
        assert_eq!(end, End::Done);
        assert!(desk.chats.iter().all(|c| c.opened.get() == 1));
    }

    #[test]
    fn a_button_over_a_chat_is_not_clicked() {
        let page = view(
            "page 0,0 1280x672 \"x\"\n  button 141,265 147x29 \"Unread mentions\"\n  item 79,268 273x29 \"\"\n    button 90,270 240x20 \"help\"\n",
        );
        let entry = |at: usize| Entry { at, area: page.0[at].area, ..Default::default() };
        let (x, y) = free_spot(&page, &entry(2));
        assert!(x < 141 && x > 79 && (268..297).contains(&y), "{x} {y}");
    }

    #[test]
    fn every_ticked_chat_is_read_to_its_start() {
        let (desk, db) = (MadeUp::new(30, 50), db());
        let all = all_chats(&desk, whatsapp(), 150).unwrap();
        assert_eq!(all.len(), 30);
        assert_eq!(all.iter().filter(|e| e.unread).count(), 3);
        let wanted: Vec<String> = all.into_iter().map(|e| e.title).collect();
        let mut count = Count::default();
        assert_eq!(read_chats(&desk, &db, whatsapp(), wanted.clone(), &mut count).unwrap(), End::Done);
        assert_eq!((desk.read(), count.0, desk.raised.get()), (27, 27, 0));
        // Unread ones were never opened
        assert!(desk.chats.iter().all(|c| c.opened.get() == usize::from(!c.unread.get())));
        assert_eq!((count.2, count.3), (["Friend 03", "Friend 13", "Friend 23"].map(String::from).to_vec(), 0));
        let should: usize = desk.chats.iter().filter(|c| !c.unread.get()).map(|c| c.messages).sum();
        assert_eq!(count.1, should);
        assert_eq!(db.app_counts().unwrap()[0].messages as usize, should);

        // The second time only what is new is looked at
        desk.scrolls.set(0);
        desk.chats.iter().for_each(|c| c.loaded.set(20));
        let mut count = Count::default();
        assert_eq!(read_chats(&desk, &db, whatsapp(), wanted, &mut count).unwrap(), End::Done);
        assert_eq!((count.0, count.1), (27, 0));
        assert!(desk.scrolls.get() < 27 * 3, "{} scrolls", desk.scrolls.get());
    }

    #[test]
    fn it_stops_when_the_user_is_back_and_goes_on_later() {
        let (desk, db) = (MadeUp::new(12, 30), db());
        desk.chats.iter().for_each(|c| c.unread.set(false));
        let wanted: Vec<String> = desk.chats.iter().map(|c| c.name.clone()).collect();
        desk.patience.set(14);
        let mut count = Count::default();
        let End::Left(left) = read_chats(&desk, &db, whatsapp(), wanted, &mut count).unwrap() else { panic!() };
        assert!(count.0 > 0 && left.len() + count.0 == 12, "{} read, {} left", count.0, left.len());
        desk.patience.set(i32::MAX);
        assert_eq!(read_chats(&desk, &db, whatsapp(), left, &mut count).unwrap(), End::Done);
        assert_eq!(count.0, 12);
        let should: usize = desk.chats.iter().map(|c| c.messages).sum();
        assert_eq!(db.app_counts().unwrap()[0].messages as usize, should);
    }

    #[test]
    fn it_stops_after_three_chats_if_nothing_can_be_read() {
        let (mut desk, db) = (MadeUp::new(12, 30), db());
        let wanted: Vec<String> = desk.chats.iter().map(|c| c.name.clone()).collect();
        (0..12).for_each(|i| desk.chats[i].is_empty = true);
        let error = read_chats(&desk, &db, whatsapp(), wanted.clone(), &mut Count::default()).unwrap_err().to_string();
        assert!(error.starts_with("I opened Friend 00, Friend 01 and Friend 02 in WhatsApp but"), "{error}");
        assert!(error.contains("untick them") && (desk.read(), desk.raised.get()) == (3, 0), "{error}");
        // One alone is told too
        let one = read_chats(&desk, &db, whatsapp(), vec!["Friend 01".into()], &mut Count::default());
        assert!(one.unwrap_err().to_string().starts_with("I opened Friend 01 in WhatsApp but"));
        // An empty one at the start or in between holds nothing up, eight in a row do
        (0..12).for_each(|i| desk.chats[i].is_empty = i == 0 || i == 4);
        let mut count = Count::default();
        assert_eq!(read_chats(&desk, &db, whatsapp(), wanted.clone(), &mut count).unwrap(), End::Done);
        assert_eq!((count.0, count.2.len(), count.3), (10, 1, 1));
        desk.chats[0].is_empty = false;
        desk.chats.iter().for_each(|c| c.opened.set(0));
        (5..12).for_each(|i| desk.chats[i].is_empty = true);
        let db = self::db();
        let error = read_chats(&desk, &db, whatsapp(), wanted, &mut Count::default()).unwrap_err().to_string();
        assert!(error.starts_with("I opened Friend 04, Friend 05 and 6 others") && error.contains("is saved"), "{error}");
        assert_eq!((desk.chats[6].opened.get(), desk.chats[11].opened.get()), (1, 1));
    }

    #[test]
    fn unusual_chats_are_read_too() {
        let (mut desk, db) = (MadeUp::new(6, 30), db());
        desk.chats.iter().for_each(|c| c.unread.set(false));
        desk.chats[0].head = Some("Friend 00 from the football team".into());
        desk.chats[1].is_closed = true;
        desk.chats[2].name = "\u{1f389}\u{1f389}".into();
        // The first click only brings the window to the front
        desk.lost.set(1);
        let wanted: Vec<String> = desk.chats.iter().map(|c| c.name.clone()).collect();
        let mut count = Count::default();
        assert_eq!(read_chats(&desk, &db, whatsapp(), wanted, &mut count).unwrap(), End::Done);
        assert_eq!((count.0, count.3), (6, 0));
        assert!(desk.chats.iter().all(|c| c.opened.get() == 1));
        assert_eq!(count.1, desk.chats.iter().map(|c| c.messages).sum::<usize>());
    }

    #[test]
    fn no_chat_is_jumped_over() {
        for notch in [40, 100, 170, 300, 400] {
            let desk = MadeUp::new(40, 25);
            desk.chats.iter().for_each(|c| c.unread.set(false));
            desk.notch.set(notch);
            assert_eq!(all_chats(&desk, whatsapp(), 150).unwrap().len(), 40, "{notch}");
            let wanted: Vec<String> = desk.chats.iter().map(|c| c.name.clone()).collect();
            let mut count = Count::default();
            assert_eq!(read_chats(&desk, &db(), whatsapp(), wanted, &mut count).unwrap(), End::Done);
            assert_eq!((count.0, count.3), (40, 0), "{notch}");
        }
    }

    #[test]
    fn unread_chats_are_read_after_the_user_opened_them() {
        let (desk, db) = (MadeUp::new(8, 30), db());
        let window = desk.window(whatsapp()).unwrap();
        desk.scrolled.set(0);
        let look = |later: &[String]| glance(&desk, &db, whatsapp(), &window, later).unwrap();
        let later = vec!["Friend 03".to_string()];
        assert!(look(&later).behind.is_empty());
        desk.chats[3].unread.set(false);
        assert_eq!(look(&later).behind, later);
        assert!(look(&[]).behind.is_empty());
    }

    #[test]
    fn two_chats_with_one_title_stay_two() {
        let (mut desk, db) = (MadeUp::new(6, 30), db());
        // The messages of the second one have other numbers, so they stand at other times
        desk.chats[4].name = "Friend 01".into();
        desk.chats[4].messages = 200;
        desk.chats.iter().for_each(|c| c.unread.set(false));
        let all = all_chats(&desk, whatsapp(), 150).unwrap();
        // This list shows the same for both, a real one mostly does not
        assert_eq!(all.len(), 5);
        let wanted = vec!["Friend 01".to_string()];
        let mut count = Count::default();
        read_chats(&desk, &db, whatsapp(), wanted, &mut count).unwrap();
        assert_eq!((count.0, desk.chats[1].opened.get(), desk.chats[4].opened.get()), (1, 1, 0));
    }

    #[test]
    fn only_sharp_parts_are_cut_out() {
        let noise = |x: u32, y: u32| image::Rgba([(x * 37 + y * 91) as u8, (x * y) as u8, (x * 13) as u8, 255]);
        let sharp = image::RgbaImage::from_fn(300, 300, noise);
        assert!(cut_out(&sharp, (10, 10), (200, 200), true).is_some());
        // Not all of it is there
        assert!(cut_out(&sharp, (150, 10), (200, 200), true).is_none());
        assert!(cut_out(&sharp, (-5, 10), (200, 200), true).is_none());
        let soft = image::RgbaImage::from_fn(300, 300, |x, y| image::Rgba([(x / 3) as u8, (y / 3) as u8, 90, 255]));
        assert!(cut_out(&soft, (10, 10), (200, 200), true).is_none());
        assert!(cut_out(&soft, (10, 10), (200, 200), false).is_some());
        let blank = image::RgbaImage::from_pixel(300, 300, image::Rgba([20, 20, 20, 255]));
        assert!(cut_out(&blank, (10, 10), (200, 200), false).is_none());
    }

    #[test]
    fn the_right_chat_is_opened_for_a_reply() {
        let desk = MadeUp::new(30, 50);
        // Here the user asked for the chat themself, so it may be unread too
        desk.chats.iter().for_each(|c| c.unread.set(false));
        for name in ["Friend 27", "Friend 02", "friend 02", "Friend 15"] {
            desk.in_box.set(false);
            open_box_of(&desk, whatsapp(), name).unwrap();
            let open = &desk.chats[desk.open.get().unwrap()];
            assert!(desk.in_box.get() && open.name.eq_ignore_ascii_case(name));
        }
        // It was open already
        assert_eq!(desk.chats[2].opened.get(), 1);
        desk.in_box.set(false);
        assert!(open_box_of(&desk, whatsapp(), "Someone else").is_err());
        assert!(!desk.in_box.get());
        // The user takes the mouse
        desk.patience.set(0);
        assert!(open_box_of(&desk, whatsapp(), "Friend 28").is_err());
        assert!(!desk.in_box.get());
    }

    struct Mail {
        from: &'static str,
        subject: &'static str,
        text: &'static str,
        unread: Cell<bool>,
        opened: Cell<usize>,
    }

    /// A pretend Gmail. Everything is pressed without the mouse.
    struct MadeUpMail {
        mails: Vec<Mail>,
        open: Cell<Option<usize>>,
        can_mark: bool,
        replied: Cell<bool>,
    }

    impl MadeUpMail {
        fn new(can_mark: bool) -> Self {
            let mail = |from, subject, text, unread| Mail {
                from,
                subject,
                text,
                unread: Cell::new(unread),
                opened: Cell::new(0),
            };
            let mails = vec![
                mail("Riya Sen", "Rent for January", "Is 42,000 fine?", true),
                mail("Dev", "Invoice 12", "Please find it attached.", false),
                mail("Meera Pillai", "Office lease", "When does it end?", true),
            ];
            Self { mails, open: Cell::new(None), can_mark, replied: Cell::new(false) }
        }

        fn page(&self) -> String {
            let Some(mail) = self.open.get().map(|i| &self.mails[i]) else {
                let mut page = "page 0,0 1280x700\n".to_string();
                for (i, mail) in self.mails.iter().enumerate() {
                    let top = 100 + i * 40;
                    let (row, name, subject) =
                        if mail.unread.get() { ("zE", "zF", "bqe") } else { ("yO", "yP", "bog") };
                    page += &format!(
                        "  row#:{i}.zA.{row} 300,{top} 900x40\n    group.{name} 340,{top} 80x20 \"{}\"\n    group.{subject} 440,{top} 80x20 \"{}\"\n",
                        mail.from, mail.subject
                    );
                }
                return page;
            };
            let mark = if self.can_mark { "  button 700,60 30x30 \"Mark as unread\"\n" } else { "" };
            format!(
                "page 0,0 1280x700\n  button 300,60 30x30 \"Back to Inbox\"\n{mark}  heading.hP 300,100 400x30 \"{}\"
  group.adn.ads 300,140 800x200\n    group.gD 340,150 80x20 \"{1}\"\n      text 340,150 80x20 \"{1}\"
    group.g3 900,150 180x20 \"Thu, Dec 24, 10:45 PM (2 days ago)\"\n    group.a3s.aiL 340,180 700x100
      text 340,180 300x20 \"{2}\"\n  link 340,400 80x30 \"Reply\"\n",
                mail.subject, mail.from, mail.text
            )
        }
    }

    impl Desk for MadeUpMail {
        fn window(&self, _: &App) -> Option<Window> {
            let title = match self.open.get() {
                Some(i) => format!("{} - arvind@falconbooks.example - Gmail", self.mails[i].subject),
                None => "Inbox (2) - arvind@falconbooks.example - Gmail".into(),
            };
            Some(Window { id: 1, title, program: "chrome.exe".into(), is_minimized: false })
        }

        fn look(&self, _: &Window) -> Result<View> {
            Ok(view(&self.page()))
        }

        fn press(&self, at: usize) -> bool {
            let view = view(&self.page());
            let node = &view.0[at];
            match (self.open.get(), node.name.as_str()) {
                (Some(_), "Back to Inbox") => self.open.set(None),
                (Some(i), "Mark as unread") => {
                    self.mails[i].unread.set(true);
                    self.open.set(None);
                }
                (Some(_), "Reply") => self.replied.set(true),
                (None, _) => {
                    let mail = (node.area.top as usize - 100) / 40;
                    self.mails[mail].unread.set(false);
                    self.mails[mail].opened.set(self.mails[mail].opened.get() + 1);
                    self.open.set(Some(mail));
                }
                _ => return false,
            }
            true
        }

        fn click(&self, _: (i32, i32)) -> bool {
            panic!("mails are read without the mouse")
        }

        fn scroll(&self, _: (i32, i32), _: i32) -> bool {
            panic!("mails are read without the mouse")
        }

        fn raise(&self, _: &Window) -> bool {
            true
        }

        fn put_back(&self, _: &Window) {}

        fn user_is_back(&self) -> bool {
            false
        }

        fn wait(&self, _: Duration) {}
    }

    #[test]
    fn new_mails_are_read_and_stay_unread() {
        let gmail = by_name("Gmail").unwrap();
        let (desk, db) = (MadeUpMail::new(true), db());
        let (mut rows, mut may) = (Vec::new(), true);
        let read = |rows: &mut Vec<String>, may: &mut bool| {
            read_inbox(&desk, &db, gmail, rows, may, &mut Count::default()).unwrap();
        };
        read(&mut rows, &mut may);
        let told: Vec<_> = desk.mails.iter().map(|m| (m.unread.get(), m.opened.get())).collect();
        assert_eq!(told, [(true, 1), (false, 1), (true, 1)]);
        assert_eq!(db.app_counts().unwrap()[0].messages, 3);
        // Nothing is opened twice, also after the user read one
        desk.mails[0].unread.set(false);
        read(&mut rows, &mut may);
        assert!(may && desk.mails.iter().all(|m| m.opened.get() == 1));

        // Where a mail can't be made unread again only one is lost
        let (desk, mut rows) = (MadeUpMail::new(false), Vec::new());
        read_inbox(&desk, &db, gmail, &mut rows, &mut may, &mut Count::default()).unwrap();
        assert!(!may);
        assert_eq!(desk.mails.iter().filter(|m| m.unread.get()).count(), 1);
    }

    #[test]
    fn a_reply_opens_under_the_right_mail() {
        let gmail = by_name("Gmail").unwrap();
        let desk = MadeUpMail::new(true);
        open_reply(&desk, gmail, "Office lease", "Meera Pillai").unwrap();
        assert_eq!((desk.open.get(), desk.replied.get()), (Some(2), true));
        let desk = MadeUpMail::new(true);
        assert!(open_reply(&desk, gmail, "Something else", "Meera Pillai").is_err());
        assert!(!desk.replied.get());
    }

    #[test]
    fn files_are_read_once_and_then_only_what_is_new() {
        let home = std::env::temp_dir().join(format!("entopia-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let now = chrono::Utc::now().timestamp() - 978_307_200;
        let (source, write) = files::made_up(&home);
        write(&format!(
            "INSERT INTO ZWACHATSESSION VALUES (1, '1@s.whatsapp.net', 'Riya Sen', 0, 2, {now}, 0),
                 (2, '2@s.whatsapp.net', 'Kiran', 0, 0, {now} - 50, 0);
             INSERT INTO ZWAMESSAGE VALUES (1, 1, 'A', 0, {now} - 9, 'are you at the gate', 0, NULL, NULL),
                 (2, 1, 'B', 1, {now}, 'two minutes', 0, NULL, NULL), (3, 2, 'C', 0, {now} - 50, 'ok', 0, NULL, NULL);"
        ));
        let db = db();
        let read = |wanted: &[&str]| {
            let mut told = Told::default();
            let wants = |c: &files::Chat| wanted.contains(&c.talk.title.as_str());
            read_files(&db, &source, &home.join("own"), &wants, &mut told).unwrap();
            told.0
        };
        assert_eq!(read(&["Riya Sen"]), 2);
        assert_eq!(read(&["Riya Sen"]), 0);
        write(&format!(
            "INSERT INTO ZWAMESSAGE VALUES (4, 1, 'D', 0, {now} + 5, 'here', 0, NULL, NULL);
             UPDATE ZWACHATSESSION SET ZLASTMESSAGEDATE = {now} + 5 WHERE Z_PK = 1;"
        ));
        assert_eq!(read(&["Riya Sen", "Kiran"]), 2);
        db.never_read("WhatsApp", "Kiran").unwrap();
        write(&format!("UPDATE ZWACHATSESSION SET ZLASTMESSAGEDATE = {now} + 9 WHERE Z_PK = 2;"));
        assert_eq!(read(&["Kiran"]), 0);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[derive(Default)]
    struct Told(usize);

    impl Follow for Told {
        fn chat(&mut self, _: &str, new: usize) {
            self.0 += new;
        }

        fn is_stopped(&self) -> bool {
            false
        }
    }
}
