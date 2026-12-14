use crate::{
    deadlock::{self, Mod},
    online::{self, Listing},
};
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

pub type Available = Vec<(String, Listing)>;
type Requirements = std::collections::BTreeMap<String, Vec<online::Required>>;

#[derive(Default)]
pub struct Updates {
    folders: Vec<String>,
    checked: Option<Instant>,
    pending: Option<mpsc::Receiver<(Available, Requirements, bool)>>,
    pub requirements: Requirements,
    pub offline: bool,
    pub available: Available,
    pub dismissed: bool,
    pub preview_open: bool,
}

impl Updates {
    pub fn label(&self) -> String {
        match self.available.len() {
            1 => "1 mod update available".into(),
            n => format!("{n} mod updates available"),
        }
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn refresh(&mut self) {
        self.checked = None;
    }
    pub fn check(&mut self, root: &Path, mods: &[Mod], ctx: &eframe::egui::Context) {
        let folders = mods
            .iter()
            .filter(|m| m.available() && (m.origin.is_some() || m.filename == online::BUILD_TOOLS_FILE))
            .map(|m| &m.folder);
        if self.folders.iter().ne(folders.clone()) {
            *self = Self {
                folders: folders.cloned().collect(),
                ..Self::default()
            };
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((found, requirements, offline)) => {
                    self.requirements = requirements;
                    self.offline = offline;
                    if self
                        .available
                        .iter()
                        .map(|(id, m)| (id, m.updated))
                        .ne(found.iter().map(|(id, m)| (id, m.updated)))
                    {
                        self.dismissed = false;
                    }
                    self.available = found;
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.folders.is_empty()
            || self.pending.is_some()
            || self
                .checked
                .is_some_and(|time| time.elapsed() < Duration::from_secs(600))
        {
            return;
        }
        self.checked = Some(Instant::now());
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let mods: Vec<_> = mods.iter().filter(|m| m.available()).cloned().collect();
        let root = root.to_owned();
        let ctx = ctx.clone();
        let previous = self.available.clone();
        std::thread::spawn(move || {
            let mut result = Vec::new();
            let mut requirements = Requirements::new();
            let mut offline = false;
            for item in mods {
                let local = online::local_build_tools(&root, &item);
                let Some(origin) = item.origin.as_ref().or(local.as_ref()) else { continue };
                let (release, required) = online::release_info(origin, true).unwrap_or_default();
                offline |= required.is_none() || release.is_none();
                if let Ok(folder) = deadlock::mod_folder(&root, &item) {
                    let path = folder.join("requirements.json");
                    let cached: Vec<online::Required> = std::fs::read(&path)
                        .ok()
                        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                        .unwrap_or_default();
                    if let Some(new) = &required
                        && *new != cached
                        && let Ok(bytes) = serde_json::to_vec(new)
                    {
                        let _ = std::fs::write(path, bytes);
                    }
                    let req = required.unwrap_or(cached);
                    if !req.is_empty() {
                        requirements.insert(item.folder.clone(), req);
                    }
                }
                let release = match release {
                    Some(time) => time,
                    _ => {
                        result.extend(
                            previous
                                .iter()
                                .filter(|(folder, _)| *folder == item.folder)
                                .cloned(),
                        );
                        continue;
                    }
                };
                let baseline = origin.installed_at.or_else(|| {
                    // Older installs only recorded the local package copy time.
                    let folder = deadlock::mod_folder(&root, &item).ok()?;
                    let time = folder
                        .join("pak_dir.vpk")
                        .metadata()
                        .ok()?
                        .modified()
                        .ok()?;
                    Some(chrono::DateTime::<chrono::Utc>::from(time).timestamp())
                });
                if baseline.is_some_and(|time| release > time) {
                    result.push((
                        item.folder,
                        Listing {
                            updated: chrono::DateTime::from_timestamp(release, 0),
                            ..Listing::from_origin(item.name, origin.clone())
                        },
                    ));
                }
            }
            let _ = tx.send((result, requirements, offline));
            ctx.request_repaint();
        });
    }
}
