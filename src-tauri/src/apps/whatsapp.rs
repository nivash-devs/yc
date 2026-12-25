//! WhatsApp for Windows and WhatsApp Web, which are the same page. It gives its parts no lasting names, so they are
//! told apart by what they are and where they stand.
use super::node::{Area, Kind, Node, View};
use super::times::{clock, day, is_day_first, moment};
use super::{Entry, List, Open};
use crate::messages::{ME, Message, Talk};
use chrono::NaiveDate;
use std::ops::Range;

const DELETED: &[&str] = &["This message was deleted", "You deleted this message", "This message was deleted by admin"];
const LABELS: &[&str] =
    &["Forwarded", "Forwarded many times", "Edited", "Pinned", "Starred", "Read more", "Business Account"];

/// The list of chats on the left.
fn grid(view: &View) -> Option<Range<usize>> {
    view.find(0..view.0.len(), |n| n.kind == Kind::Grid).map(|at| view.whole(at))
}

pub fn list(view: &View, today: NaiveDate) -> Option<List> {
    let grid = grid(view)?;
    let area = view.0[grid.start].area;
    let rows = view.all(grid.start + 1..grid.end, |n| n.kind == Kind::Row);
    let days: Vec<&str> = view.letters(grid.clone()).into_iter().map(|i| view.0[i].name.as_str()).collect();
    let day_first = is_day_first(&days.iter().rev().copied().collect::<Vec<_>>(), today);
    let entries = rows.into_iter().filter_map(|row| entry(view, row, today, day_first)).collect();
    Some(List { entries, area })
}

fn entry(view: &View, row: usize, today: NaiveDate, day_first: bool) -> Option<Entry> {
    let whole = view.whole(row);
    // A cell around everything, and in it one for the title and one for the marks at the end
    let outer = view.find(row + 1..whole.end, |n| n.kind == Kind::Row)?;
    let cells = view.all(outer + 1..view.whole(outer).end, |n| n.kind == Kind::Row);
    let head = *cells.first()?;
    // "3 unread messages" is there for screen readers only, squeezed into a thin strip
    let is_shown = |i: &usize| view.0[*i].area.height() < 60 && view.0[*i].area.width() > 3;
    let all = view.letters(view.whole(head));
    let shown: Vec<usize> = all.iter().copied().filter(is_shown).collect();
    let (time, title) = shown.split_last()?;
    let time = view.0[*time].name.trim();
    let title = view.join(title);
    if title.is_empty() {
        return None;
    }
    let marks = cells.get(1).map(|c| view.whole(*c)).unwrap_or(0..0);
    let has_count = view.letters(marks.clone()).iter().any(|i| view.0[*i].name.trim().parse::<u32>().is_ok());
    let unread = has_count || all.len() > shown.len();
    let quiet = view.0[marks.clone()].iter().any(|n| n.name.to_lowercase().contains("muted"));

    let start = view.whole(head).end;
    let mut pieces = view.letters(start..if marks.is_empty() { view.whole(outer).end } else { marks.start });
    // In a group the name of the writer comes first, then ": " on its own
    let colon = pieces.iter().take(8).position(|i| view.0[*i].name.trim() == ":");
    let sender = colon.map(|at| view.join(&pieces[..at]));
    if let Some(at) = colon {
        pieces.drain(..=at);
    }
    let text = view.join(&pieces);
    let is_group = sender.is_some();
    // A small sign without a name before the text can be the tick of the user's own message, or stand for a photo
    let first = pieces.first().copied().unwrap_or(start);
    let has_sign = view.0[start.min(first)..first]
        .iter()
        .any(|n| n.name.is_empty() && (10..=26).contains(&n.area.width()) && n.area.height() <= 26);
    let last = match clock(time) {
        Some(time) => moment(today, time),
        None => day(time, today, day_first).map_or(0, |day| moment(day, chrono::NaiveTime::MIN)),
    };
    // Without the minute it can not be told apart from the same message in the chat
    let is_clear = !has_sign && clock(time).is_some();
    let sender = match sender.as_deref().map(clean_name) {
        Some(name) if name == "You" => ME.to_string(),
        Some(name) => name,
        None if view.0[start..whole.end].iter().any(is_tick) => ME.to_string(),
        None => title.clone(),
    };
    let newest = is_clear.then(|| Message { time: last, sender, text, ..Default::default() });
    Some(Entry { title, unread, quiet, newest, last, is_group, area: view.0[row].area, at: row })
}

/// The marks under the user's own messages.
fn is_tick(node: &Node) -> bool {
    const TICKS: &[&str] = &["read", "delivered", "sent", "pending", "status-dblcheck", "status-check", "status-time"];
    node.kind != Kind::Text && TICKS.contains(&node.name.trim().to_lowercase().as_str())
}

/// Someone who is not saved is shown as "~ Name" or "Maybe Name".
fn clean_name(name: &str) -> String {
    name.trim().trim_start_matches("Maybe ").trim_start_matches(['~', ' ', '\u{202f}', '\u{a0}']).trim().to_string()
}

fn is_number(text: &str) -> bool {
    text.trim_start().starts_with('+')
        && text.chars().filter(char::is_ascii_digit).count() > 6
        && !text.chars().any(char::is_alphabetic)
}

pub fn open_chat(view: &View, today: NaiveDate) -> Option<Open> {
    let list = grid(view).unwrap_or(0..0);
    let write_box = view.last_box().filter(|b| *b > list.end)?;
    let banner = view.0[list.end..write_box].iter().rposition(|n| n.kind == Kind::Banner).map(|i| i + list.end)?;
    let head = view.whole(banner);
    let head_letters = view.letters(head.clone());
    let top = head_letters.iter().map(|i| view.0[*i].area.top).min()?;
    let on_top = |i: &&usize| view.0[**i].area.top < top + 14;
    let title = view.join(&head_letters.iter().filter(on_top).copied().collect::<Vec<_>>());
    let subtitle = view.join(&head_letters.iter().filter(|i| !on_top(i)).copied().collect::<Vec<_>>());

    let body = head.end..write_box;
    let rows = view.all(body.clone(), |n| n.kind == Kind::Row);
    let pane = view.0[banner].area;
    // Next to what others write in a group stands their picture, which opens their profile
    let in_a_row = |i: usize| rows.iter().any(|r| view.whole(*r).contains(&i));
    let (first, last) = (*rows.first().unwrap_or(&body.end), rows.last().map_or(body.start, |r| view.whole(*r).end));
    let is_group = subtitle.matches(',').count() > 0
        || (first.min(last)..last)
            .any(|i| view.0[i].kind == Kind::Button && !in_a_row(i) && view.0[i].area.left < pane.left + 60);

    let letters = view.letters(body.clone());
    let between: Vec<usize> = letters.into_iter().filter(|i| !in_a_row(*i)).collect();
    let days: Vec<&str> = between.iter().map(|i| view.0[*i].name.as_str()).collect();
    let day_first = is_day_first(&days, today);

    let mut date: Option<NaiveDate> = None;
    let mut writer = String::new();
    let mut messages: Vec<Message> = Vec::new();
    let mut undated: Vec<Message> = Vec::new();
    let mut parts: Vec<usize> = rows.iter().chain(&between).copied().collect();
    parts.sort_unstable();
    // A small sign with the day floats over the messages. It stands before all of them, so it says nothing.
    for at in parts.into_iter().filter(|p| *p >= first.min(*between.iter().find(|b| **b > first).unwrap_or(&first))) {
        if view.0[at].kind != Kind::Row {
            if let Some(found) = day(&view.0[at].name, today, day_first) {
                date = Some(found);
                writer.clear();
            }
            continue;
        }
        let Some(said) = message(view, at, pane, is_group) else { continue };
        let sender = match (said.is_user, said.name) {
            (true, _) => ME.to_string(),
            (false, Some(name)) => {
                writer.clone_from(&name);
                name
            }
            (false, None) if is_group => writer.clone(),
            (false, None) => title.clone(),
        };
        let mut message = Message { sender, text: said.text, ..Default::default() };
        match date {
            Some(date) => {
                message.time = moment(date, said.time);
                messages.push(message);
            }
            None => {
                message.time = moment(today, said.time);
                undated.push(message);
            }
        }
    }
    // The day over the first ones is out of sight. If no other day comes after them, they are from the day that floats.
    if messages.is_empty() && !undated.is_empty() {
        let floating = days.iter().find_map(|d| day(d, today, day_first));
        if let Some(date) = floating {
            let shift = moment(date, chrono::NaiveTime::MIN) - moment(today, chrono::NaiveTime::MIN);
            undated.iter_mut().for_each(|m| m.time += shift);
            messages = undated;
        }
    }
    order(&mut messages);
    let area = Area { top: pane.bottom, bottom: view.0[write_box].area.top - 12, ..pane };
    let talk = Talk { title, direct: !is_group, ..Default::default() };
    Some(Open { talk, messages, area })
}

/// Many messages share a minute. A few milliseconds keep them in their order.
pub fn order(messages: &mut [Message]) {
    let mut before = i64::MIN;
    for message in messages {
        if message.time <= before && before - message.time < 60_000 {
            message.time = before + 1;
        }
        before = message.time;
    }
}

struct Said {
    is_user: bool,
    name: Option<String>,
    text: String,
    time: chrono::NaiveTime,
}

fn message(view: &View, row: usize, pane: Area, is_group: bool) -> Option<Said> {
    let whole = view.whole(row);
    let letters = view.letters(whole.clone());
    let end = letters.iter().rposition(|i| clock(&view.0[*i].name).is_some())?;
    let time = clock(&view.0[letters[end]].name)?;
    let bubble = letters[..=end].iter().map(|i| view.0[*i].area).filter(|a| !a.is_empty());
    let (left, right) = bubble.fold((i32::MAX, i32::MIN), |(l, r), a| (l.min(a.left), r.max(a.right)));
    let ticks = view.0[whole.clone()].iter().any(is_tick);
    let is_user = ticks || left - pane.left > (pane.right - right).max(0) + 40;

    // The message this one answers is a button with another one in it
    let quoted = view.0[whole.clone()].iter().enumerate().map(|(i, n)| (i + whole.start, n)).find_map(|(i, n)| {
        let inside = view.whole(i);
        let has_button = view.0[inside.start + 1..inside.end].iter().any(|n| n.kind == Kind::Button);
        (n.kind == Kind::Button && has_button).then_some(inside)
    });
    let is_quoted = |i: &usize| quoted.as_ref().is_some_and(|q| q.contains(i));
    let mut pieces: Vec<usize> = letters[..end].iter().copied().filter(|i| !is_quoted(i)).collect();

    let mut name = None;
    let first = view.find(whole.clone(), |n| n.kind == Kind::Button);
    if let Some(first) = first.filter(|_| is_group && !is_user) {
        let inside = view.whole(first);
        // Only the name is a button at the very start with more words after it
        if pieces.first().is_some_and(|p| inside.contains(p)) && !is_quoted(&first) {
            name = Some(clean_name(&view.text(inside.clone()))).filter(|n| !n.is_empty());
            pieces.retain(|i| !inside.contains(i));
            if pieces.first().is_some_and(|i| is_number(&view.0[*i].name)) {
                pieces.remove(0);
            }
        }
    }
    pieces.retain(|i| !LABELS.contains(&view.0[*i].name.trim()));
    let mut text = view.join(&pieces);
    if DELETED.iter().any(|d| text.starts_with(d)) {
        return None;
    }
    let media = view.0[whole.clone()]
        .iter()
        .enumerate()
        .filter(|(i, _)| !is_quoted(&(i + whole.start)))
        .find_map(|(_, n)| media(n));
    if let Some(media) = media {
        // The length of a voice note is no text
        if text.chars().all(|c| c.is_ascii_digit() || ":. x\n".contains(c)) {
            text.clear();
        }
        text = format!("{text} {media}").trim().to_string();
    }
    (!text.is_empty()).then_some(Said { is_user, name, text, time })
}

/// What a message is if it is more than text. Only the words of the app itself are looked at.
fn media(node: &Node) -> Option<&'static str> {
    if !matches!(node.kind, Kind::Button | Kind::Picture | Kind::Other) || node.name.chars().count() > 60 {
        return None;
    }
    let name = node.name.trim().to_lowercase();
    let starts = |list: &[&str]| list.iter().any(|s| name.starts_with(s));
    if starts(&["play voice message", "voice message", "ptt-", "mic"]) {
        Some("(voice note)")
    } else if starts(&["open picture", "image", "photo", "media-image"]) {
        Some("(photo)")
    } else if starts(&["play video", "open video", "video", "media-play"]) {
        Some("(video)")
    } else if starts(&["sticker"]) {
        Some("(sticker)")
    } else if starts(&["download \"", "document", "open document", "open \""]) {
        Some("(file)")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::node::made_up::view;
    use super::*;

    const WINDOW: &str = r#"page 0,0 1280x672 "(2) WhatsApp"
  banner 65,35 380x60
    heading 80,50 80x30 "Chats"
  box 80,100 340x30 "Search"
  grid 65,189 369x17773 "Chat list"
    row 65,197 369x77 "2 unread messages Badminton 8:15 pm Kiran :  bring the ball"
      row 65,197 369x73 "all"
        group 88,208 48x49
        row 151,209 259x25 "x"
          text 151,210 15x314 "2 unread messages"
          text 151,211 95x20 "Badminton"
          text 355,216 54x15 "8:15 pm"
        group 151,235 233x21
          text 151,237 60x17 "~ Kiran"
          text 212,237 7x17 ": "
          text 220,237 100x17 "bring the ball "
          img.emoji 322,235 21x21 "⚽"
        row 389,235 21x21
          group 389,235 21x21 "Muted chat"
          text 389,235 21x21 "2"
    row 65,274 369x77 "Tara Yesterday see you"
      row 65,274 369x73
        row 151,285 259x25
          text 151,287 95x20 "Tara"
          text 355,292 54x15 "Yesterday"
        group 151,311 233x21
          img 151,311 16x16 "Read"
          text 170,313 60x17 "see you"
        row 0,0 0x0
  group 444,35 836x637
    banner 444,35 836x65
      button 444,35 627x65 "Click here for group info"
      text 515,47 121x20 "Badminton"
      text 515,69 137x17 "Kiran, Tara, You"
    group 818,104 78x25
      text 830,109 54x15 "Yesterday"
    group 444,-985 826x2593
      row 444,-900 826x45
        text 515,-890 200x17 "too old to know the day"
        text 720,-880 51x15 "9:00 pm"
      text 830,-800 54x15 "24/12/2026"
      group 444,-700 826x100
        button 466,-700 28x28 "Open chat details for ~ Kiran"
        row 444,-700 826x100
          button 515,-690 225x23 "Maybe Kiran"
            text 515,-690 12x16 "~ "
            text 527,-690 60x16 "Kiran"
          text 740,-690 87x14 "+91 00000 00000"
          text 515,-660 260x17 "Match on Saturday?"
          text 775,-650 51x15 "9:58 pm"
          button 515,-640 40x20 "reaction 👍. View reactions"
            img.emoji 515,-640 20x20 "👍"
      row 444,-600 826x60
        button 509,-600 321x40 "Quoted message"
          text 521,-598 100x16 "Kiran"
          button 521,-580 200x16 "Match on Saturday?"
            text 521,-580 200x16 "Match on Saturday?"
        text 1000,-560 100x17 "yes, at 7"
        text 1190,-550 51x15 "9:59 pm"
        img 1245,-550 16x16 "Read"
      row 444,-500 826x45
        button 707,-495 299x22 "~ Kiran changed their phone number"
          text 707,-495 245x15 "~ Kiran changed their phone number"
      text 830,-450 54x15 "Yesterday"
      row 444,-400 826x100
        button 515,-390 225x23 "Tara"
          text 515,-390 60x16 "Tara"
        button 515,-360 200x200 "Open picture"
        text 660,-150 51x15 "8:14 pm"
      row 444,-100 826x45
        text 515,-90 100x17 "the new mat"
        text 660,-80 51x15 "8:14 pm"
  box 547,623 670x23 "Type a message to Badminton"
"#;

    #[test]
    fn a_group_is_read_with_names_and_days() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        let open = open_chat(&view(WINDOW), today).unwrap();
        assert_eq!((open.talk.title.as_str(), open.talk.direct), ("Badminton", false));
        let told: Vec<String> = open
            .messages
            .iter()
            .map(|m| {
                let time = chrono::DateTime::from_timestamp_millis(m.time).unwrap().with_timezone(&chrono::Local);
                format!("{} {}: {}", time.format("%d %H:%M"), m.sender, m.text)
            })
            .collect();
        assert_eq!(
            told,
            [
                "24 21:58 Kiran: Match on Saturday?",
                "24 21:59 Me: yes, at 7",
                "25 20:14 Tara: (photo)",
                "25 20:14 Tara: the new mat"
            ]
        );
        assert!(open.messages[3].time > open.messages[2].time);
    }

    #[test]
    fn the_list_says_what_is_new() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        let list = list(&view(WINDOW), today).unwrap();
        let [group, tara] = &list.entries[..] else { panic!("{list:?}") };
        assert_eq!((group.title.as_str(), group.unread, group.quiet, group.is_group), ("Badminton", true, true, true));
        let newest = group.newest.as_ref().unwrap();
        assert_eq!((newest.sender.as_str(), newest.text.as_str()), ("Kiran", "bring the ball ⚽"));
        assert_eq!((tara.title.as_str(), tara.unread, tara.is_group), ("Tara", false, false));
        // Only the day is known, so it must not be kept as a message
        assert!(tara.newest.is_none() && tara.last > 0 && tara.last < group.last);
    }
}
