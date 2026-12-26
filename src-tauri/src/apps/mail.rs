//! Mails in Gmail and Outlook, as they stand open in the browser or the app.
use super::marked::day_and_time;
use super::node::{Area, Kind, View};
use super::{Entry, List, Open};
use crate::messages::{ME, Message, Talk};

pub fn open_mail(app: &str, view: &View, window: &str) -> Option<Open> {
    if app == "Gmail" { gmail(view, window) } else { outlook(view) }
}

fn talk(subject: &str, from: &str) -> Talk {
    // Newsletters and the like would fill up what is new in the chats
    let id = format!("{subject}\n{from}");
    Talk { id, title: subject.into(), quiet: true, ..Default::default() }
}

/// The classes of Gmail have been the same for more than ten years.
fn gmail(view: &View, window: &str) -> Option<Open> {
    let all = 0..view.0.len();
    let subject = view.find(all.clone(), |n| n.has_class("hP"))?;
    let subject_text = view.named(subject);
    let own = window.split(" - ").find(|p| p.contains('@')).unwrap_or("").trim().to_lowercase();
    let mut messages = Vec::new();
    let mut from = String::new();
    let mut area = Area::default();
    // Who wrote it stands over each text, in one of two ways that depend on the version of the page
    let mut above = subject;
    for body in view.all(subject..all.end, |n| n.has_class("a3s")) {
        let head = above..body;
        above = view.whole(body).end;
        let part = |classes: &[&str]| view.find(head.clone(), |n| classes.iter().any(|c| n.has_class(c)));
        let writer = part(&["qu"]).or_else(|| part(&["gD"])).map(|i| view.letters(view.whole(i))).unwrap_or_default();
        let is_address = |i: &&usize| view.0[**i].name.contains('@');
        let sender = view.join(&writer.iter().filter(|i| !is_address(i)).copied().collect::<Vec<_>>());
        let address = writer.iter().find(is_address).map(|i| view.0[*i].name.clone());
        let address = address.or_else(|| part(&["go"]).map(|i| view.named(i))).unwrap_or_default();
        let sender = if sender.is_empty() { address.trim_matches(['<', '>', ' ']).to_string() } else { sender };
        let Some(time) = part(&["g3"]).and_then(|i| when(&view.named(i))) else { continue };
        let is_user = !own.is_empty() && address.to_lowercase().contains(&own);
        if from.is_empty() {
            from.clone_from(&sender);
        }
        area = view.0[body].area;
        let text = view.text(view.whole(body));
        let sender = if is_user { ME.into() } else { sender };
        messages.push(Message { time, sender, text, ..Default::default() });
    }
    Some(Open { talk: talk(&subject_text, &from), messages, area, ..Default::default() })
}

fn outlook(view: &View) -> Option<Open> {
    let all = 0..view.0.len();
    let body = view.find(all.clone(), |n| n.name == "Message body" || n.id.starts_with("UniqueMessageBody"))?;
    let above = 0..body;
    let left = view.0[body].area.left - 200;
    let subject = above.clone().rev().find(|i| view.0[*i].kind == Kind::Heading && view.0[*i].area.left > left)?;
    // The name of the writer can be a heading too, further down than the subject
    let subject = above
        .clone()
        .find(|i| view.0[*i].kind == Kind::Heading && view.0[*i].area.left > left && view.named(*i).len() > 1)
        .unwrap_or(subject);
    let from = above.clone().rev().find_map(|i| view.0[i].name.strip_prefix("From: ")).unwrap_or("").trim().to_string();
    let time = (subject..body).rev().find_map(|i| when(&view.0[i].name))?;
    let from = from.split('<').next().unwrap_or("").trim().to_string();
    let text = view.text(view.whole(body));
    let sender = if from.is_empty() { "Someone".to_string() } else { from.clone() };
    let messages = vec![Message { time, sender, text, ..Default::default() }];
    Some(Open { talk: talk(&view.named(subject), &from), messages, area: view.0[body].area, ..Default::default() })
}

/// "Thu, Dec 24, 10:45 PM (2 days ago)"
fn when(text: &str) -> Option<i64> {
    day_and_time(text.split('(').next()?)
}

pub fn list(app: &str, view: &View) -> Option<List> {
    let all = 0..view.0.len();
    let mut entries = Vec::new();
    let mut area = Area::default();
    if app == "Gmail" {
        for at in view.all(all, |n| n.has_class("zA")) {
            let whole = view.whole(at);
            let part = |classes: [&str; 2]| {
                view.find(whole.clone(), |n| classes.iter().any(|c| n.has_class(c))).map(|i| view.named(i))
            };
            let (Some(from), Some(subject)) = (part(["yP", "zF"]), part(["bog", "bqe"])) else { continue };
            let node = &view.0[at];
            let (title, unread) = (format!("{from}\n{subject}"), node.has_class("zE"));
            entries.push(Entry { title, unread, area: node.area, at, ..Default::default() });
            area = if area.is_empty() { node.area } else { Area { bottom: node.area.bottom, ..area } };
        }
    } else {
        let is_mail = |i: usize| {
            let node = &view.0[i];
            node.kind == Kind::Item && node.name.split_whitespace().count() > 5 && node.area.height() > 40
        };
        for at in all.filter(|i| is_mail(*i)) {
            let node = &view.0[at];
            let unread = node.name.starts_with("Unread");
            entries.push(Entry { title: node.name.clone(), unread, area: node.area, at, ..Default::default() });
            area = if area.is_empty() { node.area } else { Area { bottom: node.area.bottom, ..area } };
        }
    }
    Some(List { entries, area })
}

/// The button that goes on to the next older mail, without a way over the list.
pub fn older(view: &View) -> Option<usize> {
    let is_older = |name: &str| ["Older", "Next", "Älter", "Más antiguos", "Plus anciens"].contains(&name.trim());
    view.find(0..view.0.len(), |n| n.kind == Kind::Button && is_older(&n.name))
}

fn button(view: &View, is_it: impl Fn(&str) -> bool) -> Option<usize> {
    view.find(0..view.0.len(), |n| n.kind == Kind::Button && is_it(n.name.trim()))
}

/// Leaves the mail and marks it as unread.
pub fn mark_unread(view: &View) -> Option<usize> {
    button(view, |name| name == "Mark as unread")
}

pub fn back(view: &View) -> Option<usize> {
    button(view, |name| name.starts_with("Back to "))
}

/// The button under the newest message.
pub fn reply(view: &View) -> Option<usize> {
    let is_reply = |i: &usize| {
        let node = &view.0[*i];
        [Kind::Button, Kind::Link].contains(&node.kind) && node.name.trim() == "Reply"
    };
    (0..view.0.len()).rev().find(is_reply)
}

#[cfg(test)]
mod tests {
    use super::super::node::made_up::view;
    use super::*;

    #[test]
    fn gmail_is_read() {
        let page = view(
            r#"page 0,0 1280x700 "Rent for January - arvind@falconbooks.example - Gmail"
  button.T-I 900,60 30x30 "Older"
  heading.hP 300,100 400x30 "Rent for January"
  group.adn.ads 300,140 800x200
    group.gD 340,150 80x20 "Riya Sen"
      text 340,150 80x20 "Riya Sen"
    group.g3 900,150 180x20 "Thu, Dec 24, 10:45 PM (2 days ago)"
    group.a3s.aiL 340,180 700x100
      text 340,180 300x20 "The rent goes up to 42,000 from January."
      text 340,210 300x20 "Is that fine?"
  group.adn.ads 300,340 800x200
    row.qu.yKyxu 340,350 200x20 "Arvind Rao arvind@falconbooks.example"
      text 340,350 80x20 "Arvind Rao"
      text 430,350 110x20 "arvind@falconbooks.example"
    row.g3 900,350 180x20 "25 Dec 2026, 22:41"
    group.a3s 340,380 700x100
      text 340,380 300x20 "Yes, fine."
"#,
        );
        let open = open_mail("Gmail", &page, "Rent for January - arvind@falconbooks.example - Gmail").unwrap();
        assert_eq!(open.talk.title, "Rent for January");
        assert_eq!(open.messages.len(), 2);
        assert_eq!(open.messages[0].sender, "Riya Sen");
        assert_eq!(open.messages[0].text, "The rent goes up to 42,000 from January.\nIs that fine?");
        assert_eq!(open.messages[1].sender, ME);
        assert!(older(&page).is_some());
    }

    #[test]
    fn the_inbox_is_listed() {
        let page = view(
            r#"page 0,0 1280x700
  row#:2b.zA.zE 300,100 900x40
    group.zF 340,100 80x20 "Riya Sen"
    group.bqe 440,100 80x20 "Rent for January"
  row#:2c.zA.yO 300,140 900x40
    group.yP 340,140 80x20 "Dev"
    group.bog 440,140 80x20 "Invoice 12"
"#,
        );
        let list = list("Gmail", &page).unwrap();
        assert_eq!(list.entries.iter().map(|e| e.unread).collect::<Vec<_>>(), [true, false]);
        assert_eq!(list.entries[1].title, "Dev\nInvoice 12");
    }

    #[test]
    fn outlook_is_read() {
        let page = view(
            r#"page 0,0 1280x700
  item 100,100 300x70 "Unread Dev Invoice 12 10:20 AM Please find the invoice"
  item 100,170 300x70 "Riya Sen Rent for January Thu 12/24 The rent goes up"
  heading 500,80 300x30 "Rent for January"
  button 540,130 200x20 "From: Riya Sen<riya@example.com>"
  text 900,130 180x20 "Thu 12/24/2026 10:45 PM"
  group 540,180 700x300 "Message body"
    text 540,180 300x20 "The rent goes up."
"#,
        );
        let open = open_mail("Outlook", &page, "").unwrap();
        assert_eq!((open.talk.title.as_str(), open.messages[0].sender.as_str()), ("Rent for January", "Riya Sen"));
        assert_eq!(open.messages[0].text, "The rent goes up.");
        let list = list("Outlook", &page).unwrap();
        assert_eq!(list.entries.iter().map(|e| e.unread).collect::<Vec<_>>(), [true, false]);
    }
}
