//! Checks the readers on windows that are really open, without showing what stands there. Reads only, touches nothing.
use entopia_lib::apps::{app_of, list, open_chat, system};

fn main() {
    println!("locked {}, may use the mouse {}", system::is_locked(), system::may_use_mouse());
    for window in system::windows() {
        let Some(app) = app_of(&window.program, &window.title) else { continue };
        let start = std::time::Instant::now();
        let Ok(shot) = system::snapshot(window.id) else {
            println!("{}: could not be read", app.name);
            continue;
        };
        let took = start.elapsed().as_millis();
        println!("{} ({} parts in {took} ms, minimized {})", app.name, shot.view.0.len(), window.is_minimized);
        if let Some(list) = list(app, &shot.view) {
            let count = |is: &dyn Fn(&entopia_lib::apps::Entry) -> bool| list.entries.iter().filter(|e| is(e)).count();
            println!(
                "  list: {} chats, {} unread, {} muted, {} groups, {} with their newest message, {} with a time",
                list.entries.len(),
                count(&|e| e.unread),
                count(&|e| e.quiet),
                count(&|e| e.is_group),
                count(&|e| e.newest.is_some()),
                count(&|e| e.last > 0)
            );
        }
        // Channels of a server are only read for a reply
        match open_chat(app, &shot.view, &window.title).or_else(|| entopia_lib::apps::marked::any_place(app.name, &shot.view)) {
            Some(open) => {
                let own = open.messages.iter().filter(|m| m.sender == "Me").count();
                let names: std::collections::HashSet<&str> = open.messages.iter().map(|m| m.sender.as_str()).collect();
                let hours = |m: Option<&entopia_lib::messages::Message>| {
                    m.map_or(0, |m| (chrono::Utc::now().timestamp_millis() - m.time) / 3_600_000)
                };
                let sorted = open.messages.windows(2).all(|m| m[0].time <= m[1].time);
                println!(
                    "  open: {} messages, {own} own, {} writers, direct {}, title of {} letters, from {} h to {} h ago, sorted {sorted}",
                    open.messages.len(),
                    names.len(),
                    open.talk.direct,
                    open.talk.title.chars().count(),
                    hours(open.messages.first()),
                    hours(open.messages.last())
                );
                let count = |is: &dyn Fn(&entopia_lib::messages::Message) -> bool| open.messages.iter().filter(|m| is(m)).count();
                println!(
                    "  {} by someone, {} replies, {} photos, {} without a time, chat id {}, user {}",
                    count(&|m| m.sender == "Someone"),
                    count(&|m| !m.reply.is_empty()),
                    count(&|m| m.photo.is_some()),
                    count(&|m| m.time == 0),
                    !open.talk.id.is_empty(),
                    !open.user.is_empty()
                );
            }
            None => println!("  no chat is open"),
        }
    }
}
