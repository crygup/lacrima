mod cache;
mod friends;
mod full_history;
pub(crate) use friends::launch_endpoint;
mod replay;
#[allow(dead_code)] // The server decoder also uses the full scoreboard and item fields.
mod wire;

use crate::{account, deadlock, invite_launch, vpk::Result};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const SWITCH: &str = "--track-matches";
const PERIOD: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
struct Preferences {
    enabled: bool,
    #[serde(default)]
    full_history: bool,
}

fn dir(root: &Path, id: u32) -> PathBuf {
    root.join("tracking").join(id.to_string())
}
fn read<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match File::open(path) {
        Ok(file) => Ok(serde_json::from_reader(file)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}
fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(&mut tmp, value)?;
    tmp.flush()?;
    tmp.persist(path)?;
    Ok(())
}
#[derive(Default)]
pub(crate) struct Panel {
    steam: Option<u32>,
    owner: Option<u32>,
    auth: Option<u32>,
    prefs: Preferences,
    next: Option<Instant>,
    message: String,
    failed: bool,
    collector: full_history::Controller,
    pub players: super::players::Panel,
}
impl Panel {
    pub fn update(&mut self, root: &Path, auth: Option<u32>, app_busy: bool, ctx: &egui::Context) {
        self.players.session(auth);
        let allowed = !app_busy && self.prefs.enabled && self.prefs.full_history && !self.failed
            && self.owner == auth && !self.players.blocked();
        self.collector.update(root, self.owner.filter(|_| allowed), ctx);
        if self.auth == auth && self.next.is_some_and(|t| Instant::now() < t) {
            return;
        }
        self.auth = auth;
        self.next = Some(Instant::now() + Duration::from_secs(10));
        ctx.request_repaint_after(Duration::from_secs(10));
        self.steam = invite_launch::active_steam_account();
        self.owner = self.steam.filter(|&id| Some(id) == auth);
        let Some(id) = self.steam else { return };
        let folder = dir(root, id);
        match read(&folder.join("preferences.json")) {
            Ok(prefs) => {
                self.prefs = prefs;
                self.failed = false;
            }
            Err(e) => {
                self.failed = true;
                self.message = e.to_string();
                return;
            }
        }
        if !self.prefs.enabled || self.owner.is_none() || self.players.blocked() {
            self.message.clear();
            return;
        }
        self.message = fs::read_to_string(folder.join("error.txt")).unwrap_or_default();
        if let Err(e) = start_helper(&folder, id) {
            self.message = e.to_string();
        }
    }
    pub fn stop_full_history(&mut self) { self.collector.stop(); }
    pub fn full_history_setting(&mut self, ui: &mut egui::Ui, root: &Path, auth: Option<u32>) {
        let enabled = self.steam.is_some() && self.prefs.full_history;
        let available = self.steam.is_some() && self.steam == auth && self.prefs.enabled && !self.failed && !self.players.blocked();
        let hint = "Allows Lacrima to save games we missed while the app is open";
        if ui.add_enabled_ui(available || enabled, |ui| crate::settings::switch(ui,
            "Track full game history while Lacrima is open", hint, enabled)).inner
            && let Some(id) = self.steam {
            let prefs = Preferences { full_history: !enabled, ..self.prefs };
            match save(&dir(root,id).join("preferences.json"), &prefs) {
                Ok(()) => { self.prefs = prefs; self.next = None; if enabled { self.collector.stop(); } },
                Err(e) => self.message = e.to_string(),
            }
        }
    }
    pub fn settings(&mut self, ui: &mut egui::Ui, root: &Path, auth: Option<u32>, filter: &mut crate::settings::SettingsFilter) {
        use crate::settings::switch;

        let signed = self.steam.is_some() && self.owner == self.steam && self.steam == auth;
        let detail = if self.steam.is_none() {
            "Open Steam and sign in."
        } else if !signed {
            "Connect the active Steam account under Account."
        } else if self.players.blocked() {
            "Tracking is paused after deletion."
        } else if self.message.is_empty() {
            "Save your public matches and available scoreboards for your Deadlock friends."
        } else {
            &self.message
        };
        let old = self.steam.map(|_| self.prefs).unwrap_or_default();
        let mut prefs = old;
        if filter.row(ui, "Stat Tracking", "Track my matches Steam public scoreboards friends") {
            ui.add_enabled_ui(
                !self.failed
                    && !self.players.blocked()
                    && self.steam.is_some()
                    && (signed || old.enabled),
                |ui| {
                    if switch(
                        ui,
                        "Track my matches",
                        detail,
                        old.enabled && !self.players.blocked(),
                    ) {
                        prefs.enabled = !old.enabled;
                    }
                },
            );
        }
        self.players.settings(ui, signed, filter);
        if signed && self.players.blocked() {
            prefs.enabled = false;
        }
        if let Some(id) = self.steam
            && old != prefs
        {
            match save(&dir(root, id).join("preferences.json"), &prefs) {
                Ok(()) => {
                    self.prefs = prefs;
                    self.next = None;
                    ui.ctx().request_repaint();
                }
                Err(e) => {
                    self.message = e.to_string();
                }
            }
        }
    }
}
pub(crate) fn stage_friends_layout(install: &Path, addons: &Path, index: usize) -> Result<()> {
    let mut compatible = false;
    crate::vpk::Archive::scan(
        &install.join("game/citadel/pak01_dir.vpk"),
        |folder, name, ext, data| {
            if (folder, name, ext)
                == (
                    &b"panorama/layout"[..],
                    &b"friends_list"[..],
                    &b"vxml_c"[..],
                )
            {
                compatible = data.crc == 0xcd799ac7;
            }
        },
    )?;
    if compatible {
        let layout = crate::vpk::single_resource(
            b"vxml_c\0panorama/layout\0friends_list\0",
            include_bytes!("../assets/tracking-friends.vxml_c"),
        );
        fs::write(addons.join(format!("pak{index:02}_dir.vpk")), layout)?;
    }
    Ok(())
}
fn lock(folder: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join("worker.lock"))
}
fn start_helper(folder: &Path, id: u32) -> Result<()> {
    let file = lock(folder)?;
    match file.try_lock() {
        Ok(()) => file.unlock()?,
        Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
        Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
    }
    Command::new(std::env::current_exe()?)
        .args([SWITCH, &id.to_string()])
        .spawn()?;
    Ok(())
}
pub fn run_if_requested() -> bool {
    if full_history::run_if_requested() { return true; }
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(SWITCH) {
        return false;
    }
    if let (Some(id), Ok(root)) = (
        args.next().and_then(|s| s.parse::<u32>().ok()),
        invite_launch::data_dir(),
    ) {
        let folder = dir(&root, id);
        if let Err(e) = worker(&root, &folder, id) {
            let _ = fs::write(folder.join("error.txt"), e.to_string());
        }
    }
    true
}
fn locator(path: &Path) -> Option<(u32, u32)> {
    let mut buf = [0u8; 1024];
    let n = File::open(path).ok()?.read(&mut buf).ok()?;
    let header = String::from_utf8_lossy(&buf[..n]);
    let (host, tail) = header.split_once(".valve.net\0/1422450/")?;
    let cluster = host.rsplit_once("replay")?.1.parse().ok()?;
    let salt = tail
        .split_once(".meta.bz2")?
        .0
        .split_once('_')?
        .1
        .parse()
        .ok()?;
    Some((cluster, salt))
}
fn worker(root: &Path, folder: &Path, owner: u32) -> Result<()> {
    let prefs_path = folder.join("preferences.json");
    if invite_launch::active_steam_account() != Some(owner)
        || !read::<Preferences>(&prefs_path)?.enabled
    {
        return Ok(());
    }
    let lock = lock(folder)?;
    if lock.try_lock().is_err() {
        return Ok(());
    }
    let steam = deadlock::steam_root().ok_or("Steam folder unavailable.")?;
    let library = deadlock::read_library(File::open(root.join("library.json"))?)?;
    let install = library
        .install
        .or_else(|| deadlock::detect(&steam))
        .ok_or("Deadlock folder unavailable.")?;
    let mut replays = vec![install.join("game/citadel/replays")];
    if let Ok(runtime) = deadlock::runtime_path(root, &install) {
        replays.push(runtime.join("game/citadel/replays"));
    }
    let receipts = folder.join("submitted.json");
    let mut sent: BTreeMap<u64, u8> = read(&receipts)?;
    let mut seen = HashMap::new();
    let (roster, bridge_notice) = match friends::Roster::listen(folder, owner) {
        Ok(roster) => (roster, String::new()),
        Err(_) => (
            friends::Roster::default(),
            "Friend tracking is unavailable for this session.".to_owned(),
        ),
    };
    let mut last_friends = std::collections::BTreeSet::new();
    let mut delay = PERIOD;
    loop {
        let prefs: Preferences = read(&prefs_path)?;
        if !prefs.enabled
            || invite_launch::active_steam_account() != Some(owner)
            || account::tracking_session().is_empty()
        {
            return Ok(());
        }
        let friends = roster.current();
        if friends != last_friends {
            if !friends.is_subset(&last_friends) {
                seen.clear();
            }
            last_friends = friends;
        }
        let rank = 2;
        let mut files = cache::sources(&steam.join("appcache/httpcache"), &replays)
            .into_iter()
            .filter_map(|p| {
                let meta = p.metadata().ok()?;
                let signature = (meta.modified().ok()?, meta.len());
                if seen.get(&p) == Some(&signature) {
                    return None;
                }
                Some((signature, p))
            })
            .collect::<Vec<_>>();
        files.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        let mut submitted = 0;
        let mut retry = None;
        for (signature, path) in files {
            let Some((game, digest)) = cache::scoreboard(&path, |id| {
                let mask = sent.get(&id).copied().unwrap_or(0);
                mask & (1 << (2 + rank)) != 0
            }) else {
                seen.insert(path, signature);
                continue;
            };
            let participant = game.players.iter().map(|p| p.account_id);
            let subject = if participant.clone().any(|id| id == owner) {
                Some(owner)
            } else {
                participant.filter(|id| last_friends.contains(id)).min()
            };
            if let Some(subject) = subject.filter(|_| game.mode().is_some()) {
                let (cluster, salt) = if digest.is_some() {
                    locator(&path).unwrap_or_default()
                } else {
                    (0, 0)
                };
                let receipt_rank = rank + if cluster > 0 { 2 } else { 0 };
                if sent.get(&game.match_id).copied().unwrap_or(0) & (1 << receipt_rank) != 0 {
                    seen.insert(path, signature);
                    continue;
                }
                if invite_launch::active_steam_account() != Some(owner)
                    || read::<Preferences>(&prefs_path)? != prefs
                {
                    break;
                }
                if subject != owner && !roster.current().contains(&subject) {
                    break;
                }
                let mut body = serde_json::json!({"account_id":owner,"match_id":game.match_id,"cluster":cluster,"salt":salt,"digest":digest,
                    "stats_only":false,"standard":true,"ranked":true,"street_brawl":true,
                    "since": 0});
                if subject != owner {
                    body["participant_id"] = subject.into();
                }
                match account::submit_reference(body.to_string()) {
                    Ok(reply) if reply["queued"] == true => {
                        *sent.entry(game.match_id).or_default() |= 1 << receipt_rank;
                        save(&receipts, &sent)?;
                        submitted += 1;
                    }
                    Ok(_) => {
                        retry = Some("Unexpected tracking response.".to_owned());
                        break;
                    }
                    Err(e) => {
                        retry = Some(e);
                        break;
                    }
                }
                if submitted >= 1 {
                    break;
                }
            }
            seen.insert(path, signature);
        }
        let message = if let Some(error) = retry {
            delay = (delay * 2).min(Duration::from_secs(3600));
            format!("Tracking paused. {error}")
        } else {
            delay = PERIOD;
            bridge_notice.clone()
        };
        if fs::read_to_string(folder.join("error.txt")).ok().as_deref() != Some(&message) {
            fs::write(folder.join("error.txt"), message)?;
        }
        let until = Instant::now() + delay;
        while Instant::now() < until {
            std::thread::sleep(Duration::from_secs(5));
            if invite_launch::active_steam_account() != Some(owner)
                || account::tracking_session().is_empty()
            {
                return Ok(());
            }
            if read::<Preferences>(&prefs_path)? != prefs {
                break;
            }
        }
    }
}
