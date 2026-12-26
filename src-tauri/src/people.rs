//! Who is who. The user has another name in every app, and two people can share one. The user is known by the account
//! that is signed in, never by how the name sounds.
use crate::db::Db;
use crate::messages::{ME, Recent, SOMEONE};
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The names of the user in one app.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Account {
    /// Who is signed in, as the app shows it
    pub now: Vec<String>,
    /// Earlier names and other accounts. Only for finding the user in old messages that mention them.
    pub before: Vec<String>,
    /// What the user said themself
    pub told: Vec<String>,
}

/// An app for the card "You in your apps".
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Shown {
    app: String,
    names: Vec<String>,
    told: Vec<String>,
    /// People who wrote there, if the app does not say which one the user is
    ask: Vec<String>,
}

impl Account {
    fn all(&self) -> impl Iterator<Item = &String> {
        self.now.iter().chain(&self.told).chain(&self.before)
    }

    /// "@arvindb can you look" is about the user, and the model should not have to know that name.
    pub fn with_you(&self, text: &str) -> String {
        if !text.contains('@') {
            return text.into();
        }
        let mut names: Vec<&String> = self.all().filter(|n| !n.is_empty()).collect();
        // The longest first, so "@arvind b" does not turn into "@you b"
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        let mut text = text.to_string();
        for name in names {
            let mention = format!("@{}", name.trim_start_matches('@'));
            let mut from = 0;
            while let Some(at) = text[from..].find(&mention).map(|i| i + from) {
                let end = at + mention.len();
                let is_whole = !text[end..].starts_with(|c: char| c.is_alphanumeric() || c == '_');
                if is_whole {
                    text.replace_range(at..end, "@you");
                }
                from = at + if is_whole { 4 } else { mention.len() };
            }
        }
        text
    }
}

fn accounts(db: &Connection) -> Result<HashMap<String, Account>> {
    let stored: Option<String> =
        db.query_row("SELECT value FROM settings WHERE name = 'accounts'", [], |r| r.get(0)).optional()?;
    Ok(stored.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
}

impl Db {
    pub fn account(&self, app: &str) -> Result<Account> {
        self.account_in(&self.lock(), app)
    }

    pub(crate) fn account_in(&self, db: &Connection, app: &str) -> Result<Account> {
        Ok(accounts(db)?.remove(app).unwrap_or_default())
    }

    fn change_account(&self, app: &str, change: impl FnOnce(&mut Account)) -> Result<()> {
        let mut all = accounts(&self.lock())?;
        let account = all.entry(app.to_string()).or_default();
        let old = account.clone();
        change(account);
        if *account != old {
            self.save_setting("accounts", &serde_json::to_string(&all)?)?;
        }
        Ok(())
    }

    /// Takes over who is signed in. A new name or another account does not change who wrote the old messages.
    pub fn saw_user(&self, app: &str, names: &[String]) -> Result<()> {
        if names.is_empty() {
            return Ok(());
        }
        self.change_account(app, |account| {
            let old = std::mem::replace(&mut account.now, names.to_vec());
            account.before.retain(|n| !names.contains(n));
            let gone = old.into_iter().filter(|n| !names.contains(n));
            account.before.extend(gone);
        })
    }

    /// The user says which names are theirs in an app. What was stored under them turns into their own words.
    pub fn set_names(&self, app: &str, names: &[String]) -> Result<()> {
        let names: Vec<String> = names.iter().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect();
        self.change_account(app, |account| account.told = names.clone())?;
        let mut changed = Vec::new();
        for name in &names {
            let db = self.lock();
            let mut query = db.prepare_cached(
                "UPDATE messages SET sender = ?3, person = '' WHERE sender = ?2 AND chat_id IN
                     (SELECT id FROM talks WHERE app = ?1 AND NOT (direct AND title = ?2)) RETURNING chat_id",
            )?;
            let rows = query.query_map(params![app, name, ME], |r| r.get::<_, String>(0))?;
            changed.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        changed.sort();
        changed.dedup();
        changed.iter().try_for_each(|chat| self.index_chat(chat))
    }

    /// Every app with chats, and who the user is there.
    pub fn accounts(&self) -> Result<Vec<Shown>> {
        // The other apps mark what the user wrote themself
        const BY_NAME: &[&str] = &["Discord", "Slack"];
        let mut all = accounts(&self.lock())?;
        let mut shown = Vec::new();
        for app in self.networks()? {
            let account = all.remove(&app).unwrap_or_default();
            let is_unknown = BY_NAME.contains(&app.as_str()) && account.now.is_empty() && account.told.is_empty();
            let mut ask = Vec::new();
            if is_unknown {
                let db = self.lock();
                let mut query = db.prepare_cached(
                    "SELECT sender FROM messages m JOIN talks t ON t.id = m.chat_id
                     WHERE t.app = ?1 AND sender NOT IN (?2, ?3)
                     GROUP BY sender ORDER BY count(DISTINCT chat_id) DESC, count(*) DESC LIMIT 6",
                )?;
                ask = query.query_map([&app, ME, SOMEONE], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            }
            if is_unknown || !account.now.is_empty() || !account.told.is_empty() {
                shown.push(Shown { app, names: account.now, told: account.told, ask });
            }
        }
        Ok(shown)
    }
}

/// Two people with the same name get something behind it that tells them apart. Only an app's own id says for sure
/// that it is the same person.
pub fn tell_apart(chats: &mut [Recent]) {
    let mut who: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    for (i, chat) in chats.iter().enumerate() {
        for line in chat.lines.iter().filter(|l| l.who != "You" && l.who != SOMEONE) {
            let found = who.entry(line.who.clone()).or_default();
            if !found.contains(&(i, line.person.clone())) {
                found.push((i, line.person.clone()));
            }
        }
    }
    for (name, places) in who {
        let (first, id) = &places[0];
        let is_same = |(i, person): &(usize, String)| {
            chats[*i].network == chats[*first].network && person == id && !id.is_empty()
                || chats[*i].title == chats[*first].title && chats[*i].network == chats[*first].network && person == id
        };
        if places.iter().all(is_same) {
            continue;
        }
        for (i, person) in &places {
            let shares_chat = places.iter().any(|(other, id)| other == i && id != person);
            let chat = &mut chats[*i];
            let title = match chat.direct {
                // A chat with that person says it already
                true => continue,
                false if shares_chat && person.len() > 4 => format!("{name} (…{})", &person[person.len() - 4..]),
                false => format!("{name} ({})", chat.title),
            };
            let lines = chat.lines.iter_mut().filter(|l| l.who == name && l.person == *person);
            lines.for_each(|l| l.who.clone_from(&title));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::Key;
    use crate::messages::{Message, Said, Talk};
    use std::path::Path;

    #[test]
    fn the_user_is_known_by_the_account() {
        let db = Db::open(Path::new(":memory:"), &Key::for_tests()).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        db.saw_user("Discord", &["moonlight".into(), "arvindb".into()]).unwrap();
        db.saw_user("Discord", &["sunlight".into(), "arvindb".into()]).unwrap();
        let account = db.account("Discord").unwrap();
        assert_eq!(account.before, ["moonlight"]);
        assert_eq!(account.with_you("@sunlight look, @arvindb2 too, @moonlight"), "@you look, @arvindb2 too, @you");

        let group = Talk { title: "Falcon".into(), app: "Discord".into(), ..Default::default() };
        let said = |sender: &str, text: &str, id: &str| Message {
            id: id.into(),
            time: now,
            sender: sender.into(),
            text: text.into(),
            ..Default::default()
        };
        db.keep(&group, &[said("Captain", "hi", "1"), said("Tara", "hello", "2")]).unwrap();
        db.set_names("Discord", &[" Captain ".into()]).unwrap();
        db.keep(&group, &[said("Captain", "again", "3")]).unwrap();
        let recent = db.recent_chats(None, 1).unwrap();
        assert_eq!(recent[0].lines.iter().map(|l| l.who.as_str()).collect::<Vec<_>>(), ["You", "Tara", "You"]);
        // The same name in another app is someone else
        let other = Talk { app: "Slack".into(), ..group };
        db.keep(&other, &[said("Captain", "hey", "1")]).unwrap();
        assert_eq!(db.recent_chats(Some("Slack"), 1).unwrap()[0].lines[0].who, "Captain");
        assert_eq!(db.accounts().unwrap().iter().find(|a| a.app == "Slack").unwrap().ask, ["Captain"]);
    }

    #[test]
    fn the_same_name_is_not_the_same_person() {
        let line = |who: &str, person: &str| Said { who: who.into(), person: person.into(), ..Default::default() };
        let chat = |title: &str, direct, lines| Recent {
            title: title.into(),
            network: "WhatsApp".into(),
            direct,
            lines,
            ..Default::default()
        };
        let mut chats = [
            chat("Mun group", false, vec![line("Rahul", "911111"), line("Tara", "912222"), line("Dev", "")]),
            chat("Cricket", false, vec![line("Rahul", "913333"), line("Tara", "912222"), line("Rahul", "914444")]),
            chat("Dev", true, vec![line("Dev", "")]),
        ];
        tell_apart(&mut chats);
        let names: Vec<Vec<&str>> = chats.iter().map(|c| c.lines.iter().map(|l| l.who.as_str()).collect()).collect();
        assert_eq!(names[0], ["Rahul (Mun group)", "Tara", "Dev (Mun group)"]);
        assert_eq!(names[1], ["Rahul (…3333)", "Tara", "Rahul (…4444)"]);
        assert_eq!(names[2], ["Dev"]);
    }
}
