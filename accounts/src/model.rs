use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const URL: &str = "https://deadlock.crygup.com/account/";
pub const LIMIT: usize = 1024 * 1024;
pub fn key(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn name(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
}
fn id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum Site {
    Crygup,
    Deadlocker,
    DeadlockMods,
    GameBanana,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    #[serde(default)]
    pub safe_for_browse: bool,
    pub site: Site,
    pub id: String,
    pub gamebanana: Option<u64>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
}
impl Link {
    fn valid(&self) -> bool {
        id(&self.id)
            && name(&self.name)
            && self.author.as_deref().is_none_or(name)
            && (self.site != Site::GameBanana || self.id.parse::<u64>().is_ok())
    }
}
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub hidden: BTreeMap<String, Link>,
    pub authors: BTreeMap<String, (Site, String)>,
}
pub fn mod_key(site: Site, id: &str, gb: Option<u64>) -> String {
    if let Some(gb) = gb {
        format!("GameBanana:{gb}")
    } else {
        format!("{site:?}:{id}")
    }
}
pub fn author_key(site: Site, author: &str) -> String {
    format!("{site:?}:{}", author.trim().to_lowercase())
}
impl Rules {
    pub fn empty(&self) -> bool {
        self.hidden.is_empty() && self.authors.is_empty()
    }
    fn valid(&self) -> bool {
        self.hidden.len() <= 5000
            && self.authors.len() <= 5000
            && self
                .hidden
                .iter()
                .all(|(k, m)| m.valid() && *k == mod_key(m.site, &m.id, m.gamebanana))
            && self
                .authors
                .iter()
                .all(|(k, (site, a))| name(a) && *k == author_key(*site, a))
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub link: Link,
    pub package: String,
    pub enabled: bool,
    pub choices: BTreeMap<String, usize>,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autoexec: Option<Autoexec>,
    pub name: String,
    pub mods: Vec<Item>,
    pub preset: String,
    pub skipped: BTreeSet<String>,
    pub particles: bool,
}
#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Autoexec {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub vanilla: bool,
    pub commands: String,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    #[serde(default, skip_serializing_if = "Rules::empty")]
    pub rules: Rules,
    pub version: u8,
    pub profiles: Vec<Profile>,
    pub active: usize,
    pub bookmarks: Vec<Link>,
    pub theme: String,
    pub hide_nsfw: bool,
    pub hide_crygup: bool,
    pub installed_grid: bool,
    pub online_grid: bool,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Save {
    pub revision: i64,
    pub data: Option<Snapshot>,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct Account {
    pub steam: String,
    pub saved: i64,
    pub backup: Save,
}
impl Snapshot {
    pub fn valid(&self) -> bool {
        matches!(self.version, 1 | 2)
            && self.rules.valid()
            && ["System", "Dark", "Light"].contains(&self.theme.as_str())
            && self.profiles.len() <= 100
            && self.active < self.profiles.len()
            && self.bookmarks.len() <= 5000
            && self.bookmarks.iter().all(Link::valid)
            && self.profiles.iter().all(|p| {
                name(&p.name)
                    && match &p.autoexec {
                        None => self.version == 1,
                        Some(a) => {
                            self.version == 2
                                && a.commands.chars().count() <= 16384
                                && !a
                                    .commands
                                    .chars()
                                    .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                        }
                    }
                    && name(&p.preset)
                    && p.skipped.len() <= 128
                    && p.skipped.iter().all(|k| id(k))
                    && p.mods.len() <= 1000
                    && p.mods.iter().all(|m| {
                        m.link.valid()
                            && name(&m.package)
                            && !m.package.contains([':', '\\'])
                            && m.package.to_ascii_lowercase().ends_with(".vpk")
                            && m.package.split('/').all(|v| !matches!(v, "" | "." | ".."))
                            && m.choices.len() <= 256
                            && m.choices.keys().all(|k| name(k))
                    })
            })
    }
}
