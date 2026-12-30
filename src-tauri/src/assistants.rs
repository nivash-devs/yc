//! Writes Entopia for Chrome into the settings of the AIs the user has, so nobody has to do that by hand. Everything
//! else in those files stays as it is, and there is a copy from before.
use crate::tools;
use anyhow::{Context, Result, bail};
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::json;
use serde_json::value::RawValue;
use std::path::{Path, PathBuf};
use toml_edit::{Array, DocumentMut, Item, Table, value};

const NAME: &str = "entopia";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Assistant {
    Claude,
    ChatGpt,
    Gemini,
    Grok,
}

pub const ALL: [Assistant; 4] = [Assistant::Claude, Assistant::ChatGpt, Assistant::Gemini, Assistant::Grok];

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub id: Assistant,
    /// If it is on this computer
    pub is_here: bool,
    pub is_on: bool,
}

/// The folders where programs keep their settings.
#[derive(Clone, Debug)]
pub struct Home {
    pub user: PathBuf,
    /// AppData\Roaming, or Application Support on a Mac
    pub roaming: PathBuf,
    pub local: PathBuf,
}

/// How the others start this program.
pub struct Start {
    pub command: String,
    pub args: Vec<String>,
}

impl Start {
    pub fn new(data: &Path) -> Result<Self> {
        let command = if crate::store::is_store() {
            // Nobody may start a program in the folder of the Store, only by this name
            let local = std::env::var_os("LOCALAPPDATA").context("no folder for it")?;
            Path::new(&local).join("Microsoft/WindowsApps/entopia.exe")
        } else {
            std::env::current_exe()?
        };
        let text = |path: &Path| path.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        Ok(Self { command: text(&command), args: vec![tools::FLAG.into(), text(data)] })
    }

    /// What the user can paste into any other AI.
    pub fn to_copy(&self) -> String {
        let all = json!({ "mcpServers": { NAME: { "command": self.command, "args": self.args } } });
        serde_json::to_string_pretty(&all).unwrap_or_default()
    }
}

/// The settings of one AI, and if they are TOML or JSON.
fn files(assistant: Assistant, home: &Home) -> Vec<PathBuf> {
    match assistant {
        Assistant::Claude => {
            let mut all = vec![home.roaming.join("Claude")];
            // The one from the Microsoft Store keeps its settings in its own folder
            let packages = std::fs::read_dir(home.local.join("Packages")).into_iter().flatten().flatten();
            let own = packages.filter(|p| p.file_name().to_string_lossy().starts_with("Claude_"));
            all.extend(own.map(|p| p.path().join("LocalCache").join("Roaming").join("Claude")));
            all.into_iter().filter(|p| p.is_dir()).map(|p| p.join("claude_desktop_config.json")).collect()
        }
        Assistant::ChatGpt => folder(home, ".codex", "config.toml"),
        Assistant::Gemini => folder(home, ".gemini", "settings.json"),
        Assistant::Grok => folder(home, ".grok", "config.toml"),
    }
}

fn folder(home: &Home, name: &str, file: &str) -> Vec<PathBuf> {
    let folder = home.user.join(name);
    if folder.is_dir() { vec![folder.join(file)] } else { Vec::new() }
}

pub fn view(home: &Home) -> Vec<View> {
    let one = |id| {
        let files = files(id, home);
        View { id, is_here: !files.is_empty(), is_on: files.iter().any(|f| is_in(f)) }
    };
    ALL.into_iter().map(one).collect()
}

fn is_toml(file: &Path) -> bool {
    file.extension().is_some_and(|e| e == "toml")
}

fn read(file: &Path) -> Result<String> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(text.trim_start_matches('\u{feff}').to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.into()),
    }
}

fn is_in(file: &Path) -> bool {
    let Ok(text) = read(file) else { return false };
    if is_toml(file) {
        return text.parse::<DocumentMut>().is_ok_and(|d| d.get("mcp_servers").and_then(|s| s.get(NAME)).is_some());
    }
    let servers = serde_json::from_str::<Ordered>(&text).ok().and_then(|all| all.inside("mcpServers"));
    servers.is_some_and(|s| s.0.iter().any(|(name, _)| name == NAME))
}

pub fn connect(assistant: Assistant, home: &Home, start: &Start) -> Result<()> {
    change(assistant, home, Some(start))
}

pub fn disconnect(assistant: Assistant, home: &Home) -> Result<()> {
    change(assistant, home, None)
}

fn change(assistant: Assistant, home: &Home, start: Option<&Start>) -> Result<()> {
    let files = files(assistant, home);
    if files.is_empty() {
        bail!("I can't find that one on this computer. Open it once, then try again");
    }
    // All of them are worked out before the first one is written
    let mut ready = Vec::new();
    for file in files {
        let old = read(&file)?;
        if start.is_none() && !is_in(&file) {
            continue;
        }
        let new = if is_toml(&file) { in_toml(&old, start) } else { in_json(&old, start) };
        ready.push((file, old, new.context("I can't read its settings, so I left them alone. Use Copy the setup")?));
    }
    ready.into_iter().try_for_each(|(file, old, new)| write(&file, &old, &new))
}

/// Never leaves half a file behind.
fn write(file: &Path, old: &str, new: &str) -> Result<()> {
    // It can be a link into a folder with all settings. The link has to stay one
    let file = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let named = |end: &str| file.with_file_name(format!("{}{end}", file.file_name().unwrap_or_default().to_string_lossy()));
    let copy = named(".before-entopia");
    if !old.is_empty() && !copy.exists() {
        std::fs::copy(&file, copy)?;
    }
    let fresh = named(".entopia-new");
    std::fs::write(&fresh, new)?;
    if let Ok(about) = std::fs::metadata(&file) {
        std::fs::set_permissions(&fresh, about.permissions())?;
    }
    // The other program can have written to it in the meantime
    if read(&file)? != old {
        let _ = std::fs::remove_file(&fresh);
        bail!("Its settings changed just now. Try again");
    }
    Ok(std::fs::rename(fresh, file)?)
}

fn in_toml(old: &str, start: Option<&Start>) -> Result<String> {
    let mut all: DocumentMut = old.parse()?;
    if let Some(start) = start {
        let servers = all.entry("mcp_servers").or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            Item::Table(table)
        });
        let mut own = Table::new();
        own.insert("command", value(&start.command));
        own.insert("args", value(start.args.iter().collect::<Array>()));
        servers.as_table_like_mut().context("not a table")?.insert(NAME, Item::Table(own));
    } else if let Some(servers) = all.get_mut("mcp_servers").and_then(|s| s.as_table_like_mut()) {
        servers.remove(NAME);
        let is_empty = servers.is_empty();
        if is_empty {
            all.remove("mcp_servers");
        }
    }
    Ok(all.to_string())
}

fn in_json(old: &str, start: Option<&Start>) -> Result<String> {
    let old = if old.trim().is_empty() { "{}" } else { old };
    let mut all: Ordered = serde_json::from_str(old)?;
    let mut servers = match all.0.iter().any(|(name, _)| name == "mcpServers") {
        true => all.inside("mcpServers").context("not a list of servers")?,
        false => Ordered(Vec::new()),
    };
    match start {
        Some(start) => servers.put(NAME, serde_json::to_string(&json!({ "command": start.command, "args": start.args }))?)?,
        None => servers.0.retain(|(name, _)| name != NAME),
    }
    all.put("mcpServers", servers.told("  ")?)?;
    Ok(all.told("")? + "\n")
}

/// JSON with everything in the order and the writing of the user.
struct Ordered(Vec<(String, Box<RawValue>)>);

impl Ordered {
    fn inside(&self, name: &str) -> Option<Ordered> {
        let (_, inner) = self.0.iter().find(|(n, _)| n == name)?;
        serde_json::from_str(inner.get()).ok()
    }

    fn put(&mut self, name: &str, text: String) -> Result<()> {
        let new = RawValue::from_string(text)?;
        match self.0.iter_mut().find(|(n, _)| n == name) {
            Some((_, old)) => *old = new,
            None => self.0.push((name.into(), new)),
        }
        Ok(())
    }

    fn told(&self, before: &str) -> Result<String> {
        if self.0.is_empty() {
            return Ok("{}".into());
        }
        let one = |(name, inner): &(String, Box<RawValue>)| Ok(format!("{before}  {}: {}", serde_json::to_string(name)?, inner.get()));
        let lines: Vec<String> = self.0.iter().map(one).collect::<Result<_>>()?;
        Ok(format!("{{\n{}\n{before}}}", lines.join(",\n")))
    }
}

impl<'de> Deserialize<'de> for Ordered {
    fn deserialize<D: Deserializer<'de>>(from: D) -> std::result::Result<Self, D::Error> {
        struct Each;
        impl<'de> Visitor<'de> for Each {
            type Value = Ordered;
            fn expecting(&self, to: &mut std::fmt::Formatter) -> std::fmt::Result {
                to.write_str("settings")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Ordered, A::Error> {
                let mut all = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    all.push(entry);
                }
                Ok(Ordered(all))
            }
        }
        from.deserialize_map(Each)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn start() -> Start {
        Start { command: r"C:\Apps\entopia.exe".into(), args: vec!["--tools".into(), r"C:\Data 1".into()] }
    }

    fn home() -> (tempfile::TempDir, Home) {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        let home = Home { user: at("user"), roaming: at("roaming"), local: at("local") };
        for folder in [".codex", ".gemini", ".grok"] {
            fs::create_dir_all(home.user.join(folder)).unwrap();
        }
        fs::create_dir_all(home.roaming.join("Claude")).unwrap();
        fs::create_dir_all(home.local.join("Packages/Claude_abc/LocalCache/Roaming/Claude")).unwrap();
        (dir, home)
    }

    #[test]
    fn all_four_can_be_connected_and_taken_away_again() {
        let (_dir, home) = home();
        let codex = home.user.join(".codex/config.toml");
        let gemini = home.user.join(".gemini/settings.json");
        let toml = "# mine\nmodel = \"big\" # yes\n\n[mcp_servers.other]\ncommand = \"x\"\n";
        let json = "{\n  \"zebra\": 1.50,\n  \"apple\": { \"b\": 1, \"a\": 2 },\n  \"mcpServers\": {\n    \"other\": { \"url\": \"u\" }\n  }\n}\n";
        fs::write(&codex, toml).unwrap();
        fs::write(&gemini, json).unwrap();
        for id in ALL {
            assert!(!view(&home).iter().any(|v| v.id == id && v.is_on));
            connect(id, &home, &start()).unwrap();
            // Twice does nothing worse
            connect(id, &home, &start()).unwrap();
            assert!(view(&home).iter().any(|v| v.id == id && v.is_on && v.is_here), "{id:?}");
        }
        let now = fs::read_to_string(&codex).unwrap();
        assert!(now.starts_with("# mine\nmodel = \"big\" # yes\n") && now.contains("[mcp_servers.other]"), "{now}");
        let read: DocumentMut = now.parse().unwrap();
        assert_eq!(read["mcp_servers"][NAME]["command"].as_str(), Some(r"C:\Apps\entopia.exe"));
        assert_eq!(read["mcp_servers"][NAME]["args"][1].as_str(), Some(r"C:\Data 1"));
        let now = fs::read_to_string(&gemini).unwrap();
        assert!(now.find("zebra").unwrap() < now.find("apple").unwrap() && now.contains("1.50"), "{now}");
        let read: serde_json::Value = serde_json::from_str(&now).unwrap();
        assert_eq!(read["mcpServers"][NAME]["args"][0], "--tools");
        assert_eq!(read["mcpServers"]["other"]["url"], "u");
        // Claude from its website and from the Store
        let store = home.local.join("Packages/Claude_abc/LocalCache/Roaming/Claude/claude_desktop_config.json");
        assert!(is_in(&store) && is_in(&home.roaming.join("Claude/claude_desktop_config.json")));
        for id in ALL {
            disconnect(id, &home).unwrap();
        }
        assert!(view(&home).iter().all(|v| !v.is_on));
        assert_eq!(fs::read_to_string(&codex).unwrap(), toml);
        assert_eq!(fs::read_to_string(&gemini).unwrap(), json);
        assert_eq!(fs::read_to_string(codex.with_file_name("config.toml.before-entopia")).unwrap(), toml);
    }

    #[test]
    fn settings_it_can_not_read_stay_as_they_are() {
        let (_dir, home) = home();
        let gemini = home.user.join(".gemini/settings.json");
        fs::write(&gemini, "{ // a note\n \"a\": 1 }").unwrap();
        assert!(connect(Assistant::Gemini, &home, &start()).is_err());
        assert_eq!(fs::read_to_string(&gemini).unwrap(), "{ // a note\n \"a\": 1 }");
        fs::remove_dir_all(home.user.join(".grok")).unwrap();
        assert!(connect(Assistant::Grok, &home, &start()).is_err());
        assert!(!home.user.join(".grok").exists());
    }

    #[test]
    fn it_can_be_copied_for_any_other() {
        let copied: serde_json::Value = serde_json::from_str(&start().to_copy()).unwrap();
        assert_eq!(copied["mcpServers"][NAME]["command"], r"C:\Apps\entopia.exe");
    }
}
