//! "Read my WhatsApp" and the like. The first time it goes through the chats the user picked. After that it keeps
//! looking at what the window shows, and catches up on the rest while nobody is at the computer.
use super::files::{self, Source};
use super::node::{View, bare};
use super::system::{self, Window};
use super::{App, Entry, Open, Way, app_of, by_name, list, mail, open_chat};
use crate::core::Core;
use crate::db::Db;
use crate::messages::{Known, Talk};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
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
}

/// What the window shows about an app.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    name: &'static str,
    /// Reads by itself, or only what the user looks at
    opens: bool,
    is_mail: bool,
    is_open: bool,
    /// On this computer the messages can be read without the app
    from_files: bool,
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
    /// looking, reading, paused, done or failed. Empty if nothing goes on.
    pub state: &'static str,
    pub done: usize,
    pub total: usize,
    pub messages: usize,
    /// The chat it is in, or what went wrong
    pub text: String,
}

/// A chat the user can tick.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Pick {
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
    /// Asked for by the user, or found while nobody was there
    asked: bool,
}

#[derive(Default)]
pub struct Reader {
    job: Mutex<Option<Job>>,
    progress: Mutex<Progress>,
    /// Chats with something new that the list does not show in full
    behind: Mutex<HashMap<&'static str, Vec<String>>>,
    caught_up: Mutex<HashMap<&'static str, Instant>>,
    /// When the files of an app last changed
    stamps: Mutex<HashMap<&'static str, i64>>,
    stop: AtomicBool,
    wake: Notify,
    /// Only one thing can use the mouse
    hands: tokio::sync::Mutex<()>,
}

/// The screen and the mouse, so tests can bring their own.
pub trait Desk {
    fn window(&self, app: &App) -> Option<Window>;
    fn look(&self, window: &Window) -> Result<View>;
    /// Presses something from the last look, without the mouse.
    fn press(&self, at: usize) -> bool;
    fn click(&self, at: (i32, i32)) -> bool;
    fn scroll(&self, at: (i32, i32), notches: i32) -> bool;
    fn raise(&self, window: &Window) -> bool;
    fn put_back(&self, window: &Window);
    fn user_is_back(&self) -> bool;
    fn wait(&self, time: Duration);
}

#[derive(Default)]
struct RealDesk {
    last: RefCell<Option<system::Snapshot>>,
    before: RefCell<Option<system::Before>>,
    /// The user just pressed a button for this and waits for it
    is_asked: bool,
}

impl RealDesk {
    /// From the sizes in a view to pixels of the screen.
    fn on_screen(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let scale = self.last.borrow().as_ref().map_or(1.0, |s| s.scale);
        ((x as f32 * scale).round() as i32, (y as f32 * scale).round() as i32)
    }
}

impl Desk for RealDesk {
    fn window(&self, app: &App) -> Option<Window> {
        system::windows().into_iter().find(|w| app_of(&w.program, &w.title).is_some_and(|a| a.name == app.name))
    }

    fn look(&self, window: &Window) -> Result<View> {
        let mut shot = system::snapshot(window.id)?;
        let view = std::mem::take(&mut shot.view);
        *self.last.borrow_mut() = Some(shot);
        Ok(view)
    }

    fn press(&self, at: usize) -> bool {
        self.last.borrow().as_ref().is_some_and(|s| s.press(at))
    }

    fn click(&self, at: (i32, i32)) -> bool {
        system::click(self.on_screen(at))
    }

    fn scroll(&self, at: (i32, i32), notches: i32) -> bool {
        system::scroll(self.on_screen(at), notches)
    }

    fn raise(&self, window: &Window) -> bool {
        let before = system::raise(window);
        let worked = before.is_some();
        *self.before.borrow_mut() = before;
        worked
    }

    fn put_back(&self, window: &Window) {
        if let Some(before) = self.before.borrow_mut().take() {
            system::put_back(window, before, system::user_is_back());
        }
    }

    fn user_is_back(&self) -> bool {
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
}

/// Follows a pass while it goes on.
trait Follow {
    fn chat(&mut self, title: &str, new: usize);
    fn is_stopped(&self) -> bool;
}

/// Goes down the list once and opens every chat that is wanted.
fn read_chats(desk: &dyn Desk, db: &Db, app: &App, wanted: Vec<String>, follow: &mut dyn Follow) -> Result<End> {
    let window = desk.window(app).with_context(|| format!("Open {} first", app.name))?;
    if !desk.raise(&window) {
        bail!("{} did not come to the front. Click on it, then try again", app.name);
    }
    let end = pass(desk, db, app, &window, wanted, follow);
    desk.put_back(&window);
    end
}

fn pass(
    desk: &dyn Desk,
    db: &Db,
    app: &App,
    window: &Window,
    wanted: Vec<String>,
    follow: &mut dyn Follow,
) -> Result<End> {
    let mut left: Vec<String> = wanted;
    let mut open_before = String::new();
    let mut walk = Walk::start(desk, app, window)?;
    loop {
        for entry in walk.visible() {
            let Some(place) = left.iter().position(|t| bare(t) == bare(&entry.title)) else { continue };
            if desk.user_is_back() || follow.is_stopped() {
                return Ok(End::Left(left));
            }
            // The view can be older than the last click, so the place is looked up again
            let view = desk.look(window)?;
            let now = list(app, &view).and_then(|l| l.entries.into_iter().find(|e| e.title == entry.title));
            let entry = now.unwrap_or(entry);
            if app.name == "WhatsApp" || !desk.press(entry.at) {
                desk.click(entry.area.middle());
            }
            let title = left.remove(place);
            let Some(open) = wait_for(desk, app, window, &entry.title, &open_before)? else { continue };
            open_before.clone_from(&open.talk.title);
            let quiet = entry.quiet;
            match read_open(desk, db, app, window, quiet, follow)? {
                Some(new) => follow.chat(&open.talk.title, new),
                None => {
                    left.insert(place.min(left.len()), title);
                    return Ok(End::Left(left));
                }
            }
        }
        if left.is_empty() || !walk.further()? {
            return Ok(End::Done);
        }
        if desk.user_is_back() || follow.is_stopped() {
            return Ok(End::Left(left));
        }
    }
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
}

impl<'a> Walk<'a> {
    fn start(desk: &'a dyn Desk, app: &'a App, window: &'a Window) -> Result<Self> {
        let nothing = || format!("I couldn't find your chats in {}. Check that you are signed in", app.name);
        let view = desk.look(window)?;
        let page = view.page();
        let first = list(app, &view).with_context(nothing)?;
        let near = first.entries.iter().map(|e| e.area).find(|a| a.top > page.top && a.bottom < page.bottom);
        let middle = (near.unwrap_or(first.area).middle().0, (page.top + page.bottom) / 2);
        desk.scroll(middle, 300);
        desk.wait(Duration::from_millis(500));
        let view = desk.look(window)?;
        let now = list(app, &view).with_context(nothing)?;
        let top = now.entries.iter().map(|e| e.area.top).filter(|t| *t > page.top).min().unwrap_or(now.area.top);
        Ok(Self { desk, app, window, entries: now.entries, top, bottom: page.bottom, middle })
    }

    fn visible(&self) -> Vec<Entry> {
        let is_visible = |e: &&Entry| e.area.top >= self.top - 4 && e.area.middle().1 < self.bottom - 6;
        self.entries.iter().filter(is_visible).cloned().collect()
    }

    /// Goes on by one screen. False at the end of the list.
    fn further(&mut self) -> Result<bool> {
        let before: Vec<String> = self.visible().into_iter().map(|e| e.title).collect();
        let notches = ((self.bottom - self.top) / 100 - 1).max(1);
        for _ in 0..2 {
            self.desk.scroll(self.middle, -notches);
            self.desk.wait(Duration::from_millis(450));
            let view = self.desk.look(self.window)?;
            self.entries = list(self.app, &view).map(|l| l.entries).unwrap_or_default();
            if self.visible().iter().any(|e| !before.contains(&e.title)) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn wait_for(desk: &dyn Desk, app: &App, window: &Window, title: &str, before: &str) -> Result<Option<Open>> {
    for turn in 0..16 {
        desk.wait(Duration::from_millis(300));
        let view = desk.look(window)?;
        let Some(open) = open_chat(app, &view, &window.title) else { continue };
        let is_it = bare(&open.talk.title) == bare(title);
        // Some lists shorten the name. A chat that was not open before the click is the right one too.
        let is_new = turn > 6 && !before.is_empty() && open.talk.title != before;
        if (is_it || is_new) && !open.messages.is_empty() {
            return Ok(Some(open));
        }
    }
    Ok(None)
}

/// Reads the open chat upwards until it meets what is known. Nothing if it had to stop.
fn read_open(
    desk: &dyn Desk,
    db: &Db,
    app: &App,
    window: &Window,
    quiet: bool,
    follow: &mut dyn Follow,
) -> Result<Option<usize>> {
    let mut new = 0;
    let mut newest = 0;
    let mut stuck = 0;
    let mut first: Option<(i64, usize)> = None;
    let far = chrono::Utc::now().timestamp_millis() - FAR_BACK;
    let mut talk: Option<Talk> = None;
    let mut seen = 0;
    for _ in 0..MOST_SCROLLS {
        let view = desk.look(window)?;
        let Some(mut open) = open_chat(app, &view, &window.title) else { break };
        open.talk.quiet |= quiet;
        if let Some(talk) = &talk {
            // Someone else's chat came up
            if talk.title != open.talk.title {
                break;
            }
        } else {
            seen = db.seen(&open.talk)?;
            talk = Some(open.talk.clone());
        }
        new += db.keep(&open.talk, &open.messages)?;
        newest = open.messages.iter().map(|m| m.time).max().unwrap_or(0).max(newest);
        let Some(oldest) = open.messages.first().map(|m| m.time) else { break };
        let is_enough = open.messages.len() >= MOST_MESSAGES || oldest < far;
        if is_enough || seen > 0 && oldest <= seen {
            break;
        }
        let now = (oldest, open.messages.len());
        if first == Some(now) {
            stuck += 1;
            // Nothing older comes, so this is where the chat starts
            if stuck > 3 {
                break;
            }
        } else {
            stuck = 0;
        }
        first = Some(now);
        if desk.user_is_back() || follow.is_stopped() {
            return Ok(None);
        }
        desk.scroll(open.area.middle(), 30);
        desk.wait(Duration::from_millis(350 + 250 * stuck));
    }
    if let Some(talk) = talk {
        db.set_seen(&talk, newest)?;
    }
    Ok(Some(new))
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
            let inside = view.find(entry.at + 1..view.whole(entry.at).end, |n| n.kind == super::node::Kind::Link);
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
        let inside = view.find(entry.at + 1..view.whole(entry.at).end, |n| n.kind == super::node::Kind::Link);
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
    let is_open = |view: &View| open_chat(app, view, &window.title).is_some_and(|o| bare(&o.talk.title) == bare(title));
    if !is_open(&desk.look(&window)?) {
        let press = |entry: &Entry| {
            if desk.user_is_back() {
                bail!("I stopped because you moved the mouse");
            }
            if app.name == "WhatsApp" || !desk.press(entry.at) {
                desk.click(entry.area.middle());
            }
            Ok(())
        };
        let seen = |walk: &Walk| walk.visible().into_iter().find(|e| bare(&e.title) == bare(title));
        let view = desk.look(&window)?;
        let page = view.page();
        let is_visible = |e: &Entry| e.area.top > page.top && e.area.bottom < page.bottom;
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
        node.kind == super::node::Kind::Box && node.area.middle().1 > (page.top + page.bottom) / 2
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
            let inside = view.find(entry.at + 1..view.whole(entry.at).end, |n| n.kind == super::node::Kind::Link);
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
    let window = desk.window(app).with_context(|| format!("Open {} first", app.name))?;
    if !desk.raise(&window) {
        bail!("{} did not come to the front. Click on it, then try again", app.name);
    }
    let walk = || -> Result<Vec<Entry>> {
        let mut walk = Walk::start(desk, app, &window)?;
        let mut all: Vec<Entry> = Vec::new();
        loop {
            for entry in std::mem::take(&mut walk.entries) {
                if !all.iter().any(|e| e.title == entry.title) {
                    all.push(entry.clone());
                }
                walk.entries.push(entry);
            }
            if all.len() >= most || desk.user_is_back() || !walk.further()? {
                desk.scroll(walk.middle, 300);
                return Ok(all);
            }
        }
    };
    let all = walk();
    desk.put_back(&window);
    all
}

/// Keeps what a window shows anyway, without touching it. Returns the chats it only knows a part of.
fn glance(desk: &dyn Desk, db: &Db, app: &App, window: &Window) -> Result<(usize, Vec<String>)> {
    let view = desk.look(window)?;
    let mut new = 0;
    if let Some(open) = open_chat(app, &view, &window.title).filter(|o| !o.messages.is_empty()) {
        new += db.keep(&open.talk, &open.messages)?;
        let (first, last) = (open.messages[0].time, open.messages.iter().map(|m| m.time).max().unwrap_or(0));
        let seen = db.seen(&open.talk)?;
        if seen > 0 && first <= seen {
            db.set_seen(&open.talk, last)?;
        }
    }
    let mut behind = Vec::new();
    // Something in the inbox that was not looked at yet
    if app.name == "Gmail" && open_chat(app, &view, &window.title).is_none() {
        let rows = db.inbox_rows()?;
        let is_new = |e: &Entry| !rows.contains(&row(&view, e));
        if list(app, &view).is_some_and(|l| l.entries.iter().any(is_new)) {
            behind.push(String::new());
        }
    }
    if app.way == Way::Opens && !app.is_mail {
        for entry in list(app, &view).map(|l| l.entries).unwrap_or_default() {
            if db.is_never(app.name, &entry.title)? {
                continue;
            }
            let talk = Talk {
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
            if let Some(newest) = &entry.newest {
                new += db.keep(&talk, std::slice::from_ref(newest))?;
            }
            if !entry.unread && entry.last > db.seen(&talk)? {
                behind.push(entry.title);
            }
        }
    }
    Ok((new, behind))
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

    fn is_stopped(&self) -> bool {
        self.core.reader.stop.load(Ordering::SeqCst)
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
            total: job.done + job.wanted.len(),
            messages: job.messages,
            text: text.into(),
        };
    }

    fn set(&self, progress: Progress) {
        *self.progress.lock().unwrap_or_else(|e| e.into_inner()) = progress;
    }

    /// Stops what is going on. What was read stays.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        *self.job.lock().unwrap_or_else(|e| e.into_inner()) = None;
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

/// The apps with their switches, those that are open first.
pub fn apps(core: &Core) -> Result<Vec<AppState>> {
    let choices = choices(&core.db)?;
    let counts = core.db.app_counts()?;
    let open: HashSet<&str> =
        system::windows().iter().filter_map(|w| app_of(&w.program, &w.title)).map(|a| a.name).collect();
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
                is_mail: app.is_mail,
                is_open: open.contains(app.name),
                from_files: files.is_some(),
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

/// The chats of an app, for the user to tick.
pub async fn picks(core: &Arc<Core>, app: &str) -> Result<Vec<Pick>> {
    const MOST: usize = 150;
    let app = by_name(app).context("There is no such app")?;
    let _hands = core.reader.hands.lock().await;
    core.reader.set(Progress { app: app.name.into(), state: "looking", ..Default::default() });
    let scratch = core.paths.data.clone();
    let look = move || -> Result<Vec<Pick>> {
        let pick = |title, unread, quiet| Pick { title, unread, quiet, never: false };
        if let Some(files) = files_of(app) {
            let reading = files.open(&scratch)?;
            let chats = reading.chats();
            Source::close(reading, &scratch);
            // Nothing is opened, so nobody sees that it was read
            return Ok(chats?.into_iter().take(MOST * 2).map(|c| pick(c.talk.title, false, false)).collect());
        }
        let found = all_chats(&RealDesk::default(), app, MOST)?;
        Ok(found.into_iter().map(|e| pick(e.title, e.unread, e.quiet)).collect())
    };
    let found = tokio::task::spawn_blocking(look).await;
    core.reader.set(Progress::default());
    let known: Vec<Known> = core.db.known_chats()?;
    let is_never = |title: &str| known.iter().any(|k| k.never && k.app == app.name && k.title == title);
    Ok(found??.into_iter().map(|p| Pick { never: is_never(&p.title), ..p }).collect())
}

/// Starts reading. For mail and for apps that only watch there is nothing to pick.
pub fn read(core: &Core, app: &str, chats: Vec<String>) -> Result<()> {
    let app = by_name(app).context("There is no such app")?;
    let now = chrono::Utc::now().timestamp_millis();
    choose(&core.db, app.name, |c| {
        c.on = true;
        c.read = now;
    })?;
    if app.way == Way::Watches {
        core.reader.wake.notify_one();
        return Ok(());
    }
    core.reader.start(Job { app, wanted: chats, done: 0, messages: 0, asked: true });
    Ok(())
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
    loop {
        let job = core.reader.job.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(job) = job {
            // Whoever asked for it just clicked, so the first start needs no break. After a stop it waits.
            let is_first = job.done == 0 && core.reader.progress().state == "reading";
            let may = if job.asked { is_first || system::idle() > SHORT_BREAK } else { system::idle() > AWAY };
            if files_of(job.app).is_some() || may && (job.app.is_mail || system::may_use_mouse()) {
                work(core, job, &changed).await;
                changed();
            } else {
                *core.reader.job.lock().unwrap_or_else(|e| e.into_inner()) = Some(job);
            }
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
    let _hands = core.reader.hands.lock().await;
    let (worker, tell) = (core.clone(), changed.clone());
    let finished = tokio::task::spawn_blocking(move || {
        let desk = RealDesk::default();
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
    let Ok((mut job, result)) = finished.await else { return };
    let reader = &core.reader;
    let stopped = reader.stop.swap(false, Ordering::SeqCst);
    match result {
        _ if stopped => reader.set(Progress::default()),
        Ok(End::Done) => {
            job.wanted.clear();
            reader.tell(&job, "done", "");
            reader.caught_up.lock().unwrap_or_else(|e| e.into_inner()).insert(job.app.name, Instant::now());
        }
        Ok(End::Left(left)) => {
            job.wanted = left;
            if job.asked {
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

struct Counting<'a>(Following<'a>);

impl Follow for Counting<'_> {
    fn chat(&mut self, title: &str, new: usize) {
        self.0.job.wanted.pop();
        self.0.chat(title, new);
    }

    fn is_stopped(&self) -> bool {
        self.0.is_stopped()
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
    for window in system::windows() {
        let Some(app) = app_of(&window.program, &window.title) else { continue };
        if !choices.get(app.name).is_some_and(|c| c.on) || files_of(app).is_some() {
            continue;
        }
        let Ok((new, behind)) = glance(&desk, &core.db, app, &window) else { continue };
        if new > 0 {
            core.nudge();
            changed();
        }
        core.reader.behind.lock().unwrap_or_else(|e| e.into_inner()).insert(app.name, behind);
    }
    if system::idle() < AWAY {
        return;
    }
    // Mails are opened without the mouse, so that also works while the screen is off
    let may_click = system::may_use_mouse();
    let mut behind = core.reader.behind.lock().unwrap_or_else(|e| e.into_inner());
    let caught_up = core.reader.caught_up.lock().unwrap_or_else(|e| e.into_inner());
    let next = behind
        .iter()
        .find(|(app, chats)| {
            let may = may_click || by_name(app).is_some_and(|a| a.is_mail);
            may && !chats.is_empty() && caught_up.get(*app).is_none_or(|at| at.elapsed() > CATCH_UP_EVERY)
        });
    if let Some(app) = next.map(|(app, _)| *app)
        && let (Some(chats), Some(app)) = (behind.remove(app), by_name(app))
    {
        drop((behind, caught_up));
        core.reader.caught_up.lock().unwrap_or_else(|e| e.into_inner()).insert(app.name, Instant::now());
        core.reader.stop.store(false, Ordering::SeqCst);
        *core.reader.job.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(Job { app, wanted: chats, done: 0, messages: 0, asked: false });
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
    use std::cell::Cell;

    const ROW: i32 = 77;
    const TOP: i32 = 189;
    const HEIGHT: i32 = 672;

    struct Chat {
        name: String,
        unread: bool,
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
    }

    impl MadeUp {
        fn new(chats: usize, messages: usize) -> Self {
            let chat = |i: usize| Chat {
                name: format!("Friend {i:02}"),
                unread: i % 10 == 3,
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
            }
        }

        fn furthest(&self) -> i32 {
            (self.chats.len() as i32 * ROW + 8 - (HEIGHT - TOP)).max(0)
        }

        fn top_of(&self, chat: usize) -> i32 {
            TOP + 8 + chat as i32 * ROW - self.scrolled.get()
        }

        fn read(&self) -> usize {
            self.chats.iter().filter(|c| c.opened.get() > 0).count()
        }
    }

    impl Desk for MadeUp {
        fn window(&self, _: &App) -> Option<Window> {
            Some(Window { id: 1, title: "WhatsApp".into(), program: "WhatsApp.Root.exe".into(), is_minimized: false })
        }

        fn look(&self, _: &Window) -> Result<View> {
            let mut page = format!("page 0,0 1280x{HEIGHT} \"WhatsApp\"\n  box 80,100 340x30 \"Search\"\n");
            let first = TOP - self.scrolled.get();
            page += &format!("  grid 65,{first} 369x{} \"Chat list\"\n", self.chats.len() as i32 * ROW + 8);
            for (i, chat) in self.chats.iter().enumerate() {
                let top = self.top_of(i);
                if top < TOP - 300 || top > HEIGHT + 300 {
                    continue;
                }
                let unread = if chat.unread { "text 151,0 15x314 \"2 unread messages\"" } else { "group 0,0 0x0" };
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
                    chat.name
                );
                let shown = chat.loaded.get().min(chat.messages);
                for i in chat.messages - shown..chat.messages {
                    let top = 560 - (chat.messages - i) as i32 * 45;
                    let time = format!("{}:{:02} {}", (8 + i / 60) % 12 + 1, i % 60, if i < 180 { "am" } else { "pm" });
                    page += &format!(
                        "      row 444,{top} 826x45\n        text 515,{top} 200x17 \"number {i}\"\n        text 720,{top} 51x15 \"{time}\"\n"
                    );
                }
                page += "  box 547,623 670x23 \"Type a message\"\n";
            }
            Ok(view(&page))
        }

        fn press(&self, _: usize) -> bool {
            false
        }

        fn click(&self, (x, y): (i32, i32)) -> bool {
            self.patience.set(self.patience.get() - 1);
            if x > 434 {
                assert!((623..646).contains(&y) && self.open.get().is_some(), "a click next to the box");
                self.in_box.set(true);
                return true;
            }
            let chat = (0..self.chats.len()).find(|i| (self.top_of(*i)..self.top_of(*i) + ROW).contains(&y)).unwrap();
            assert!((TOP..HEIGHT).contains(&y), "a click outside of the list");
            self.chats[chat].opened.set(self.chats[chat].opened.get() + 1);
            self.open.set(Some(chat));
            true
        }

        fn scroll(&self, (x, _): (i32, i32), notches: i32) -> bool {
            self.patience.set(self.patience.get() - 1);
            if x < 434 {
                self.scrolled.set((self.scrolled.get() - notches * 100).clamp(0, self.furthest()));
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
            self.raised.set(self.raised.get() - 1);
        }

        fn user_is_back(&self) -> bool {
            self.patience.get() < 0
        }

        fn wait(&self, _: Duration) {}
    }

    #[derive(Default)]
    struct Count(usize, usize);

    impl Follow for Count {
        fn chat(&mut self, _: &str, new: usize) {
            self.0 += 1;
            self.1 += new;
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

    #[test]
    fn every_ticked_chat_is_read_to_its_start() {
        let (desk, db) = (MadeUp::new(30, 50), db());
        let all = all_chats(&desk, whatsapp(), 150).unwrap();
        assert_eq!(all.len(), 30);
        assert_eq!(all.iter().filter(|e| e.unread).count(), 3);
        let wanted: Vec<String> = all.into_iter().filter(|e| !e.unread).map(|e| e.title).collect();
        let mut count = Count::default();
        assert_eq!(read_chats(&desk, &db, whatsapp(), wanted.clone(), &mut count).unwrap(), End::Done);
        assert_eq!((desk.read(), count.0, desk.raised.get()), (27, 27, 0));
        // Unread ones were never opened
        assert!(desk.chats.iter().all(|c| c.opened.get() == usize::from(!c.unread)));
        let should: usize = desk.chats.iter().filter(|c| !c.unread).map(|c| c.messages).sum();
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
    fn the_right_chat_is_opened_for_a_reply() {
        let desk = MadeUp::new(30, 50);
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
        let home = std::env::temp_dir().join(format!("ardent-files-{}", std::process::id()));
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
