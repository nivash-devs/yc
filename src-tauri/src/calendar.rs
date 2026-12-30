//! The user's meetings. They come from the private link every calendar has, from a file, or on a Mac from its own
//! calendar. Only the days around now are kept.
use crate::connect;
use crate::core::Core;
use crate::db::Db;
use crate::search::words;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Datelike, Days, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike, Weekday};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const HOUR: i64 = 60 * 60 * 1000;
/// How far ahead events are kept
const AHEAD: i64 = 90;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Event {
    /// In milliseconds
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub title: String,
    pub place: String,
}

/// A calendar the user added.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Calendar {
    pub name: String,
    /// A link, a file, `mac` or one of the accounts in `connect`
    pub place: String,
    #[serde(default)]
    pub error: String,
}

/// The Mac's own calendar
pub const MAC: &str = "mac";

// Reading calendar files

#[derive(Debug, Default)]
struct Entry {
    /// Name, what stands behind it with a semicolon, and the value
    lines: Vec<(String, String, String)>,
}

impl Entry {
    fn line(&self, name: &str) -> Option<(&str, &str)> {
        self.lines.iter().find(|l| l.0 == name).map(|l| (l.1.as_str(), l.2.as_str()))
    }

    fn text(&self, name: &str) -> String {
        let text = self.line(name).map(|l| l.1).unwrap_or_default();
        text.replace("\\n", " ").replace("\\N", " ").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\")
    }
}

/// Long lines go on in the next one after a space.
fn entries(file: &str) -> (String, Vec<Entry>) {
    let whole = file.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "");
    let (mut name, mut found, mut open) = (String::new(), Vec::new(), None::<Entry>);
    let mut inside = 0;
    for line in whole.lines() {
        match line.trim_end() {
            "BEGIN:VEVENT" => open = Some(Entry::default()),
            "END:VEVENT" => found.extend(open.take()),
            // A reminder in an event has lines with the same names
            l if l.starts_with("BEGIN:") => inside += 1,
            l if l.starts_with("END:") => inside -= 1,
            l => {
                let Some((head, value)) = split(l) else { continue };
                let (key, extra) = head.split_once(';').unwrap_or((head, ""));
                let key = key.to_uppercase();
                match &mut open {
                    Some(entry) if inside < 2 => entry.lines.push((key, extra.into(), value.into())),
                    None if key == "X-WR-CALNAME" => name = value.trim().to_string(),
                    _ => {}
                }
            }
        }
    }
    (name, found)
}

/// The colon that ends the head, not one in quotes.
fn split(line: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    let at = line.char_indices().find(|(_, c)| {
        quoted ^= *c == '"';
        *c == ':' && !quoted
    })?;
    Some((&line[..at.0], &line[at.0 + 1..]))
}

/// Outlook has names of its own for the zones.
const ZONES: &[(&str, &str)] = &[
    ("India Standard Time", "Asia/Kolkata"),
    ("GMT Standard Time", "Europe/London"),
    ("W. Europe Standard Time", "Europe/Berlin"),
    ("Romance Standard Time", "Europe/Paris"),
    ("Central Europe Standard Time", "Europe/Budapest"),
    ("Eastern Standard Time", "America/New_York"),
    ("Central Standard Time", "America/Chicago"),
    ("Mountain Standard Time", "America/Denver"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("Singapore Standard Time", "Asia/Singapore"),
    ("China Standard Time", "Asia/Shanghai"),
    ("Tokyo Standard Time", "Asia/Tokyo"),
    ("Arabian Standard Time", "Asia/Dubai"),
    ("AUS Eastern Standard Time", "Australia/Sydney"),
];

fn zone(extra: &str) -> Option<rrule::Tz> {
    let name = extra.split(';').find_map(|p| p.strip_prefix("TZID="))?.trim_matches('"');
    let name = ZONES.iter().find(|z| z.0 == name).map_or(name, |z| z.1);
    name.parse::<chrono_tz::Tz>().ok().map(rrule::Tz::Tz)
}

/// A point in time, and if it is only a day.
fn time(extra: &str, value: &str) -> Option<(DateTime<rrule::Tz>, bool)> {
    let value = value.trim();
    let local = rrule::Tz::Local(Local);
    if value.len() == 8 {
        let day = NaiveDate::parse_from_str(value, "%Y%m%d").ok()?;
        return Some((local.from_local_datetime(&day.and_time(NaiveTime::MIN)).earliest()?, true));
    }
    let is_utc = value.ends_with('Z');
    let at = NaiveDateTime::parse_from_str(value.trim_end_matches('Z'), "%Y%m%dT%H%M%S").ok()?;
    let zone = if is_utc { rrule::Tz::UTC } else { zone(extra).unwrap_or(local) };
    Some((zone.from_local_datetime(&at).earliest()?, false))
}

/// "PT1H30M" or "P1D"
fn length(text: &str) -> i64 {
    let (mut sum, mut number, mut is_time) = (0, 0, false);
    for c in text.chars() {
        match c {
            '0'..='9' => number = number * 10 + c as i64 - '0' as i64,
            'T' => is_time = true,
            _ => {
                let unit = match c {
                    'W' => 7 * 24 * HOUR,
                    'D' => 24 * HOUR,
                    'H' => HOUR,
                    'M' if is_time => HOUR / 60,
                    'S' => 1000,
                    _ => 0,
                };
                sum += number * unit;
                number = 0;
            }
        }
    }
    sum
}

/// The name of a calendar and what happens in it between two times.
pub fn read(file: &str, from: i64, to: i64) -> Result<(String, Vec<Event>)> {
    if !file.contains("BEGIN:VCALENDAR") {
        bail!("That is not a calendar");
    }
    let (name, entries) = entries(file);
    // One day of a series that was moved or changed stands on its own
    let moved: HashSet<(String, i64)> = entries
        .iter()
        .filter_map(|e| {
            let (extra, value) = e.line("RECURRENCE-ID")?;
            Some((e.text("UID"), time(extra, value)?.0.timestamp_millis()))
        })
        .collect();
    let mut events = Vec::new();
    for entry in &entries {
        if entry.text("STATUS") == "CANCELLED" {
            continue;
        }
        let Some((start, all_day)) = entry.line("DTSTART").and_then(|(e, v)| time(e, v)) else { continue };
        let end = entry.line("DTEND").and_then(|(e, v)| time(e, v)).map(|t| t.0);
        let long = match (end, entry.line("DURATION")) {
            (Some(end), _) => (end - start).num_milliseconds(),
            (None, Some((_, text))) => length(text),
            (None, None) if all_day => 24 * HOUR,
            (None, None) => 0,
        };
        let title = entry.text("SUMMARY").trim().to_string();
        let title = if title.is_empty() { "Busy".to_string() } else { title };
        let place = entry.text("LOCATION").trim().to_string();
        let uid = entry.text("UID");
        let is_change = entry.line("RECURRENCE-ID").is_some();
        let starts = match entry.line("RRULE") {
            Some((_, rule)) if !is_change => repeats(start, rule, from - long, to),
            _ => vec![start.timestamp_millis()],
        };
        let left_out: HashSet<i64> = entry
            .lines
            .iter()
            .filter(|l| l.0 == "EXDATE")
            .flat_map(|l| l.2.split(',').filter_map(|v| time(&l.1, v)))
            .map(|t| t.0.timestamp_millis())
            .collect();
        for start in starts {
            let is_gone = left_out.contains(&start) || !is_change && moved.contains(&(uid.clone(), start));
            if !is_gone && start < to && start + long.max(1) > from {
                events.push(Event { start, end: start + long, all_day, title: title.clone(), place: place.clone() });
            }
        }
    }
    events.sort_by_key(|e| (e.start, e.end));
    Ok((name, events))
}

fn repeats(start: DateTime<rrule::Tz>, rule: &str, from: i64, to: i64) -> Vec<i64> {
    const MOST: u16 = 1000;
    // The end of a series is written in many ways, so it is compared here
    let until = rule.split(';').find_map(|p| p.strip_prefix("UNTIL=")).and_then(|v| time("", v));
    let until = until.map_or(i64::MAX, |(t, is_day)| t.timestamp_millis() + if is_day { 24 * HOUR - 1 } else { 0 });
    let rule: Vec<&str> = rule.split(';').filter(|p| !p.starts_with("UNTIL=") && !p.is_empty()).collect();
    let rule = rule.join(";").parse::<rrule::RRule<rrule::Unvalidated>>().and_then(|r| r.build(start));
    let Ok(rule) = rule else { return vec![start.timestamp_millis()] };
    let at = |time: i64| start.timezone().timestamp_millis_opt(time).single().unwrap_or(start);
    let dates = rule.after(at(from)).before(at(to)).all(MOST).dates;
    dates.iter().map(|d| d.timestamp_millis()).filter(|t| *t <= until).collect()
}

/// The Mac's calendar, which holds every account the user added in its settings.
pub fn mac_file() -> Option<std::path::PathBuf> {
    let home = std::path::PathBuf::from(std::env::var_os("HOME").filter(|_| cfg!(target_os = "macos"))?);
    let places = ["Library/Group Containers/group.com.apple.calendar", "Library/Calendars"];
    let files = places.iter().map(|p| home.join(p).join("Calendar.sqlitedb"));
    files.into_iter().find(|f| std::fs::File::open(f).is_ok())
}

fn read_mac(file: &std::path::Path, scratch: &std::path::Path, from: i64, to: i64) -> Result<Vec<Event>> {
    // Apple counts seconds from 2001
    const APPLE: i64 = 978_307_200;
    let copy = scratch.join("calendar.db");
    let database = crate::apps::files::copied(file, &copy)?;
    let read = || -> Result<Vec<Event>> {
        let mut query = database.prepare(
            "SELECT coalesce(o.occurrence_start_date, o.occurrence_date), o.occurrence_end_date, i.start_date, i.end_date,
                    coalesce(i.all_day, 0), coalesce(i.summary, ''), coalesce(l.title, '')
             FROM OccurrenceCache o JOIN CalendarItem i ON i.ROWID = o.event_id
             LEFT JOIN Location l ON l.ROWID = i.location_id
             WHERE coalesce(o.occurrence_start_date, o.occurrence_date) BETWEEN ?1 AND ?2",
        )?;
        let apple = |ms: i64| (ms / 1000 - APPLE) as f64;
        let rows = query.query_map(params![apple(from), apple(to)], |r| {
            let (start, end): (f64, Option<f64>) = (r.get(0)?, r.get(1)?);
            let long = r.get::<_, Option<f64>>(3)?.unwrap_or(0.0) - r.get::<_, Option<f64>>(2)?.unwrap_or(0.0);
            let ms = |t: f64| (t as i64 + APPLE) * 1000;
            let all_day = r.get::<_, i64>(4)? != 0;
            let (title, place): (String, String) = (r.get(5)?, r.get(6)?);
            // Whole days stand there in UTC
            let shift = if all_day { Local::now().offset().local_minus_utc() as i64 * 1000 } else { 0 };
            let (start, end) = (ms(start) - shift, ms(end.unwrap_or(start + long)) - shift);
            Ok(Event { start, end, all_day, title, place })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };
    let events = read();
    drop(database);
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(scratch.join(format!("calendar.db{end}")));
    }
    events
}

// Keeping them

/// Reads every calendar again. Returns if anything changed.
pub async fn refresh(core: &Core) -> Result<bool> {
    let now = chrono::Utc::now().timestamp_millis();
    let (from, to) = (now - 2 * 24 * HOUR, now + AHEAD * 24 * HOUR);
    let mut calendars = core.db.calendars()?;
    let before = (calendars.clone(), core.db.events(from, to)?);
    let mut all = Vec::new();
    for calendar in calendars.iter_mut().filter(|c| c.place != connect::PLAN) {
        match events_of(core, &calendar.place, from, to).await {
            Ok((name, events)) => {
                if calendar.name.is_empty() {
                    calendar.name = if name.is_empty() { "Calendar".into() } else { name };
                }
                calendar.error.clear();
                all.push((calendar.place.clone(), events));
            }
            // What was read before stays, the internet may just be off
            Err(error) => calendar.error = error.to_string(),
        }
    }
    core.db.save_events(&all, &calendars)?;
    Ok((core.db.calendars()?, core.db.events(from, to)?) != before)
}

async fn events_of(core: &Core, place: &str, from: i64, to: i64) -> Result<(String, Vec<Event>)> {
    if place == MAC {
        let file = mac_file().context("Your Mac doesn't let me read its calendar yet")?;
        return Ok(("Mac calendar".into(), read_mac(&file, &core.paths.data, from, to)?));
    }
    if place == connect::GOOGLE {
        return Ok(("Google Calendar".into(), connect::events(core, from, to).await?));
    }
    let file = if place.starts_with("https://") { download(place).await? } else { std::fs::read_to_string(place)? };
    read(&file, from, to)
}

async fn download(link: &str) -> Result<String> {
    const MOST: usize = 40_000_000;
    let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(60)).build()?;
    // The link is a secret, so it must not end up in a message
    let answer = http.get(link).send().await.map_err(|_| anyhow::anyhow!("The calendar can't be reached right now"))?;
    if !answer.status().is_success() {
        bail!("The calendar link doesn't work, copy it again");
    }
    let file = answer.bytes().await.map_err(|_| anyhow::anyhow!("The calendar can't be reached right now"))?;
    if file.len() > MOST {
        bail!("That calendar is too big");
    }
    Ok(String::from_utf8_lossy(&file).into_owned())
}

/// Adds a calendar by its link or file, if it can be read.
pub async fn add(core: &Core, place: &str) -> Result<()> {
    let place = place.trim();
    let place = place.strip_prefix("webcal://").map_or(place.to_string(), |rest| format!("https://{rest}"));
    let is_link = place.starts_with("https://");
    if !is_link && place != MAC && !std::path::Path::new(&place).is_file() {
        bail!("Paste the whole link, it starts with https:// and ends with .ics");
    }
    let now = chrono::Utc::now().timestamp_millis();
    let read = events_of(core, &place, now, now + 24 * HOUR).await;
    let (name, _) = read.map_err(|error| match is_link && error.to_string() == "That is not a calendar" {
        true => anyhow::anyhow!("That link opens a page, not the calendar itself. Copy the one that ends with .ics"),
        false => error,
    })?;
    let mut calendars = core.db.calendars()?;
    calendars.retain(|c| c.place != place);
    calendars.push(Calendar { name, place, error: String::new() });
    core.db.save_calendars(&calendars)?;
    refresh(core).await?;
    Ok(())
}

/// Looks for changes every quarter of an hour for as long as the app runs.
pub async fn run(core: &Core, changed: impl Fn()) {
    loop {
        if core.db.calendars().is_ok_and(|c| !c.is_empty()) && refresh(core).await.unwrap_or(false) {
            changed();
        }
        let pause = std::time::Duration::from_secs(15 * 60);
        let _ = tokio::time::timeout(pause, core.connect.calendar_wake.notified()).await;
    }
}

/// Reads the calendars again right away.
pub fn nudge(core: &Core) {
    core.connect.calendar_wake.notify_one();
}

/// A calendar that comes with an account.
pub fn add_account(db: &Db, place: &str, name: &str) -> Result<()> {
    let mut calendars = db.calendars()?;
    calendars.retain(|c| c.place != place);
    calendars.push(Calendar { name: name.into(), place: place.into(), error: String::new() });
    db.save_calendars(&calendars)
}

/// From times like "2026-12-28T10:00:00+05:30", or only the day if it takes all of it.
pub fn event(start: &str, end: &str, title: &str, place: &str) -> Option<Event> {
    let at = |text: &str| match NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        Ok(day) => Some(Local.from_local_datetime(&day.and_time(NaiveTime::MIN)).earliest()?.timestamp_millis()),
        Err(_) => DateTime::parse_from_rfc3339(text).ok().map(|t| t.timestamp_millis()),
    };
    let (all_day, start) = (start.len() == 10, at(start)?);
    let end = at(end).filter(|end| *end >= start).unwrap_or(start + if all_day { 24 * HOUR } else { 0 });
    let title = if title.trim().is_empty() { "Busy" } else { title.trim() };
    Some(Event { start, end, all_day, title: title.into(), place: place.trim().into() })
}

/// Nothing for meetings that were called off or that the user said no to.
pub fn from_google(value: &serde_json::Value) -> Option<Event> {
    let is_no = |a: &serde_json::Value| a["self"] == true && a["responseStatus"] == "declined";
    if value["status"] == "cancelled" || value["attendees"].as_array().into_iter().flatten().any(is_no) {
        return None;
    }
    let at = |name: &str| value[name]["dateTime"].as_str().or(value[name]["date"].as_str()).unwrap_or_default();
    let text = |name: &str| value[name].as_str().unwrap_or_default();
    event(at("start"), at("end"), text("summary"), text("location"))
}

impl Db {
    pub fn calendars(&self) -> Result<Vec<Calendar>> {
        Ok(serde_json::from_str(&self.setting("calendars")?).unwrap_or_default())
    }

    fn save_calendars(&self, calendars: &[Calendar]) -> Result<()> {
        self.save_setting("calendars", &serde_json::to_string(calendars)?)
    }

    pub fn forget_calendar(&self, place: &str) -> Result<()> {
        let mut calendars = self.calendars()?;
        calendars.retain(|c| c.place != place);
        self.lock().execute("DELETE FROM events WHERE calendar = ?1", [place])?;
        self.save_calendars(&calendars)
    }

    /// What another reader found, in place of what this calendar had.
    pub fn keep_events(&self, place: &str, events: Vec<Event>) -> Result<()> {
        self.save_events(&[(place.to_string(), events)], &self.calendars()?)
    }

    fn save_events(&self, all: &[(String, Vec<Event>)], calendars: &[Calendar]) -> Result<()> {
        // One may have been removed while the others were loading
        let there: Vec<String> = self.calendars()?.into_iter().map(|c| c.place).collect();
        let kept: Vec<Calendar> = calendars.iter().filter(|c| there.contains(&c.place)).cloned().collect();
        self.save_calendars(&kept)?;
        let mut db = self.lock();
        let change = db.transaction()?;
        for (place, events) in all.iter().filter(|(place, _)| there.contains(place)) {
            change.execute("DELETE FROM events WHERE calendar = ?1", [place])?;
            let mut add = change.prepare_cached("INSERT INTO events VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
            for e in events {
                add.execute(params![place, e.start, e.end, e.all_day, e.title, e.place])?;
            }
        }
        change.commit()?;
        Ok(())
    }

    /// Everything that touches this time, once, also if it is in two calendars.
    pub fn events(&self, from: i64, to: i64) -> Result<Vec<Event>> {
        let db = self.read();
        let mut query = db.prepare_cached(
            "SELECT DISTINCT start, end, all_day, title, place FROM events
             WHERE start < ?2 AND max(end, start + 1) > ?1 ORDER BY start, end",
        )?;
        let rows = query.query_map([from, to], |r| {
            Ok(Event { start: r.get(0)?, end: r.get(1)?, all_day: r.get(2)?, title: r.get(3)?, place: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

// Answers

/// What a text says about when. The days, and a time if there is one.
#[derive(Debug, Default, PartialEq)]
pub struct When {
    pub days: Vec<NaiveDate>,
    pub time: Option<NaiveTime>,
}

const PLANS: &[&str] = &[
    "free", "busy", "meet", "meeting", "meetings", "call", "calls", "calendar", "schedule", "scheduled", "appointment",
    "appointments", "available", "agenda", "plans", "event", "events", "come", "coming", "join", "gmeet", "zoom", "catch",
    "lunch", "dinner", "works", "work", "visit", "slot", "reschedule", "party", "plan", "day",
];

pub fn is_about_plans(text: &str) -> bool {
    words(text).iter().any(|w| PLANS.contains(&w.as_str()))
}

const DAYS: [(Weekday, &str); 7] = [
    (Weekday::Mon, "monday"),
    (Weekday::Tue, "tuesday"),
    (Weekday::Wed, "wednesday"),
    (Weekday::Thu, "thursday"),
    (Weekday::Fri, "friday"),
    (Weekday::Sat, "saturday"),
    (Weekday::Sun, "sunday"),
];
const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/// The day of a time, the way it is said today. "Saturday 26 December, which is today".
fn said_today(day: NaiveDate, today: NaiveDate) -> String {
    match (day - today).num_days() {
        0 => "today".into(),
        1 => "tomorrow".into(),
        -1 => "yesterday".into(),
        _ => day.format("%A %-d %B").to_string(),
    }
}

/// "See you tomorrow" from yesterday is about today. Small models take such words as if they were just written, so the
/// real day is put behind them.
pub fn dated(text: &str, sent: i64) -> String {
    dated_on(text, local(sent).date_naive(), Local::now().date_naive())
}

fn dated_on(text: &str, sent: NaiveDate, today: NaiveDate) -> String {
    if sent == today {
        return text.into();
    }
    let word = |word: &str| {
        let bare = word.trim_matches(|c: char| !c.is_alphanumeric());
        let Some(day) = day_word(bare, sent) else { return word.to_string() };
        word.replacen(bare, &format!("{bare} (that is {})", said_today(day, today)), 1)
    };
    let lines = text.split('\n').map(|line| line.split(' ').map(word).collect::<Vec<_>>().join(" "));
    lines.collect::<Vec<_>>().join("\n")
}

/// The same with the word that is right today, so "come today" from yesterday becomes "come yesterday". For questions, where
/// a small model takes any "today" for the day it is.
pub fn moved(text: &str, sent: i64) -> String {
    moved_to(text, local(sent).date_naive(), Local::now().date_naive())
}

fn moved_to(text: &str, sent: NaiveDate, today: NaiveDate) -> String {
    if sent == today {
        return text.into();
    }
    let word = |word: &str| {
        let bare = word.trim_matches(|c: char| !c.is_alphanumeric());
        day_word(bare, sent).map_or(word.to_string(), |day| word.replacen(bare, &on_day(day, today), 1))
    };
    text.split(' ').map(word).collect::<Vec<_>>().join(" ")
}

/// "today" or "on Monday 28 December".
fn on_day(day: NaiveDate, today: NaiveDate) -> String {
    let said = said_today(day, today);
    if said.contains(' ') { format!("on {said}") } else { said }
}

/// The day a word like "tomorrow" means, if it was said on that day.
fn day_word(word: &str, sent: NaiveDate) -> Option<NaiveDate> {
    Some(match word.to_lowercase().as_str() {
        "today" | "tonight" | "tonite" | "2day" | "aaj" => sent,
        "tomorrow" | "tomorow" | "tommorow" | "tommorrow" | "tmrw" | "tmr" | "tmrrw" | "2moro" => sent + Days::new(1),
        "yesterday" => sent - Days::new(1),
        _ => return None,
    })
}

/// A reply that was written on another day than it is read. Nothing if it would say something wrong now.
pub fn carried_over(reply: &str, written: i64) -> Option<String> {
    carried_to(reply, local(written).date_naive(), Local::now().date_naive())
}

fn carried_to(reply: &str, written: NaiveDate, today: NaiveDate) -> Option<String> {
    let days = (today - written).num_days();
    let said = words(reply);
    let has = |w: &str| said.iter().any(|s| s == w);
    if days == 0 || !["today", "tonight", "tomorrow", "yesterday"].into_iter().any(has) {
        return Some(reply.into());
    }
    if days != 1 || has("today") || has("tonight") || has("yesterday") {
        return None;
    }
    let mut text = reply.to_string();
    for (old, new) in [
        ("tomorrow morning", "this morning"),
        ("tomorrow afternoon", "this afternoon"),
        ("tomorrow evening", "this evening"),
        ("tomorrow night", "tonight"),
        ("tomorrow", "today"),
    ] {
        let big = |s: &str| s[..1].to_uppercase() + &s[1..];
        text = text.replace(old, new).replace(&big(old), &big(new));
    }
    Some(text)
}

/// Finds the days and the time in a text, as someone means them who writes it today.
pub fn when(text: &str, today: NaiveDate) -> When {
    let said: Vec<String> = words(text);
    let mut found = When::default();
    let after = |days: u64| today + Days::new(days);
    let mut add = |day: NaiveDate| {
        if !found.days.contains(&day) {
            found.days.push(day);
        }
    };
    for (i, word) in said.iter().enumerate() {
        let next = |n: usize| said.get(i + n).map(String::as_str).unwrap_or("");
        match word.as_str() {
            "today" | "tonight" | "tonite" | "2day" | "aaj" => add(today),
            "tomorrow" | "tomorow" | "tommorow" | "tommorrow" | "tmrw" | "tmr" | "tmrrw" | "2moro" => add(after(1)),
            "week" if i > 0 && ["this", "the"].contains(&said[i - 1].as_str()) => {
                (0..7 - today.weekday().num_days_from_monday() as u64).for_each(|d| add(after(d)));
            }
            "week" if i > 0 && said[i - 1] == "next" => {
                let monday = 7 - today.weekday().num_days_from_monday() as u64;
                (monday..monday + 7).for_each(|d| add(after(d)));
            }
            _ => {}
        }
        // "Mon", but not "month" and not "sat" in "he sat there"
        let day = DAYS.iter().find(|(_, name)| {
            word == name || word.len() == 3 && *word != "sat" && *word != "sun" && name.starts_with(word.as_str())
        });
        if let Some((day, _)) = day {
            let ahead = (day.num_days_from_monday() + 7 - today.weekday().num_days_from_monday()) % 7;
            let is_later = i > 0 && said[i - 1] == "next" && ahead < 3;
            add(after(ahead as u64 + if is_later { 7 } else { 0 }));
        }
        // "28 December", "28th of Dec" or "December 28"
        let number = |w: &str| {
            let digits = w.trim_end_matches(|c: char| c.is_alphabetic());
            digits.parse::<u32>().ok().filter(|n| (1..=31).contains(n))
        };
        let is_month = MONTHS.iter().position(|m| word.starts_with(m)).filter(|m| {
            let full = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october",
                "november", "december"][*m];
            word.len() == 3 || word == full || word == "sept"
        });
        if let Some(month) = is_month {
            let before = i.checked_sub(1).map(|p| if said[p] == "of" && p > 0 { p - 1 } else { p });
            let day = before.and_then(|p| number(&said[p])).or_else(|| number(next(1)));
            let in_year = |year| day.and_then(|d| NaiveDate::from_ymd_opt(year, month as u32 + 1, d));
            if let Some(day) = in_year(today.year()).filter(|d| *d >= today).or_else(|| in_year(today.year() + 1)) {
                add(day);
            }
        }
    }
    found.time = clock(text);
    found
}

/// "at 5", "5:30 pm", "17:00" or "11 am". A small number without more is in the afternoon.
fn clock(text: &str) -> Option<NaiveTime> {
    let text = text.to_lowercase().replace("p.m.", "pm").replace("a.m.", "am").replace("o'clock", " oclock");
    let parts: Vec<&str> = text.split_whitespace().collect();
    for (i, part) in parts.iter().enumerate() {
        let part = part.trim_matches(|c: char| !c.is_alphanumeric());
        let digits = part.trim_end_matches(char::is_alphabetic);
        let end = &part[digits.len()..];
        let (hour, minute) = digits.split_once([':', '.']).unwrap_or((digits, "0"));
        let (Ok(hour), Ok(minute)) = (hour.parse::<u32>(), minute.parse::<u32>()) else { continue };
        let next = parts.get(i + 1).map(|p| p.trim_matches(|c: char| !c.is_alphanumeric())).unwrap_or("");
        let half = if ["am", "pm", "oclock"].contains(&end) { end } else { next };
        let before = i.checked_sub(1).map(|p| parts[p]).unwrap_or("");
        let is_time = ["am", "pm", "oclock"].contains(&half)
            || end.is_empty() && digits.contains(':')
            || end.is_empty() && ["at", "by", "around", "after", "before", "from", "@"].contains(&before);
        // "At 40 people" is no time
        if !is_time || hour > 23 || minute > 59 {
            continue;
        }
        let hour = match half {
            "pm" if hour < 12 => hour + 12,
            "am" if hour == 12 => 0,
            "am" | "pm" => hour,
            _ if (1..8).contains(&hour) => hour + 12,
            _ => hour,
        };
        return NaiveTime::from_hms_opt(hour, minute, 0);
    }
    None
}

fn local(time: i64) -> DateTime<Local> {
    Local.timestamp_millis_opt(time).single().unwrap_or_else(Local::now)
}

fn span(day: NaiveDate) -> (i64, i64) {
    let at = |day: NaiveDate| {
        let start = Local.from_local_datetime(&day.and_time(NaiveTime::MIN)).earliest();
        start.map_or(0, |d| d.timestamp_millis())
    };
    (at(day), at(day + Days::new(1)))
}

pub fn clock_text(time: i64) -> String {
    local(time).format("%H:%M").to_string()
}

fn event_text(event: &Event) -> String {
    let place = if event.place.is_empty() { String::new() } else { format!(" ({})", event.place) };
    // In quotes, or "12:00 GST review" sounds like a time zone
    match event.all_day {
        true => format!("all day \"{}\"{place}", event.title),
        false => format!("{} to {} \"{}\"{place}", clock_text(event.start), clock_text(event.end), event.title),
    }
}

/// The days a question is about, written out for the model. Nothing if no calendar was added or it is about something
/// else.
pub fn about(db: &Db, question: &str) -> Result<Option<String>> {
    let now = Local::now();
    if !is_about_plans(question) || db.calendars()?.is_empty() {
        return Ok(None);
    }
    let mut days = when(question, now.date_naive()).days;
    if days.is_empty() {
        days = (0..3).map(|d| now.date_naive() + Days::new(d)).collect();
    }
    days.sort();
    let mut text = String::from("The user's calendar:\n");
    for day in days.into_iter().take(8) {
        let (from, to) = span(day);
        let events: Vec<String> = db.events(from, to)?.iter().map(event_text).collect();
        let events = if events.is_empty() { "nothing".to_string() } else { events.join(", ") };
        text.push_str(&format!("{}: {events}\n", day.format("%A %-d %B")));
    }
    Ok(Some(text))
}

/// What the calendar has for a question about meetings, ready to be read. It also says when there is nothing.
pub fn meetings(db: &Db, question: &str) -> Result<Option<String>> {
    const MEETINGS: &[&str] = &[
        "meet", "meeting", "meetings", "gmeet", "zoom", "call", "calls", "calendar", "schedule", "scheduled", "appointment",
        "appointments", "agenda", "event", "events",
    ];
    // Only what is ahead is looked up
    const BEFORE: &[&str] = &["yesterday", "last", "ago", "did", "was", "were", "had", "missed"];
    let said = words(question);
    let has = |list: &[&str]| said.iter().any(|w| list.contains(&w.as_str()));
    let calendars = db.calendars()?;
    if calendars.is_empty() || !has(MEETINGS) || has(BEFORE) {
        return Ok(None);
    }
    let today = Local::now().date_naive();
    let mut days = when(question, today).days;
    let named = days.len();
    if days.is_empty() {
        days = (0..7).map(|d| today + Days::new(d)).collect();
    }
    days.sort();
    let mut lines = Vec::new();
    for day in &days {
        let (from, to) = span(*day);
        let name = said_today(*day, today);
        let name = name[..1].to_uppercase() + &name[1..];
        for event in db.events(from, to)? {
            let place = if event.place.is_empty() { String::new() } else { format!(" ({})", event.place) };
            let time = match event.all_day {
                true => "all day".to_string(),
                false => format!("{} to {}", clock_text(event.start), clock_text(event.end)),
            };
            lines.push(format!("- {name}, {time}: {}{place}", event.title));
        }
    }
    if !lines.is_empty() {
        return Ok(Some(format!("In your calendar\n{}", lines.join("\n"))));
    }
    if calendars.iter().any(|c| !c.error.is_empty()) {
        return Ok(Some("I can't reach your calendar right now.".into()));
    }
    let time = match days.as_slice() {
        _ if named == 0 => "for the next seven days".into(),
        [one] => on_day(*one, today),
        _ if has(&["next"]) && has(&["week"]) => "next week".into(),
        _ if has(&["week"]) => "for the rest of this week".into(),
        _ => "on those days".into(),
    };
    Ok(Some(format!("Your calendar is empty {time}.")))
}

/// The answer to "what's on my calendar this week", which asks for nothing else.
pub fn whole(db: &Db, question: &str) -> Result<Option<String>> {
    const PLAIN: &[&str] = &[
        "what", "whats", "is", "are", "on", "in", "my", "the", "for", "do", "i", "have", "any", "anything", "show", "me", "tell", "check",
        "this", "next", "week", "today", "tomorrow", "tmrw", "tonight", "calendar", "schedule", "agenda", "meetings", "meeting", "events",
        "event", "appointments", "appointment", "bro", "please", "pls", "there", "and", "looks", "like", "how", "does", "look", "google",
        "scheduled", "upcoming", "got",
    ];
    let said = words(question);
    let is_day = |w: &str| DAYS.iter().any(|(_, day)| *day == w);
    let is_asked = said.iter().any(|w| ["calendar", "schedule", "agenda", "meetings", "events", "appointments"].contains(&w.as_str()));
    if !is_asked || !said.iter().all(|w| PLAIN.contains(&w.as_str()) || is_day(w)) {
        return Ok(None);
    }
    meetings(db, question)
}

/// "Monday at 11:00 is free" for a message that asks. It is looked up, never guessed. "Tomorrow" counts from the day it
/// was sent.
pub fn hint(db: &Db, message: &str, sent: i64) -> Result<Option<String>> {
    let today = Local::now().date_naive();
    if db.calendars()?.is_empty() {
        return Ok(None);
    }
    let mut found = when(message, local(sent).date_naive());
    found.days.retain(|day| *day >= today);
    if found.days.is_empty() || found.days.len() > 2 || !is_about_plans(message) && found.time.is_none() {
        return Ok(None);
    }
    let mut hints = Vec::new();
    for day in found.days {
        let name = match (day - today).num_days() {
            0 => "Today".to_string(),
            1 => "Tomorrow".to_string(),
            2..7 => day.format("%A").to_string(),
            _ => day.format("%A %-d %B").to_string(),
        };
        let (from, to) = span(day);
        let events = db.events(from, to)?;
        let timed: Vec<&Event> = events.iter().filter(|e| !e.all_day).collect();
        let Some(time) = found.time else {
            let list: Vec<String> = events.iter().map(event_text).collect();
            hints.push(if list.is_empty() {
                format!("{name} is free")
            } else {
                format!("{name} you have {}", list.join(", "))
            });
            continue;
        };
        let start = from + (time.num_seconds_from_midnight() as i64) * 1000;
        let clash = timed.iter().find(|e| e.start < start + HOUR && e.end > start);
        hints.push(match clash {
            Some(e) => format!("{name} at {} you have {} until {}", time.format("%H:%M"), e.title, clock_text(e.end)),
            None => format!("{name} at {} is free", time.format("%H:%M")),
        });
    }
    Ok(Some(hints.join(". ")))
}

/// "Am I free tomorrow at 11" is looked up. A small model reads the right line and still says yes.
pub fn am_i_free(db: &Db, question: &str) -> Result<Option<String>> {
    let said = words(question);
    let asks = said.iter().any(|w| ["free", "busy", "available"].contains(&w.as_str())) && said.iter().any(|w| w == "i");
    if !asks {
        return Ok(None);
    }
    // Without a day it is about today
    let has_day = !when(question, Local::now().date_naive()).days.is_empty();
    let question = if has_day { question.to_string() } else { format!("{question} today") };
    Ok(hint(db, &question, Local::now().timestamp_millis())?.map(|h| format!("{h}.")))
}

/// Small models point to the calendar like to a file.
pub fn without_marks(text: &str) -> String {
    let mut left = text.to_string();
    let days = DAYS.iter().map(|d| d.1);
    for name in days.chain(["calendar", "the user's calendar", "today", "tomorrow"]) {
        while let Some(start) = left.to_lowercase().find(&format!("[{name}")).filter(|s| left.is_char_boundary(*s)) {
            let Some(end) = left[start..].find(']') else { break };
            let from = left[..start].trim_end().len();
            left.replace_range(from..start + end + 1, "");
        }
    }
    left
}

/// What is left of today, for the start page.
pub fn today(db: &Db) -> Result<Vec<Event>> {
    let (_, end) = span(Local::now().date_naive());
    db.events(chrono::Utc::now().timestamp_millis(), end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::Key;
    use chrono::Duration;
    use std::path::Path;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    fn ms(text: &str) -> i64 {
        DateTime::parse_from_rfc3339(text).unwrap().timestamp_millis()
    }

    const FILE: &str = "BEGIN:VCALENDAR\r\nX-WR-CALNAME:Falcon Books\r\nBEGIN:VTIMEZONE\r\nTZID:Asia/Kolkata\r\n\
BEGIN:STANDARD\r\nDTSTART:19700101T000000\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n\
BEGIN:VEVENT\r\nUID:a\r\nDTSTART;TZID=Asia/Kolkata:20261201T100000\r\nDTEND;TZID=Asia/Kolkata:20261201T103000\r\n\
RRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR;UNTIL=20261230T182959Z\r\nEXDATE;TZID=Asia/Kolkata:20261229T100000\r\n\
SUMMARY:Stand\r\n up\\, team\r\nBEGIN:VALARM\r\nSUMMARY:Wrong\r\nEND:VALARM\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:a\r\nRECURRENCE-ID;TZID=Asia/Kolkata:20261228T100000\r\nDTSTART;TZID=\"India Standard Time\":20261228T160000\r\n\
DURATION:PT45M\r\nSUMMARY:Stand up later\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:b\r\nDTSTART:20261228T043000Z\r\nDTEND:20261228T060000Z\r\nSUMMARY:GST review\r\nLOCATION:Room 2\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:c\r\nSTATUS:CANCELLED\r\nDTSTART:20261228T090000Z\r\nSUMMARY:Gone\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:d\r\nDTSTART;VALUE=DATE:20200101\r\nRRULE:FREQ=YEARLY\r\nSUMMARY:New Year\r\nEND:VEVENT\r\n\
END:VCALENDAR\r\n";

    #[test]
    fn tomorrow_counts_from_the_day_it_was_sent() {
        let (friday, saturday, sunday) = (day("2026-12-25"), day("2026-12-26"), day("2026-12-27"));
        assert_eq!(dated_on("free tomorrow?", friday, saturday), "free tomorrow (that is today)?");
        assert_eq!(dated_on("Come tonight, or tmrw", friday, sunday), "Come tonight (that is Friday 25 December), or tmrw (that is yesterday)");
        assert_eq!(dated_on("free tomorrow?", friday, friday), "free tomorrow?");
        assert_eq!(carried_to("Tomorrow at 5 works.", friday, saturday).unwrap(), "Today at 5 works.");
        assert_eq!(carried_to("See you tomorrow night!", friday, saturday).unwrap(), "See you tonight!");
        assert_eq!(carried_to("On Monday then.", friday, sunday).unwrap(), "On Monday then.");
        assert_eq!(carried_to("I can come today.", friday, saturday), None);
        assert_eq!(carried_to("Tomorrow is fine.", friday, sunday), None);
    }

    #[test]
    fn calendars_are_read() {
        let (name, events) = read(FILE, ms("2026-12-27T18:30:00Z"), ms("2027-01-02T00:00:00Z")).unwrap();
        assert_eq!(name, "Falcon Books");
        let told: Vec<_> = events.iter().filter(|e| !e.all_day).map(|e| (e.title.as_str(), e.start, e.end)).collect();
        assert_eq!(
            told,
            [
                ("GST review", ms("2026-12-28T04:30:00Z"), ms("2026-12-28T06:00:00Z")),
                ("Stand up later", ms("2026-12-28T10:30:00Z"), ms("2026-12-28T11:15:00Z")),
                ("Standup, team", ms("2026-12-30T04:30:00Z"), ms("2026-12-30T05:00:00Z")),
            ]
        );
        let new_year = events.iter().find(|e| e.all_day).unwrap();
        assert_eq!(local(new_year.start).format("%Y-%m-%d %H:%M").to_string(), "2027-01-01 00:00");
        assert!(read("<html>", 0, 1).is_err());
    }

    /// CALENDAR is a link or a file.
    #[tokio::test]
    #[ignore = "needs a real calendar"]
    async fn a_real_calendar_is_read() {
        let place = std::env::var("CALENDAR").unwrap();
        let file = if place.starts_with("https") { download(&place).await } else { Ok(std::fs::read_to_string(&place).unwrap()) };
        let now = chrono::Utc::now().timestamp_millis();
        let (name, events) = read(&file.unwrap(), now, now + AHEAD * 24 * HOUR).unwrap();
        println!("{} has {} events", name.len(), events.len());
        events.iter().take(3).for_each(|e| println!("{} {}", local(e.start), event_text(e)));
        assert!(!events.is_empty());
    }

    /// MAGIC_DATA has the models.
    #[tokio::test]
    #[ignore = "needs the models"]
    async fn meetings_are_answered() {
        use crate::{chat, magic::news};
        let core = Core::new(crate::paths::Paths::new(std::env::var("MAGIC_DATA").unwrap().into(), None)).unwrap();
        let day = |ahead: i64| (Local::now() + Duration::days(ahead)).format("%Y%m%d").to_string();
        let event = |ahead, from: &str, to: &str, title: &str| {
            format!("BEGIN:VEVENT\r\nUID:{title}\r\nDTSTART:{0}T{from}\r\nDTEND:{0}T{to}\r\nSUMMARY:{title}\r\nEND:VEVENT\r\n", day(ahead))
        };
        let file = tempfile::NamedTempFile::with_suffix(".ics").unwrap();
        let events = event(0, "100000", "103000", "Stand up") + &event(0, "160000", "170000", "Printer visit")
            + &event(1, "110000", "120000", "GST review with Raghunath");
        std::fs::write(file.path(), format!("BEGIN:VCALENDAR\r\n{events}END:VCALENDAR\r\n")).unwrap();
        let place = file.path().to_str().unwrap();
        add(&core, place).await.unwrap();
        core.engine.warm_chat(&chat::system(&core).unwrap()).await.unwrap();
        let today = Local::now().format("%A, %-d %B %Y").to_string();
        for asked in ["what meetings do I have today?", "am I free tomorrow at 11?", "whats my plan for tmrw", "when does the office lease end?"] {
            let prepared = chat::prepare(&core, &[], asked, &today).await.unwrap();
            let mut told = String::new();
            chat::reply(&core, &prepared, |t| told.push_str(t)).await.unwrap();
            println!("### {asked}\n{}", told.trim());
            let calendar = about(&core.db, asked).unwrap().unwrap_or_default();
            let mut told = String::new();
            core.engine.generate(&news::find(&[], &calendar, asked), 200, None, |t| told.push_str(t)).await.unwrap();
            println!("drawer: {}", told.trim());
        }
        core.db.forget_calendar(place).unwrap();
        core.engine.shutdown();
    }

    #[test]
    fn days_and_times_are_found() {
        // A Saturday
        let today = day("2026-12-26");
        let at = |h, m| NaiveTime::from_hms_opt(h, m, 0);
        for (text, days, time) in [
            ("are you free on Monday at 11?", vec!["2026-12-28"], at(11, 0)),
            ("can we meet tmrw at 5", vec!["2026-12-27"], at(17, 0)),
            ("lunch on the 30th of December, 1:30 pm?", vec!["2026-12-30"], at(13, 30)),
            ("Jan 4 works?", vec!["2027-01-04"], None),
            ("today or tomorrow", vec!["2026-12-26", "2026-12-27"], None),
            ("I sat there with 40 people at the monthly meet", vec![], None),
            ("send me 3 files", vec![], None),
            ("next monday 9 am", vec!["2027-01-04"], at(9, 0)),
        ] {
            let found = when(text, today);
            let days: Vec<NaiveDate> = days.into_iter().map(day).collect();
            assert_eq!((found.days, found.time), (days, time), "{text}");
        }
    }

    #[test]
    fn days_are_moved_to_today() {
        let on = |text: &str, sent: &str| moved_to(text, day(sent), day("2026-12-28"));
        assert_eq!(on("Come call today, ok", "2026-12-27"), "Come call yesterday, ok");
        assert_eq!(on("free tmrw?", "2026-12-27"), "free today?");
        assert_eq!(on("see you tomorrow", "2026-12-24"), "see you on Friday 25 December");
        assert_eq!(on("Come call today", "2026-12-28"), "Come call today");
    }

    #[test]
    fn an_empty_calendar_is_said() {
        let db = Db::open(Path::new(":memory:"), &Key::for_tests()).unwrap();
        assert_eq!(meetings(&db, "any meetings today?").unwrap(), None);
        let calendar = |error: &str| Calendar { name: "Work".into(), place: "a".into(), error: error.into() };
        db.save_calendars(&[calendar("")]).unwrap();
        let told = |text: &str| meetings(&db, text).unwrap().unwrap_or_default();
        assert_eq!(told("any meetings today?"), "Your calendar is empty today.");
        assert_eq!(told("any meetings this week?"), match Local::now().weekday() {
            Weekday::Sun => "Your calendar is empty today.",
            _ => "Your calendar is empty for the rest of this week.",
        });
        assert_eq!(told("what about meetings next week"), "Your calendar is empty next week.");
        assert_eq!(told("any upcoming calls?"), "Your calendar is empty for the next seven days.");
        assert_eq!(told("did dev call me yesterday"), "");
        assert_eq!(told("find the lease"), "");
        let (from, _) = span(Local::now().date_naive() + Duration::days(1));
        let event = Event { start: from + 11 * HOUR, end: from + 12 * HOUR, all_day: false, title: "GST review".into(), place: "Room 2".into() };
        db.keep_events("a", vec![event]).unwrap();
        assert_eq!(told("any meetings tomorrow?"), "In your calendar\n- Tomorrow, 11:00 to 12:00: GST review (Room 2)");
        assert_eq!(whole(&db, "what's on my calendar tomorrow?").unwrap().unwrap(), told("any meetings tomorrow?"));
        assert_eq!(whole(&db, "what did Tara say about the meetings").unwrap(), None);
        db.save_calendars(&[calendar("No internet")]).unwrap();
        assert_eq!(told("any meetings today?"), "I can't reach your calendar right now.");
    }

    #[test]
    fn free_time_is_looked_up() {
        let db = Db::open(Path::new(":memory:"), &Key::for_tests()).unwrap();
        assert_eq!(hint(&db, "free tomorrow at 11?", Local::now().timestamp_millis()).unwrap(), None);
        let place = "https://calendar.example/a.ics".to_string();
        db.save_calendars(&[Calendar { name: "Work".into(), place: place.clone(), error: String::new() }]).unwrap();
        let (from, _) = span(Local::now().date_naive() + Duration::days(1));
        let event = Event {
            start: from + 11 * HOUR,
            end: from + 12 * HOUR,
            all_day: false,
            title: "GST review".into(),
            place: "Room 2".into(),
        };
        db.save_events(&[(place.clone(), vec![event])], &db.calendars().unwrap()).unwrap();
        let say = |text: &str| hint(&db, text, Local::now().timestamp_millis()).unwrap();
        assert_eq!(say("are you free tomorrow at 11:30?").unwrap(), "Tomorrow at 11:30 you have GST review until 12:00");
        assert_eq!(say("call tomorrow at 5?").unwrap(), "Tomorrow at 17:00 is free");
        assert_eq!(say("any time tomorrow to meet?").unwrap(), "Tomorrow you have 11:00 to 12:00 \"GST review\" (Room 2)");
        assert_eq!(say("the invoice is wrong"), None);
        assert!(about(&db, "what meetings do I have tomorrow").unwrap().unwrap().contains("11:00 to 12:00 \"GST review\""));
        let free = |text: &str| am_i_free(&db, text).unwrap();
        assert_eq!(free("am I free tomorrow at 11?").unwrap(), "Tomorrow at 11:00 you have GST review until 12:00.");
        assert_eq!(free("am i busy").unwrap(), "Today is free.");
        assert_eq!(free("is the parking free on monday"), None);
        assert_eq!(without_marks("At 11:00 [Calendar]. Ok [Sunday 27 December] [1]"), "At 11:00. Ok [1]");
        assert_eq!(about(&db, "when does the lease end").unwrap(), None);
        db.forget_calendar(&place).unwrap();
        assert!(db.events(0, i64::MAX).unwrap().is_empty());
    }
}
