//! Chat apps that name the parts of their page, so every message says itself who wrote it and when. The names are the
//! ones the apps use themselves.
use super::node::{Area, Kind, Node, View, bare};
use super::times::{clock, day, is_day_first, moment, today};
use super::whatsapp::order;
use super::{Entry, List, Open};
use crate::messages::{ME, Message, Talk};
use chrono::{NaiveDate, NaiveTime};
use std::ops::Range;

/// How a part is recognised.
#[derive(Clone, Copy)]
enum Mark {
    /// Its id starts like this
    Id(&'static str),
    /// One of its classes is this
    Class(&'static str),
    /// One of its classes starts like this. Many apps add letters that change with every version.
    Starts(&'static str),
}

impl Mark {
    fn fits(&self, node: &Node) -> bool {
        match self {
            Mark::Id(start) => node.id.starts_with(start),
            Mark::Class(class) => node.has_class(class),
            Mark::Starts(start) => node.class.split_whitespace().any(|c| c.starts_with(start)),
        }
    }
}

fn fits(marks: &[Mark], node: &Node) -> bool {
    marks.iter().any(|m| m.fits(node))
}

/// Where the exact time of a message is.
#[derive(Clone, Copy, PartialEq)]
enum When {
    /// In its number, counted from 2015
    Discord,
    /// In its number, in seconds
    Seconds,
    /// In its number, in milliseconds
    Milliseconds,
    /// Only the minute stands there, and the day over the first message of that day
    Shown,
}

struct Marks {
    name: &'static str,
    message: &'static [Mark],
    sender: &'static [Mark],
    text: &'static [Mark],
    /// Quoted messages and the like, which are not part of the message
    skip: &'static [Mark],
    /// Something on the user's own messages only
    own: &'static [Mark],
    /// Where the name of the user stands
    user: &'static [Mark],
    title: &'static [Mark],
    day: &'static [Mark],
    when: When,
    /// The chats on the side
    entry: &'static [Mark],
}

const MARKS: &[Marks] = &[
    Marks {
        name: "Discord",
        message: &[Mark::Id("chat-messages-")],
        sender: &[Mark::Starts("username_")],
        text: &[Mark::Id("message-content-"), Mark::Id("message-accessories-")],
        skip: &[Mark::Id("message-reply-context-"), Mark::Starts("repliedMessage_"), Mark::Starts("reactions_")],
        own: &[],
        user: &[Mark::Starts("panels_")],
        title: &[],
        day: &[],
        when: When::Discord,
        entry: &[],
    },
    Marks {
        name: "Slack",
        message: &[Mark::Id("message-list_")],
        sender: &[Mark::Class("c-message__sender_button"), Mark::Class("c-message__sender")],
        text: &[
            Mark::Class("c-message_kit__blocks"),
            Mark::Class("p-rich_text_block"),
            Mark::Class("c-message_kit__text"),
            Mark::Class("c-message__body"),
        ],
        skip: &[Mark::Class("c-reaction_bar"), Mark::Class("c-message__reply_bar")],
        own: &[],
        user: &[Mark::Class("p-ia__nav__user__button"), Mark::Class("p-ia__nav__user")],
        title: &[Mark::Class("p-view_header__channel_title"), Mark::Class("p-view_header__member_name")],
        day: &[],
        when: When::Seconds,
        entry: &[Mark::Class("p-channel_sidebar__channel")],
    },
    Marks {
        name: "Teams",
        message: &[Mark::Id("message-body-"), Mark::Starts("fui-ChatMessage"), Mark::Starts("fui-ChatMyMessage")],
        sender: &[Mark::Id("author-"), Mark::Class("fui-ChatMessage__author")],
        text: &[Mark::Id("content-"), Mark::Class("fui-ChatMessage__body"), Mark::Class("fui-ChatMyMessage__body")],
        skip: &[Mark::Id("reactions-"), Mark::Id("reply-chain-")],
        own: &[Mark::Starts("fui-ChatMyMessage")],
        user: &[],
        title: &[Mark::Id("chat-header-title"), Mark::Id("chat-topic")],
        day: &[],
        when: When::Milliseconds,
        entry: &[Mark::Id("chat-list-item"), Mark::Class("fui-TreeItem")],
    },
    Marks {
        name: "Signal",
        message: &[Mark::Class("module-message")],
        sender: &[Mark::Class("module-message__author")],
        text: &[Mark::Class("module-message__text")],
        skip: &[Mark::Starts("module-quote"), Mark::Starts("module-message__reactions")],
        own: &[Mark::Class("module-message--outgoing")],
        user: &[],
        title: &[Mark::Starts("module-ConversationHeader__header__info__title")],
        day: &[Mark::Starts("TimelineDateHeader")],
        when: When::Shown,
        entry: &[],
    },
    Marks {
        name: "Telegram",
        // The two versions of its website
        message: &[Mark::Class("message-list-item"), Mark::Class("bubble")],
        sender: &[Mark::Class("message-title-name"), Mark::Class("message-title"), Mark::Class("peer-title")],
        text: &[Mark::Class("text-content"), Mark::Class("message")],
        skip: &[
            Mark::Class("EmbeddedMessage"),
            Mark::Class("reply"),
            Mark::Class("Reactions"),
            Mark::Class("reactions"),
            Mark::Class("MessageMeta"),
            Mark::Class("time"),
        ],
        own: &[Mark::Class("own"), Mark::Class("is-out")],
        user: &[],
        title: &[Mark::Class("ChatInfo"), Mark::Class("chat-info")],
        day: &[Mark::Class("sticky-date"), Mark::Class("is-date")],
        when: When::Shown,
        entry: &[Mark::Class("ListItem"), Mark::Class("chatlist-chat")],
    },
];

pub fn open_chat(app: &str, view: &View, window: &str) -> Option<Open> {
    if app == "Instagram" {
        return by_side(view, window);
    }
    let marks = MARKS.iter().find(|m| m.name == app)?;
    read(app, marks, view, title_of(app, marks, view, window)?)
}

/// What stands there, also if it is no private chat.
pub fn any_place(app: &str, view: &View) -> Option<Open> {
    let marks = MARKS.iter().find(|m| m.name == app)?;
    read(app, marks, view, ("Channel".into(), false))
}

fn read(app: &str, marks: &Marks, view: &View, (title, direct): (String, bool)) -> Option<Open> {
    let all = 0..view.0.len();
    let messages = view.all(all.clone(), |n| fits(marks.message, n));
    let user = view.find(all.clone(), |n| !marks.user.is_empty() && fits(marks.user, n)).map(|at| own_name(view, at));

    let mut parts: Vec<(usize, bool)> = messages.iter().map(|m| (*m, true)).collect();
    if !marks.day.is_empty() {
        parts.extend(view.all(all, |n| fits(marks.day, n)).into_iter().map(|d| (d, false)));
        parts.sort_unstable();
    }
    let shown: Vec<String> = parts.iter().filter(|p| !p.1).map(|p| view.text(view.whole(p.0))).collect();
    let day_first = is_day_first(&shown.iter().map(String::as_str).collect::<Vec<_>>(), today());
    let mut date: Option<NaiveDate> = None;
    let mut writer = String::new();
    let mut read = Vec::new();
    let mut area = Area::default();
    for (at, is_message) in parts {
        let whole = view.whole(at);
        if !is_message {
            date = day(&view.text(whole), today(), day_first).or(date);
            continue;
        }
        area = around(area, view.0[at].area);
        let skipped = view.all(whole.clone(), |n| fits(marks.skip, n));
        let is_skipped = |i: usize| skipped.iter().any(|s| view.whole(*s).contains(&i));
        let first = |marks: &[Mark]| whole.clone().find(|i| fits(marks, &view.0[*i]) && !is_skipped(*i));
        if let Some(name) = first(marks.sender) {
            writer = view.named(name).lines().next().unwrap_or("").to_string();
        }
        let is_user = whole.clone().any(|i| fits(marks.own, &view.0[i]))
            || user.as_ref().is_some_and(|u| !u.is_empty() && bare(u) == bare(&writer));
        let number = number_of(marks, view, whole.clone());
        // Discord puts the message that is answered inside, with a number of its own
        let is_own_text = |n: &Node| app != "Discord" || number.is_none_or(|(_, id)| n.id.ends_with(id));
        let mut pieces: Vec<usize> = Vec::new();
        let mut has_picture = false;
        let mut outside = whole.start;
        for i in whole.clone() {
            if i < outside || !fits(marks.text, &view.0[i]) || is_skipped(i) || !is_own_text(&view.0[i]) {
                continue;
            }
            outside = view.whole(i).end;
            let letters = view.letters(view.whole(i));
            pieces.extend(letters.into_iter().filter(|l| !is_skipped(*l) && !is_mark(&view.0[*l].name)));
            has_picture |= view.0[view.whole(i)].iter().any(is_photo);
        }
        let mut text = view.join(&pieces);
        if text.is_empty() && (has_picture || view.0[whole.clone()].iter().any(is_photo)) {
            text = "(photo)".into();
        }
        let time = match marks.when {
            When::Shown => {
                let time = whole.clone().rev().find_map(|i| clock(&view.0[i].name));
                time.zip(date).map(|(time, date)| moment(date, time))
            }
            _ => number.map(|(time, _)| time),
        };
        let Some(time) = time else { continue };
        if text.is_empty() {
            continue;
        }
        let sender = match (is_user, writer.is_empty()) {
            (true, _) => ME.to_string(),
            (false, false) => writer.clone(),
            (false, true) => title.clone(),
        };
        let id = number.filter(|_| marks.when != When::Shown).map(|(_, id)| id.to_string()).unwrap_or_default();
        read.push(Message { id, time, sender, text, picture: None });
    }
    if marks.when == When::Shown {
        order(&mut read);
    }
    let talk = Talk { title, direct, ..Default::default() };
    Some(Open { talk, messages: read, area })
}

fn around(all: Area, one: Area) -> Area {
    if all.is_empty() {
        return one;
    }
    let (left, top) = (all.left.min(one.left), all.top.min(one.top));
    Area { left, top, right: all.right.max(one.right), bottom: all.bottom.max(one.bottom) }
}

fn is_mark(text: &str) -> bool {
    ["(edited)", "Edited", "(bearbeitet)"].contains(&text.trim())
}

fn is_photo(node: &Node) -> bool {
    node.kind == Kind::Picture && node.area.width() > 90 && node.area.height() > 60
}

/// The name of the user is the first text there. Some apps say "User: Riya Sen".
fn own_name(view: &View, at: usize) -> String {
    let text = view.named(at);
    let name = text.lines().next().unwrap_or("");
    name.split_once(": ").map_or(name, |(_, name)| name).trim().to_string()
}

/// The time in the number of a message, and the number itself.
fn number_of<'a>(marks: &Marks, view: &'a View, whole: Range<usize>) -> Option<(i64, &'a str)> {
    if marks.when == When::Shown {
        return None;
    }
    view.0[whole].iter().filter(|n| fits(marks.message, n) || fits(marks.text, n)).find_map(|node| {
        let number = node.id.rsplit(['-', '_']).next()?;
        let whole: i64 = number.split('.').next()?.parse().ok()?;
        let time = match marks.when {
            When::Discord => (whole >> 22) + 1_420_070_400_000,
            When::Seconds => {
                let after: i64 = number.split_once('.').and_then(|(_, n)| n.get(..3)?.parse().ok()).unwrap_or(0);
                whole * 1000 + after
            }
            _ => whole,
        };
        // From 2010 to 2100
        (1_262_300_000_000..4_102_440_000_000).contains(&time).then_some((time, number))
    })
}

/// The name of the open chat, and if it is with one person. Nothing for places that are not a chat.
fn title_of(app: &str, marks: &Marks, view: &View, window: &str) -> Option<(String, bool)> {
    let in_page = || {
        let at = view.find(0..view.0.len(), |n| !marks.title.is_empty() && fits(marks.title, n))?;
        view.text(view.whole(at)).lines().next().map(str::to_string).filter(|t| !t.is_empty())
    };
    // "(2) Discord | @riya" and "@riya - Discord", "Riya Sen (DM) - Falcon - Slack", "Chat | Riya | Microsoft Teams"
    let mut window = window.trim();
    if let Some((count, rest)) = window.strip_prefix('(').and_then(|w| w.split_once(')'))
        && count.chars().all(|c| c.is_ascii_digit())
    {
        window = rest.trim();
    }
    window = window.trim_start_matches(['\u{2022}', '*', '!', ' ']);
    match app {
        "Discord" => {
            let parts: Vec<&str> =
                window.split(" | ").flat_map(|p| p.split(" - ")).map(str::trim).filter(|p| *p != "Discord").collect();
            let [name] = parts[..] else { return None };
            // Channels of a server are public talk, and their title names the server too
            let is_place = name.starts_with('#') || ["Friends", "Discord", ""].contains(&name);
            (!is_place).then(|| (name.trim_start_matches('@').to_string(), !name.contains(',')))
        }
        "Slack" => {
            let name = window.split(" - ").next().unwrap_or("").trim();
            let direct = name.ends_with("(DM)");
            let name = name.trim_end_matches("(DM)").trim_end_matches("(Channel)").trim().to_string();
            Some(name).filter(|n| !n.is_empty() && n != "Slack").or_else(in_page).map(|n| (n, direct))
        }
        "Teams" => {
            let parts: Vec<&str> = window.split(" | ").map(str::trim).collect();
            let name = match parts[..] {
                [_, name, .., "Microsoft Teams"] => Some(name.to_string()),
                _ => None,
            };
            let name = in_page().or(name)?;
            let direct = !name.contains(',');
            Some((name, direct))
        }
        _ => {
            let name = in_page()?;
            let incoming = view.0.iter().any(|n| fits(marks.sender, n) && !n.area.is_empty() && app == "Signal");
            Some((name, !incoming))
        }
    }
}

/// The chats on the side, for the apps that may be opened one after the other.
pub fn list(app: &str, view: &View) -> Option<List> {
    let marks = MARKS.iter().find(|m| m.name == app)?;
    let found = view.all(0..view.0.len(), |n| !marks.entry.is_empty() && fits(marks.entry, n));
    let mut area = Area::default();
    let mut entries = Vec::new();
    for at in found {
        let node = &view.0[at];
        let letters = view.letters(view.whole(at));
        let Some(first) = letters.first() else { continue };
        let title = view.0[*first].name.trim().to_string();
        let is_count = letters.iter().skip(1).any(|i| view.0[*i].name.trim().parse::<u32>().is_ok());
        let unread = is_count
            || view.0[view.whole(at)].iter().any(|n| {
                let class = n.class.to_lowercase();
                class.contains("unread") && !class.contains("no-unread") || n.name.to_lowercase().starts_with("unread")
            });
        area = around(area, node.area);
        entries.push(Entry { title, unread, area: node.area, at, ..Default::default() });
    }
    Some(List { entries, area })
}

/// Instagram names nothing. What the user wrote stands on the right, and a time stands between the messages only
/// now and then.
fn by_side(view: &View, _window: &str) -> Option<Open> {
    let write_box = view.last_box()?;
    let area = view.0[write_box].area;
    let page = view.page();
    let pane = Area { left: area.left - 60, top: page.top, right: area.right + 120, bottom: area.top - 8 };
    let letters: Vec<usize> = view
        .letters(0..write_box)
        .into_iter()
        .filter(|i| {
            let a = view.0[*i].area;
            a.left >= pane.left && a.right <= pane.right && a.width() > 1 && a.height() > 1
        })
        .collect();
    let title = view.0[*letters.first()?].name.trim().to_string();
    let mut messages: Vec<Message> = Vec::new();
    let mut when: Option<i64> = None;
    for i in letters.iter().skip(1) {
        let node = &view.0[*i];
        if let Some(time) = day_and_time(&node.name) {
            when = Some(time);
            continue;
        }
        let Some(start) = when.filter(|_| node.area.height() >= 12) else { continue };
        let (before, after) = (node.area.left - pane.left, pane.right - node.area.right);
        if (before - after).abs() < 30 {
            continue;
        }
        let sender = if before > after { ME.to_string() } else { title.clone() };
        let time = messages.last().filter(|m| m.time >= start).map_or(start, |m| m.time + 1);
        messages.push(Message { time, sender, text: node.name.trim().to_string(), ..Default::default() });
    }
    let talk = Talk { title, direct: true, ..Default::default() };
    (!messages.is_empty()).then_some(Open { talk, messages, area: pane })
}

/// "10:45 AM", "Yesterday 10:45 AM", "Mon 21:05" or "12 Dec 2026, 21:05".
pub fn day_and_time(text: &str) -> Option<i64> {
    let text = text.trim().replace(['\u{202f}', '\u{a0}'], " ");
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() || words.len() > 7 {
        return None;
    }
    for take in [1, 2] {
        let split = words.len().checked_sub(take)?;
        let Some(time) = clock(&words[split..].join(" ")) else { continue };
        let before = words[..split].join(" ");
        let before = before.trim_end_matches(" at").trim_end_matches(',').trim();
        let date =
            if before.is_empty() { Some(today()) } else { day(before, today(), is_day_first(&[before], today())) };
        if let Some(date) = date {
            return Some(moment(date, time)).filter(|t| *t > moment(NaiveDate::MIN, NaiveTime::MIN));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::node::made_up::view;
    use super::*;

    fn told(open: &Open) -> Vec<String> {
        open.messages.iter().map(|m| format!("{}: {}", m.sender, m.text)).collect()
    }

    const DISCORD: &str = r#"page 0,0 1280x700 "@Kiran - Discord"
  group.panels_ab12 8,601 359x57 "User status and settings"
    text 59,610 45x22 "arvindb"
  group.chatContent_z 375,81 571x585
    item#chat-messages-100-1321000000000000000.messageListItem_x 375,77 555x383
      text 447,79 159x23 "Kiran — 20:14"
        button.username_2.clickable_2 447,79 63x22 "Kiran"
        text#message-timestamp-1321000000000000000 565,83 95x17
          text 565,83 95x17 "Yesterday at 20:14"
      group#message-content-1321000000000000000.markup_k 447,101 459x20
        text 447,101 100x20 "yo u on?"
    item#chat-messages-100-1321000040000000000 375,460 555x27
      group#message-reply-context-1321000040000000000.repliedMessage_c 375,440 555x20
        text 380,440 50x20 "Kiran"
        group#message-content-1321000000000000000 440,440 100x20
          text 440,440 100x20 "yo u on?"
      text 447,79 159x23 "arvindb"
        button.username_2 447,79 63x22 "arvindb"
      group#message-content-1321000040000000000 375,462 531x23
        text 375,462 531x23 "in 5"
        text 910,462 31x13 "(edited)"
    item#chat-messages-100-1321000080000000000 375,490 555x200
      group#message-accessories-1321000080000000000 447,101 459x357
        img.lazyImg_i 447,103 314x351 "Image"
  box 447,601 287x56 "Message @Kiran"
"#;

    #[test]
    fn discord_says_who_wrote() {
        let open = open_chat("Discord", &view(DISCORD), "@Kiran - Discord").unwrap();
        assert_eq!((open.talk.title.as_str(), open.talk.direct), ("Kiran", true));
        assert_eq!(told(&open), ["Kiran: yo u on?", "Me: in 5", "Me: (photo)"]);
        assert_eq!(open.messages[0].id, "1321000000000000000");
        assert_eq!(open.messages[0].time, (1321000000000000000i64 >> 22) + 1_420_070_400_000);
        // Servers are not private chats
        assert!(open_chat("Discord", &view(DISCORD), "#general | Falcon Club - Discord").is_none());
        assert!(open_chat("Discord", &view(DISCORD), "(3) Discord | Friends").is_none());
        assert_eq!(told(&any_place("Discord", &view(DISCORD)).unwrap()).len(), 3);
        let group = open_chat("Discord", &view(DISCORD), "(3) Discord | Kiran, Tara").unwrap();
        assert!(!group.talk.direct);
    }

    #[test]
    fn slack_and_teams_are_read() {
        let slack = view(
            r#"page 0,0 1280x700
  button.p-ia__nav__user__button 10,600 40x40 "User: Arvind Rao"
  item#message-list_1766700000~123456 300,100 700x50
    button.c-message__sender_button 340,100 80x20 "Riya Sen"
      text 340,100 80x20 "Riya Sen"
    group.c-message_kit__blocks 340,120 500x20
      group.p-rich_text_block 340,120 500x20
        text 340,120 200x20 "Can you send the ledger?"
  item#message-list_1766700060~000200 300,150 700x50
    button.c-message__sender_button 340,150 80x20 "Arvind Rao"
      text 340,150 80x20 "Arvind Rao"
    group.c-message_kit__blocks 340,170 500x20
      text 340,170 200x20 "On it"
  box 340,600 500x40 "Message"
"#,
        );
        let open = open_chat("Slack", &slack, "Riya Sen (DM) - Falcon - Slack").unwrap();
        assert_eq!((open.talk.title.as_str(), open.talk.direct), ("Riya Sen", true));
        assert_eq!(told(&open), ["Riya Sen: Can you send the ledger?", "Me: On it"]);
        assert_eq!(open.messages[0].time, 1_766_700_000_123);

        let teams = view(
            r#"page 0,0 1280x700
  group.fui-ChatMessage 300,100 700x60
    text#author-1766700000123 340,100 80x20 "Riya Sen"
    text#timestamp-1766700000123 440,100 80x20 "10:20"
    group#content-1766700000123 340,120 500x20
      text 340,120 200x20 "Is the ledger done?"
  group.fui-ChatMyMessage 300,170 700x60
    text#timestamp-1766700100123 440,170 80x20 "10:22"
    group#content-1766700100123 340,190 500x20
      text 340,190 200x20 "Yes"
  box 340,600 500x40 "Type a message"
"#,
        );
        let open = open_chat("Teams", &teams, "Chat | Riya Sen | Microsoft Teams").unwrap();
        assert_eq!(told(&open), ["Riya Sen: Is the ledger done?", "Me: Yes"]);
        assert_eq!(open.messages[1].time, 1_766_700_100_123);
    }

    #[test]
    fn instagram_and_signal_are_read() {
        let page = view(
            r#"page 0,0 1280x700
  group 400,0 800x80
    text 470,20 100x20 "Tara"
  text 760,100 120x14 "Yesterday 9:05 PM"
  text 470,140 160x18 "did you see the reel"
  text 980,180 180x18 "yes, so good"
  box 460,640 640x30 "Message..."
"#,
        );
        let open = open_chat("Instagram", &page, "Instagram • Chats").unwrap();
        assert_eq!(told(&open), ["Tara: did you see the reel", "Me: yes, so good"]);

        let page = view(
            r#"page 0,0 1280x700
  group.module-ConversationHeader__header__info__title 400,20 100x20
    text 400,20 100x20 "Riya"
  group.TimelineDateHeader.TimelineDateHeader--inline 700,100 60x20
    text 700,100 60x20 "Yesterday"
  group.module-message.module-message--incoming 400,130 300x40
    group.module-message__text 410,135 200x20
      text 410,135 200x20 "key is with the guard"
    group.module-message__metadata__date 620,150 40x12
      text 620,150 40x12 "8:14 PM"
  group.module-message.module-message--outgoing 800,180 300x40
    group.module-message__text 810,185 200x20
      text 810,185 200x20 "thanks"
    text 1020,200 40x12 "8:15 PM"
  box 460,640 640x30 "Message"
"#,
        );
        let open = open_chat("Signal", &page, "Signal").unwrap();
        assert_eq!(told(&open), ["Riya: key is with the guard", "Me: thanks"]);
        assert!(open.messages[1].time - open.messages[0].time == 60_000 && open.talk.direct);
    }
}
