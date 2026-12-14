#[path = "chat_permissions.rs"]
mod chat_permissions;

use crate::{
    deadlock::{self, Mod},
    vpk::{self, Result},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

const PREFIX: &str = "DEADLOCK_LOCAL_CONFIG ";
pub const GAME_LOG: &str = "modded-console.log";
const STATE_FILE: &str = "mod-settings.json";
const CHAT_WORDS_FILE: &str = "chat-filter-words.txt";
pub const MAX_CHAT_WORDS_CHARS: usize = 4096;

pub fn chat_filter_words(root: &Path) -> Result<String> {
    match fs::read_to_string(root.join(CHAT_WORDS_FILE)) {
        Ok(words) if words.chars().count() <= MAX_CHAT_WORDS_CHARS => Ok(words),
        Ok(_) => Err("The chat word list is longer than 4,096 characters.".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.into()),
    }
}

pub fn save_chat_filter_words(root: &Path, words: &str) -> Result<()> {
    if words.chars().count() > MAX_CHAT_WORDS_CHARS {
        return Err("The chat word list is longer than 4,096 characters.".into());
    }
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(words.as_bytes())?;
    file.flush()?;
    file.persist(root.join(CHAT_WORDS_FILE))?;
    Ok(())
}
const FRIEND_FAVORITES: &str = "deadlock_friend_favorites";
const BUILD_RULE_PREFIX: &str = "DEADLOCK_BUILD_RULE ";

#[derive(Default, Deserialize, Serialize)]
struct BuildRules {
    builds: BTreeMap<i32, HiddenBuild>,
    players: BTreeSet<u32>,
}

#[derive(Deserialize, Serialize)]
struct HiddenBuild {
    hero: String,
    name: String,
    author: u32,
    favorite: bool,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum BuildRule {
    Build { id: i32, value: Option<HiddenBuild> },
    Player { id: u32, hidden: bool },
}

#[derive(Deserialize)]
struct BuildRuleChange {
    revision: u64,
    #[serde(flatten)]
    rule: BuildRule,
}

impl BuildRules {
    fn apply(&mut self, rule: BuildRule) {
        match rule {
            BuildRule::Build {
                id,
                value: Some(build),
            } if build.hero.len() <= 256 && build.name.len() <= 512 => {
                self.builds.insert(id, build);
            }
            BuildRule::Build { id, value: None } => {
                self.builds.remove(&id);
            }
            BuildRule::Player { id, hidden: true } if id != 0 => {
                self.players.insert(id);
            }
            BuildRule::Player { id, hidden: false } => {
                self.players.remove(&id);
            }
            _ => {}
        }
    }
}

pub type Choices = BTreeMap<String, usize>;

#[derive(Deserialize, Serialize)]
pub struct Manifest {
    #[serde(skip)]
    pub mod_index: usize,
    #[serde(skip)]
    pub scope: String,
    #[serde(default)]
    pub quick_chat: bool,
    pub id: String,
    pub name: String,
    pub fields: Vec<Field>,
}

impl Manifest {
    pub fn supports_quick_chat(&self) -> bool {
        self.id == "crygup_chat_tools" && self.quick_chat
    }

    // The history count shares the toggle's row and has no separate in-game button.
    pub fn editor_fields(&self) -> (&[Field], Option<&Field>) {
        if self.id == "crygup_chat_tools"
            && let Some((count, rows)) = self.fields.split_last()
            && count.key == "history_count"
        {
            return (rows, Some(count));
        }
        (&self.fields, None)
    }

    pub fn key(&self) -> &str {
        &self.scope
    }

    fn path(&self, root: &Path) -> PathBuf {
        root.join(&self.scope).join("profile-settings.json")
    }
}

#[derive(Deserialize, Serialize)]
pub struct Field {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(skip)]
    pub control: Option<crate::community::Control>,
    #[serde(flatten)]
    pub spec: BTreeMap<String, serde_json::Value>,
}

impl Field {
    pub fn checkbox_group(&self) -> Option<&str> {
        if self.control.is_some() || self.choices != ["Off", "On"] {
            return None;
        }
        self.spec.get("group")?.as_str().map(str::trim).filter(|s| !s.is_empty())
    }

    pub fn option_label(&self) -> &str {
        self.spec.get("option").and_then(|v| v.as_str()).map(str::trim)
            .filter(|s| !s.is_empty()).unwrap_or(&self.label)
    }

    pub fn disabled_reason<'a>(&'a self, item: &Manifest, state: &Store) -> Option<&'a str> {
        if let Some(reason) = self.spec.get("disabled_reason").and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        {
            return Some(reason);
        }
        let dependency = self.spec.get("requires")?.as_str()?;
        let enabled = item.fields.iter().find(|f| f.key == dependency)
            .is_some_and(|f| state.choice(item.key(), f) == 1);
        (!enabled).then(|| self.spec.get("requires_reason").and_then(|v| v.as_str())
            .unwrap_or("Enable the required setting first."))
    }

    pub fn matches_filter(&self, filter: &str) -> bool {
        if filter.is_empty() || self.label.to_lowercase().contains(filter) {
            return true;
        }
        self.checkbox_group().is_some_and(|group| {
            let text = format!("{group} {} {}", self.option_label(), self.label).to_lowercase();
            filter.split_whitespace().all(|word| text.contains(word))
        })
    }

    pub fn count(&self) -> usize {
        self.control
            .as_ref()
            .map_or(self.choices.len(), |c| c.steps + 2)
    }

    fn saved_choice(&self, index: usize) -> Option<usize> {
        if index < self.count() {
            return Some(index);
        }
        self.spec.get("legacy_choices")?.get(index.to_string())?.as_u64()
            .and_then(|value| usize::try_from(value).ok())
            .filter(|&value| value < self.count())
    }

    fn initial(&self) -> usize {
        self.spec
            .get("default_index")
            .and_then(|d| d.as_u64())
            .map(|n| n as usize)
            .filter(|&n| n < self.count())
            .unwrap_or(0)
    }

    fn expand(&mut self, budget: &mut usize) -> Result<()> {
        if !self.choices.is_empty() {
            return Ok(());
        }
        let number = |k: &str| self.spec.get(k).and_then(|d| d.as_f64());
        let initial = match self.spec.get("type").and_then(|t| t.as_str()) {
            Some("slider") => {
                let min = number("min").ok_or("Missing slider minimum.")?;
                let max = number("max").ok_or("Missing slider maximum.")?;
                let step = number("step").unwrap_or(1.);
                let steps = (max - min) / step;
                if step < 1e-6
                    || min.abs().max(max.abs()) > 1e9
                    || !(0.999999..=4096.000001).contains(&steps)
                    || (steps - steps.round()).abs() > 1e-6
                    || steps.round() as usize >= *budget
                {
                    return Err("Invalid or excessive slider range.".into());
                }
                let n = steps.round() as usize;
                *budget -= n + 1;
                let initial =
                    (((number("default").unwrap_or(min) - min) / step).round() as usize).min(n);
                self.choices = (0..=n)
                    .map(|i| crate::community::decimal(min + i as f64 * step))
                    .collect();
                initial
            }
            Some("toggle") => {
                self.choices = vec!["Off".into(), "On".into()];
                usize::from(self.spec.get("default").is_some_and(|d| d == true))
            }
            _ => return Ok(()),
        };
        self.spec.insert("default_index".into(), initial.into());
        Ok(())
    }
}

#[derive(Default, Deserialize, Serialize)]
pub struct Store {
    revision: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quick_chat: Vec<crate::quick_chat::Phrase>,
    #[serde(default)]
    build_rules: BuildRules,
    #[serde(default)]
    build_session: Option<u64>,
    #[serde(default)]
    launch_scopes: BTreeMap<String, String>,
    values: BTreeMap<String, Choices>,
    #[serde(default)]
    files: BTreeMap<String, ConfigFile>,
}

#[derive(Deserialize, Serialize, PartialEq)]
struct ConfigFile {
    modified: SystemTime,
    values: Choices,
}

#[derive(Deserialize)]
struct GameChange {
    revision: u64,
    id: String,
    values: Choices,
}

pub fn manifests(root: &Path, mods: &[Mod]) -> Result<Vec<Manifest>> {
    let mut result = Vec::new();
    let mut ids = BTreeSet::new();
    for (mod_index, item) in mods.iter().enumerate() {
        if let Some(mut manifest) = manifest(root, item)? {
            manifest.mod_index = mod_index;
            if !ids.insert(manifest.id.clone()) {
                return Err(format!("Two mods use the same settings ID. {}", manifest.id).into());
            }
            result.push(manifest);
        }
    }
    Ok(result)
}

pub fn manifest(root: &Path, item: &Mod) -> Result<Option<Manifest>> {
    if !item.available() { return Ok(None); }
    let index = deadlock::mod_folder(root, item)?.join("pak_dir.vpk");
    let (data, community) = vpk::config_sources(&index)?;
    let Some(data) = data else {
        if community {
            return crate::community::manifest(&index, item);
        }
        return Ok(None);
    };
    let mut manifest: Manifest = serde_json::from_slice(&data)
        .map_err(|error| format!("{} has invalid settings. {error}", item.name))?;
    if manifest.id == "crygup_stat_tracker" { return Ok(None); }
    let mut budget = 16384;
    if manifest.id == "crygup_chat_tools" {
        manifest.fields.retain(|f| f.key != "mute_enemy_pings");
        // Older clients ignore this nested control. Use the normal choice
        // storage so the count follows the profile through export and sync.
        if let Some(spec) = manifest.fields.iter_mut().find(|f| f.key == "history")
            .and_then(|f| f.spec.remove("message_count"))
        {
            let count: Field = serde_json::from_value(spec)?;
            if count.key != "history_count" || count.spec.get("requires").and_then(|v| v.as_str()) != Some("history") {
                return Err("Invalid chat history count setting.".into());
            }
            manifest.fields.push(count);
        }
    }
    for f in &mut manifest.fields {
        f.expand(&mut budget)?;
    }
    let mut keys = BTreeSet::new();
    if manifest.id.trim().is_empty()
        || manifest.name.trim().is_empty()
        || manifest.fields.is_empty()
        || manifest.fields.iter().any(|field| {
            field.key.trim().is_empty()
                || field.label.trim().is_empty()
                || field.choices.is_empty()
                || !keys.insert(&field.key)
        })
    {
        return Err(format!("{} has an invalid settings manifest.", item.name).into());
    }
    manifest.scope = item.folder.clone();
    Ok(Some(manifest))
}

impl Store {
    pub fn load(root: &Path) -> Result<Self> {
        let mut state: Self = match File::open(root.join(STATE_FILE)) {
            Ok(file) => serde_json::from_reader(file)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(error.into()),
        };
        let log = match File::open(root.join(GAME_LOG)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(state),
            Err(error) => return Err(error.into()),
        };
        for line in BufReader::new(log).split(b'\n') {
            let line = line?;
            let Ok(text) = std::str::from_utf8(&line) else {
                continue;
            };
            let Some(message) = crate::presence::panorama_message(text) else {
                continue;
            };
            if let Some(json) = message.strip_prefix("LACRIMA_QUICK_CHAT ")
                && state.launch_scopes.contains_key("crygup_chat_tools")
            {
                crate::quick_chat::apply(&mut state.quick_chat, state.revision, json);
            } else if let Some(change) = message.strip_prefix(BUILD_RULE_PREFIX)
                && let Ok(change) = serde_json::from_str::<BuildRuleChange>(change)
                && Some(change.revision) == state.build_session
            {
                state.build_rules.apply(change.rule);
            } else if let Some(change) = message.strip_prefix(PREFIX)
                && let Ok(change) = serde_json::from_str::<GameChange>(change)
                && change.id != "crygup_stat_tracker"
                && change.revision == state.revision
            {
                let key = state
                    .launch_scopes
                    .get(&change.id)
                    .cloned()
                    .unwrap_or(change.id);
                state.values.insert(key, change.values);
            }
        }
        Ok(state)
    }

    pub fn save(&mut self, root: &Path) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(root)?;
        self.revision += 1;
        serde_json::to_writer_pretty(&mut file, self)?;
        file.flush()?;
        file.persist(root.join(STATE_FILE))?;
        Ok(())
    }

    pub fn choice(&self, id: &str, field: &Field) -> usize {
        self.values
            .get(id)
            .and_then(|items| items.get(&field.key))
            .copied()
            .and_then(|index| field.saved_choice(index))
            .unwrap_or_else(|| field.initial())
    }

    pub fn for_mod(root: &Path, item: &Manifest) -> Result<Self> {
        let mut state = Self::load(root)?;
        state.apply_file(root, item)?;
        Ok(state)
    }

    fn apply_file(&mut self, root: &Path, item: &Manifest) -> Result<()> {
        let path = item.path(root);
        // Seed an older install from its shared settings, including pending game edits.
        // Writes and future game sessions always use this install's own folder.
        if !path.try_exists()? && !self.values.contains_key(item.key())
            && !item.id.starts_with("community:")
        {
            self.load_file(&config_path(root, &item.id), &item.id, &item.name)?;
            if let Some(values) = self.values.get(&item.id).cloned() {
                self.values.insert(item.key().to_owned(), values);
            }
            return Ok(());
        }
        self.load_file(&path, item.key(), &item.name)
    }

    fn load_file(&mut self, path: &Path, key: &str, name: &str) -> Result<()> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.files.remove(key);
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        let config = ConfigFile {
            modified: file.metadata()?.modified()?,
            values: serde_json::from_reader(file)
                .map_err(|error| format!("Could not read {name} config. {error}"))?,
        };
        // A file edited since launch takes precedence over changes from that game session.
        if self.files.get(key) != Some(&config) {
            self.values.insert(key.to_owned(), config.values.clone());
        }
        self.files.insert(key.to_owned(), config);
        Ok(())
    }

    pub fn set_choice(root: &Path, item: &Manifest, field: &Field, value: usize) -> Result<Self> {
        let mut state = Self::for_mod(root, item)?;
        if value >= field.count() {
            return Err("Invalid setting value.".into());
        }
        if field.control.is_some()
            && value != 0
            && state.choice(item.key(), field) == 0
            && item
                .fields
                .iter()
                .filter(|f| state.choice(item.key(), f) != 0)
                .count()
                >= 256
        {
            return Err(
                "A profile can sync up to 256 overrides per mod. Reset one to add another.".into(),
            );
        }
        state
            .values
            .entry(item.key().to_owned())
            .or_default()
            .insert(field.key.clone(), value);
        state.write_config(root, item, true)?;
        Ok(state)
    }

    pub fn open_config_path(root: &Path, item: &Manifest) -> Result<PathBuf> {
        match Self::for_mod(root, item) {
            Ok(state) => state.write_config(root, item, false),
            Err(error) => {
                let path = item.path(root);
                if path.is_file() { Ok(path) } else { Err(error) }
            }
        }
    }

    fn write_config(&self, root: &Path, item: &Manifest, force: bool) -> Result<PathBuf> {
        let path = item.path(root);
        let mut values = self.values.get(item.key()).cloned().unwrap_or_default();
        for field in &item.fields {
            values.insert(field.key.clone(), self.choice(item.key(), field));
        }
        if force
            || !self
                .files
                .get(item.key())
                .is_some_and(|file| file.values == values)
        {
            let folder = path.parent().unwrap();
            fs::create_dir_all(folder)?;
            let mut file = tempfile::NamedTempFile::new_in(folder)?;
            serde_json::to_writer_pretty(&mut file, &values)?;
            writeln!(file)?;
            file.persist(&path)?;
            crate::account::changed();
        }
        Ok(path)
    }
}

fn config_path(root: &Path, id: &str) -> PathBuf {
    let mut folder = root.join("config");
    // Encode the ID so its bytes stay distinct on case-insensitive file systems.
    for chunk in id.as_bytes().chunks(100) {
        folder.push(
            chunk
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
        );
    }
    folder.join("settings.json")
}

/// Returns whether the enabled Chat Tools mod requests silent chat notifications.
pub struct StagedChat {
    pub muted: bool,
    pub quick_chat: bool,
}

pub fn stage(root: &Path, addons: &Path, enabled: &[Mod], tracker: Option<&str>, autoexec: &crate::deadlock::Autoexec) -> Result<StagedChat> {
    let manifests = manifests(root, enabled)?;
    let mut state = Store::load(root)?;
    for item in &manifests {
        state.apply_file(root, item)?;
    }
    let mut chat_words = String::new();
    if let Some(item) = manifests.iter().find(|item| item.id == "crygup_chat_tools") {
        if item.fields.iter().any(|field| field.key == "censor_mode") {
            chat_words = chat_filter_words(root)?;
        }
        // Current packages use each player's mute button. Older packages still need
        // the launch-time voice permission. Pings use native launch permissions.
        chat_permissions::stage(addons, |key| {
            item.fields.iter().any(|field| {
                field.key == key
                    && field.spec.get("player_mute").and_then(|v| v.as_bool()) != Some(true)
                    && state.choice(item.key(), field) == 1
            })
        })?;
    }
    state.launch_scopes = manifests
        .iter()
        .map(|m| (m.id.clone(), m.scope.clone()))
        .collect();
    state.build_session = Some(state.revision + 1);
    state.save(root)?;
    for item in &manifests {
        if item
            .fields
            .iter()
            .any(|f| f.control.is_some() && state.choice(item.key(), f) != 0)
        {
            crate::community::stage(addons, item, &state)?;
        }
    }
    let launch_mods = manifests.iter().filter(|m| !m.fields.is_empty() && m.fields[0].control.is_none()).map(|item| {
        let values = item.fields.iter().map(|field| (&field.key, state.choice(item.key(), field)))
            .collect::<BTreeMap<_, _>>();
        serde_json::json!({ "id": item.id, "name": item.name, "fields": item.editor_fields().0, "values": values })
    }).collect::<Vec<_>>();
    let friend_favorites = state
        .values
        .get(FRIEND_FAVORITES)
        .into_iter()
        .flat_map(|values| values.iter())
        .filter(|(id, value)| **value == 1 && id.parse::<u32>().is_ok_and(|id| id != 0))
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    let quick_chat = manifests.iter().any(Manifest::supports_quick_chat);
    let script = format!(
        "var DeadlockLocalConfig = {};\n{}\n{}",
        serde_json::json!({
            "revision": state.revision, "mods": launch_mods, "friendFavorites": friend_favorites,
            "tracker": tracker, "buildTools": state.build_rules, "chatFilterWords": chat_words,
            "quickChat": quick_chat.then_some(&state.quick_chat),
            "quickChatBindings": quick_chat.then(|| crate::quick_chat::bindings(autoexec)).flatten()
        }),
        include_str!("../game-mod/session.js"),
        if tracker.is_some() { include_str!("../game-mod/tracking_friends.js") } else { "" }
    );

    let mut resource = include_bytes!("../assets/panorama-config-template.bin").to_vec();
    let count = u32::from_le_bytes(resource[12..16].try_into()?) as usize;
    let data_header = 16 + (count - 1) * 12;
    if &resource[data_header..data_header + 4] != b"DATA" {
        return Err("The bundled mod config template is invalid.".into());
    }
    resource[data_header + 8..data_header + 12]
        .copy_from_slice(&(script.len() as u32).to_le_bytes());
    resource.extend(script.as_bytes());
    let length = resource.len() as u32;
    resource[..4].copy_from_slice(&length.to_le_bytes());

    let key = b"vts_c\0panorama/scripts\0deadlock_local_config\0";
    let package = vpk::single_resource(key, &resource);
    fs::write(addons.join("pak02_dir.vpk"), package)?;
    let muted = manifests.iter().any(|item| {
        item.id == "crygup_chat_tools"
            && item.fields.iter().any(|field| {
                field.key == "mute_sound" && state.choice(item.key(), field) == 1
            })
    });
    Ok(StagedChat { muted, quick_chat })
}

pub fn export_choices(root: &Path, item: &Mod) -> Result<Option<Choices>> {
    let Some(m) = manifest(root, item)? else {
        return Ok(None);
    };
    let state = Store::for_mod(root, &m)?;
    Ok(Some(
        m.fields
            .iter()
            .filter(|f| f.control.is_none() || state.choice(m.key(), f) != 0)
            .map(|f| (f.key.clone(), state.choice(m.key(), f)))
            .collect(),
    ))
}

pub fn import_choices(root: &Path, item: &Mod, choices: &Choices) -> Result<()> {
    let Some(m) = manifest(root, item)? else {
        return Ok(());
    };
    let values: Choices = m
        .fields
        .iter()
        .filter_map(|f| {
            choices
                .get(&f.key)
                .and_then(|&i| f.saved_choice(i))
                .map(|i| (f.key.clone(), i))
        })
        .collect();
    let path = deadlock::mod_folder(root, item)?.join("profile-settings.json");
    serde_json::to_writer_pretty(File::create_new(path)?, &values)?;
    Ok(())
}
