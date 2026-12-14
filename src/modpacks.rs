pub(crate) mod apply;
mod service;
mod ui;
use crate::{
    App, Page, WorkUpdate,
    online::{Listing, Origin, Site},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path, sync::mpsc};
pub(crate) use ui::Action;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Entry {
    pub site: Site,
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamebanana: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
}
impl Entry {
    pub fn origin(&self) -> Origin {
        Origin {
            site: self.site,
            id: self.id.clone(),
            gamebanana: self.gamebanana,
            package: self.package.clone(),
            installed_at: None,
        }
    }
    pub fn from_listing(m: &Listing) -> Self {
        Self {
            site: m.origin.site,
            id: m.origin.id.clone(),
            name: m.name.clone(),
            gamebanana: m.origin.gamebanana,
            package: m.origin.package.clone(),
        }
    }
}
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Pack {
    pub key: String,
    pub title: String,
    pub description: String,
    pub mods: Vec<Entry>,
    pub owner: String,
    pub author: String,
    pub revision: u64,
    pub updated: i64,
    pub remote_id: String,
    pub cover: String,
    #[serde(with = "png_base64")]
    pub image: Vec<u8>,
    #[serde(skip)]
    pub image_hash: u32,
    pub dirty: bool,
}
mod png_base64 {
    use super::*;
    pub fn serialize<S: serde::Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(bytes))
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        STANDARD
            .decode(String::deserialize(d)?)
            .map_err(serde::de::Error::custom)
    }
}
fn valid_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|c| c.is_ascii_hexdigit())
}
impl Pack {
    pub fn published(&self) -> bool {
        !self.remote_id.is_empty()
    }
    fn assign_key(&mut self) -> Result<(), String> {
        if self.key.is_empty() {
            let mut bytes = [0u8; 16];
            getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
            self.key = format!("{:032x}", u128::from_be_bytes(bytes));
        }
        if !valid_key(&self.key) {
            return Err("Invalid modpack ID.".into());
        }
        Ok(())
    }
    fn validate(&self) -> Result<(), String> {
        if self.title.trim().is_empty()
            || self.title.chars().count() > 80
            || self.title.chars().any(char::is_control)
        {
            return Err("Use a title of 1 to 80 characters.".into());
        }
        if self
            .description
            .chars()
            .any(|c| c.is_control() && c != '\n')
            || self.description.chars().count() > 2000
            || self.mods.len() > 128
            || self.image.len() > 1_200_000
        {
            return Err("This modpack exceeds the size limit.".into());
        }
        for (i, m) in self.mods.iter().enumerate() {
            if m.id.is_empty()
                || m.id.len() > 128
                || !m
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                || m.name.trim().is_empty()
                || m.name.chars().count() > 200
                || m.name.chars().any(char::is_control)
            {
                return Err("This modpack contains an invalid or unavailable mod.".into());
            }
            if let Some(path) = &m.package
                && (path.len() > 2048
                    || path
                        .chars()
                        .any(|c| c.is_control() || "\\:*?\"<>|".contains(c))
                    || path
                        .split('/')
                        .any(|part| part.is_empty() || part == "." || part == ".."))
            {
                return Err("Invalid VPK package name.".into());
            }
            if self.mods[..i]
                .iter()
                .any(|p| p.site == m.site && p.id == m.id)
            {
                return Err("A mod appears twice in this modpack.".into());
            }
        }
        Ok(())
    }
}
#[derive(Default)]
pub(crate) struct Panel {
    pub mine: Vec<Pack>,
    public: Vec<Pack>,
    total: usize,
    query: String,
    source: Option<Site>,
    steam: Option<String>,
    owner_job: Option<mpsc::Receiver<Result<Vec<Pack>, String>>>,
    view: ui::Ui,
}
fn upsert(packs: &mut Vec<Pack>, pack: Pack) {
    if let Some(p) = packs
        .iter_mut()
        .find(|v| v.key == pack.key || pack.published() && v.remote_id == pack.remote_id)
    {
        *p = pack
    } else {
        packs.push(pack)
    }
}

fn save_to_profile(profile: &mut crate::deadlock::Profile, pack: &Pack) -> Result<(), String> {
    if !valid_key(&pack.remote_id) || pack.revision == 0 || pack.dirty {
        return Err("Open the published modpack in Browse to get it.".into());
    }
    let mut snapshot = pack.clone();
    snapshot.key.clone_from(&snapshot.remote_id);
    snapshot.image.clear();
    profile
        .saved_modpacks
        .insert(snapshot.key.clone(), snapshot);
    Ok(())
}
impl Panel {
    fn save(&mut self, root: &Path, mut pack: Pack) -> Result<Pack, String> {
        pack.assign_key()?;
        pack.validate()?;
        pack.image_hash = crc32fast::hash(&pack.image);
        let dir = root.join("modpacks");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut file, &pack).map_err(|e| e.to_string())?;
        file.flush().map_err(|e| e.to_string())?;
        file.persist(dir.join(format!("{}.json", pack.key)))
            .map_err(|e| e.to_string())?;
        upsert(&mut self.mine, pack.clone());
        Ok(pack)
    }
    fn read_local(&mut self, root: &Path, owner: &str) -> Result<(), String> {
        self.mine.clear();
        let dir = root.join("modpacks");
        if !dir.exists() {
            return Ok(());
        }
        let mut damaged = 0;
        for file in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let file = file.map_err(|e| e.to_string())?;
            let path = file.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let pack = fs::File::open(&path)
                .ok()
                .filter(|f| f.metadata().is_ok_and(|m| m.len() <= 2_097_152))
                .and_then(|f| serde_json::from_reader::<_, Pack>(f).ok());
            let Some(mut pack) = pack.filter(|p| {
                valid_key(&p.key)
                    && path.file_stem().and_then(|s| s.to_str()) == Some(p.key.as_str())
                    && p.validate().is_ok()
            }) else {
                damaged += 1;
                continue;
            };
            if pack.owner.is_empty() || pack.owner == owner {
                pack.image_hash = crc32fast::hash(&pack.image);
                self.mine.push(pack)
            }
        }
        if damaged > 0 {
            return Err(format!("Could not read {damaged} saved modpack(s)."));
        }
        Ok(())
    }
    fn remove(&mut self, root: &Path, p: &Pack) -> Result<(), String> {
        if !valid_key(&p.key) {
            return Err("Invalid modpack ID.".into());
        }
        match fs::remove_file(root.join("modpacks").join(format!("{}.json", p.key))) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => (),
        }
        self.mine
            .retain(|x| x.key != p.key && (!p.published() || x.remote_id != p.remote_id));
        Ok(())
    }
    fn fetch_owned(&mut self, ctx: &egui::Context) {
        if self.steam.as_deref().unwrap_or("").is_empty() {
            return;
        }
        let (send, recv) = mpsc::channel();
        self.owner_job = Some(recv);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(service::mine());
            ctx.request_repaint();
        });
    }
    fn merge_owned(&mut self, packs: Vec<Pack>) {
        // Keep private edits until the owner publishes or discards them.
        self.mine.retain(|p| {
            !p.published() || p.dirty || packs.iter().any(|r| r.remote_id == p.remote_id)
        });
        for mut pack in packs {
            if let Some(existing) = self.mine.iter().find(|x| x.remote_id == pack.remote_id) {
                if existing.dirty {
                    continue;
                }
                pack.key = existing.key.clone();
            }
            upsert(&mut self.mine, pack);
        }
    }
}
pub(crate) enum Reply {
    Browse(Vec<Pack>, usize, bool),
    Published(Pack),
    GetPublished(Pack, usize, String),
    Deleted(Pack),
    Imported(Pack),
    Shared(String),
    Conflict(Pack, Pack),
}
impl App {
    pub(super) fn poll_modpack_owner(&mut self, ctx: &egui::Context) {
        let steam = self
            .account
            .tracking_account()
            .map(|v| (76561197960265728u64 + u64::from(v)).to_string())
            .unwrap_or_default();
        if self.modpacks.steam.as_deref() != Some(&steam) {
            self.modpacks.owner_job = None;
            self.modpacks.steam = Some(steam.clone());
            self.modpacks.view = Default::default();
            self.modpacks.query.clear();
            self.modpacks.source = None;
            if let Err(e) = self.modpacks.read_local(&self.root, &steam) {
                self.notice = Some(crate::Notice::new(e, true))
            }
            self.modpacks.fetch_owned(ctx);
        }
        if let Some(result) = self
            .modpacks
            .owner_job
            .as_ref()
            .and_then(|r| r.try_recv().ok())
        {
            self.modpacks.owner_job = None;
            match result {
                Ok(rows) => self.modpacks.merge_owned(rows),
                Err(e) if self.page == Page::Modpacks => self.notice = Some(crate::Notice::new(e, true)),
                Err(_) => (),
            }
        }
    }
    pub(super) fn add_to_pack(&mut self, key: Option<String>, entry: Entry) {
        if let Some(key) = key {
            let Some(mut pack) = self.modpacks.mine.iter().find(|p| p.key == key).cloned() else {
                return;
            };
            if pack.published() && Some(pack.owner.as_str()) != self.modpacks.steam.as_deref() {
                return;
            }
            if pack
                .mods
                .iter()
                .any(|m| m.origin().matches(&entry.origin()))
            {
                return;
            }
            pack.mods.push(entry);
            pack.dirty = true;
            self.notice = Some(match self.modpacks.save(&self.root, pack) {
                Ok(p) => crate::Notice::new(format!("Added to {}.", p.title), false),
                Err(e) => crate::Notice::new(e, true),
            });
        } else {
            self.page = Page::Modpacks;
            self.modpacks.view.new_with(entry);
        }
    }
    pub(super) fn modpacks_view(&mut self, ui: &mut egui::Ui, busy: bool) {
        let p = &mut self.modpacks;
        p.view.hide_dialog = self.online.has_pack_preview();
        let steam = p.steam.as_deref().unwrap_or("");
        if let Some(a) = p.view.show(
            ui,
            &p.mine,
            &p.public,
            steam,
            busy,
            p.public.len() < p.total,
            self.library.profile(),
            &self.root,
        ) {
            if let Err(e) = self.modpack_action(ui, a) {
                self.notice = Some(crate::Notice::new(e, true))
            }
        }
        let action = self.online.show_pack_preview(
            ui,
            &self.library,
            &self.root,
            busy,
            &mut self.skin_preview,
        );
        self.catalog_action(ui.ctx(), action);
    }
    fn acquire_modpack(&mut self, p: &Pack) -> Result<(), String> {
        let mut next = self.library.clone();
        let active = next.active;
        save_to_profile(&mut next.profiles[active], p)?;
        crate::deadlock::save(&self.root, &next).map_err(|e| e.to_string())?;
        self.library = next;
        self.notice = Some(crate::Notice::new(
            format!("Added {} to {}.", p.title, self.library.profile().name),
            false,
        ));
        self.modpacks.view.select(p);
        Ok(())
    }
    fn modpack_action(&mut self, ui: &egui::Ui, action: Action) -> Result<(), String> {
        let ctx = ui.ctx();
        match action {
            Action::OpenMod(entry) => self.online.open_pack_preview(ui, entry),
            Action::Get(p) => {
                if p.dirty {
                    let active = self.library.active;
                    let name = self.library.profile().name.clone();
                    self.start(ctx, move || {
                        Ok(WorkUpdate::Modpacks(Reply::GetPublished(
                            service::published_copy(&p)?,
                            active,
                            name,
                        )))
                    });
                } else {
                    self.acquire_modpack(&p)?;
                }
            }
            Action::Moderate(p, block) => {
                if self.modpacks.steam.as_deref() != Some("76561199034626559") {
                    return Err("Moderator access required.".into());
                }
                self.start(ctx, move || {
                    service::moderate(&p, block)?;
                    Ok(WorkUpdate::Modpacks(Reply::Deleted(p)))
                });
            }
            Action::Install(p) => self.apply_modpack(ctx, p, apply::Mode::Install),
            Action::Uninstall(p) => self.apply_modpack(ctx, p, apply::Mode::Uninstall),
            Action::Launch(p) => self.apply_modpack(ctx, p, apply::Mode::Launch),
            Action::Save(mut p) => {
                p.dirty = true;
                self.modpacks.save(&self.root, p)?;
                self.modpacks.view.show_mine();
            }
            Action::Refresh | Action::More | Action::Search(..) => {
                let append = matches!(action, Action::More);
                if let Action::Search(q, site) = action {
                    if self.modpacks.query == q && self.modpacks.source == site {
                        self.modpacks.fetch_owned(ctx);
                    }
                    self.modpacks.query = q;
                    self.modpacks.source = site
                } else if !append {
                    self.modpacks.fetch_owned(ctx)
                }
                let q = self.modpacks.query.clone();
                let site = self.modpacks.source;
                let offset = if append {
                    self.modpacks.public.len()
                } else {
                    0
                };
                self.start(ctx, move || {
                    let (rows, total) = service::browse(&q, site, offset)?;
                    Ok(WorkUpdate::Modpacks(Reply::Browse(rows, total, append)))
                });
            }
            Action::Publish(mut p) => {
                let owner = self.modpacks.steam.clone().unwrap_or_default();
                if owner.is_empty() || p.published() && p.owner != owner {
                    return Err("Sign in with the Steam account that owns this modpack.".into());
                }
                p.dirty = true;
                let p = self.modpacks.save(&self.root, p)?;
                self.start(ctx, move || service::publish(p).map(WorkUpdate::Modpacks));
            }
            Action::Delete(p) => {
                if p.published() {
                    if Some(p.owner.as_str()) != self.modpacks.steam.as_deref() {
                        return Err("Only the owner can delete this modpack.".into());
                    }
                    self.start(ctx, move || {
                        service::delete(&p)?;
                        Ok(WorkUpdate::Modpacks(Reply::Deleted(p)))
                    });
                } else {
                    self.modpacks.remove(&self.root, &p)?;
                }
            }
            Action::Share(p) => self.start(ctx, move || {
                service::share(&p).map(|code| WorkUpdate::Modpacks(Reply::Shared(code)))
            }),
            Action::Import(code) => self.start(ctx, move || {
                service::import(&code).map(|p| WorkUpdate::Modpacks(Reply::Imported(p)))
            }),
        }
        Ok(())
    }
    pub(super) fn finish_modpack(&mut self, ctx: &egui::Context, reply: Reply) {
        let result = (|| -> Result<(), String> {
            match reply {
                Reply::Browse(rows, total, append) => {
                    let mut refreshed = None;
                    for p in &rows {
                        if self
                            .library
                            .profile()
                            .saved_modpacks
                            .get(&p.remote_id)
                            .is_some_and(|saved| {
                                p.revision > saved.revision
                                    || p.revision == saved.revision && p.author != saved.author
                            })
                        {
                            let next = refreshed.get_or_insert_with(|| self.library.clone());
                            save_to_profile(&mut next.profiles[next.active], p)?;
                        }
                    }
                    if let Some(next) = refreshed {
                        crate::deadlock::save(&self.root, &next).map_err(|e| e.to_string())?;
                        self.library = next;
                    }
                    if !append {
                        self.modpacks.public.clear()
                    }
                    for mut p in rows {
                        if let Some(local) = self
                            .modpacks
                            .mine
                            .iter()
                            .find(|l| l.remote_id == p.remote_id)
                        {
                            p.key = local.key.clone()
                        }
                        upsert(&mut self.modpacks.public, p);
                    }
                    self.modpacks.total = total;
                }
                Reply::GetPublished(p, active, name) => {
                    if self.library.active != active || self.library.profile().name != name {
                        return Err("The selected profile changed. Get the modpack again.".into());
                    }
                    self.acquire_modpack(&p)?;
                }
                Reply::Published(p) => {
                    self.modpacks.owner_job = None;
                    self.modpacks.save(&self.root, p.clone())?;
                    upsert(&mut self.modpacks.public, p);
                    self.notice = Some(crate::Notice::new("Modpack published.".into(), false));
                }
                Reply::Deleted(p) => {
                    self.modpacks.owner_job = None;
                    self.modpacks.remove(&self.root, &p)?;
                    self.modpacks.public.retain(|x| x.remote_id != p.remote_id);
                    self.notice = Some(crate::Notice::new("Modpack deleted.".into(), false));
                }
                Reply::Imported(p) => {
                    self.modpacks.save(&self.root, p)?;
                    self.modpacks.view.show_mine();
                    self.notice = Some(crate::Notice::new("Modpack added to My Modpacks.".into(), false));
                }
                Reply::Shared(code) => {
                    ctx.copy_text(code.clone());
                    self.notice = Some(crate::Notice::new(
                        if code.starts_with("LMP1-") {
                            "Offline share code copied.".to_owned()
                        } else {
                            format!("Share code copied: {code}")
                        },
                        false,
                    ));
                }
                Reply::Conflict(mut draft, remote) => {
                    self.modpacks.owner_job = None;
                    draft.key.clear();
                    draft.remote_id.clear();
                    draft.owner.clear();
                    draft.revision = 0;
                    draft.title = format!(
                        "{} (copy)",
                        draft.title.chars().take(73).collect::<String>()
                    );
                    self.modpacks.save(&self.root, draft)?;
                    self.modpacks.save(&self.root, remote.clone())?;
                    upsert(&mut self.modpacks.public, remote);
                    self.notice = Some(crate::Notice::new(
                        "A newer version was published. Your edits are saved in a separate draft."
                            .into(),
                        true,
                    ));
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.notice = Some(crate::Notice::new(e, true))
        }
    }
}
