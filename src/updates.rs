use crate::{
    deadlock::{self, Library},
    online::{self, Listing},
};
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

pub type Available = Vec<(String, Listing)>;
type Requirements = std::collections::BTreeMap<String, Vec<online::Required>>;

struct VerifiedVersion {
    folder: String,
    id: String,
    previous: Option<i64>,
    updated: i64,
}

struct Scan {
    available: Available,
    requirements: Requirements,
    offline: bool,
    verified: Vec<VerifiedVersion>,
}

// Apply only to the installation the worker checked. It may have been replaced in the meantime.
fn save_verified(root: &Path, library: &mut Library, versions: Vec<VerifiedVersion>) -> crate::vpk::Result<()> {
    if versions.is_empty() {
        return Ok(());
    }
    let mut next = library.clone();
    let mut changed = false;
    for version in versions {
        if let Some(item) = next.mods_mut().iter_mut().find(|m| m.folder == version.folder)
            && let Some(origin) = &mut item.origin
            && origin.site == online::Site::Crygup
            && origin.id == version.id
            && origin.installed_at == version.previous
        {
            origin.installed_at = Some(version.updated);
            changed = true;
        }
    }
    if changed {
        deadlock::save(root, &next)?;
        *library = next;
    }
    Ok(())
}

#[derive(Default)]
pub struct Updates {
    folders: Vec<String>,
    checked: Option<Instant>,
    pending: Option<mpsc::Receiver<Scan>>,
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
    pub fn check(&mut self, root: &Path, library: &mut Library, ctx: &eframe::egui::Context) -> crate::vpk::Result<()> {
        let folders = library.profile().mods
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
                Ok(Scan { available: found, requirements, offline, verified }) => {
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
                    save_verified(root, library, verified)?;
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
            return Ok(());
        }
        self.checked = Some(Instant::now());
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let mods: Vec<_> = library.profile().mods.iter().filter(|m| m.available()).cloned().collect();
        let root = root.to_owned();
        let ctx = ctx.clone();
        let previous = self.available.clone();
        std::thread::spawn(move || {
            let mut result = Vec::new();
            let mut requirements = Requirements::new();
            let mut offline = false;
            let mut verified = Vec::new();
            for item in mods {
                let local = online::local_build_tools(&root, &item);
                let Some(origin) = item.origin.as_ref().or(local.as_ref()) else { continue };
                let online::ReleaseInfo { updated: release, required, sha256 } =
                    online::release_info(origin).unwrap_or_default();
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
                // Manual replacements and bundled updates can leave an old install date behind.
                if origin.installed_at != Some(release)
                    && let Some(expected) = sha256
                    && online::installed_hash(&root, &item).as_deref() == Some(expected.as_str())
                {
                    if item.origin.is_some() {
                        verified.push(VerifiedVersion {
                            folder: item.folder,
                            id: origin.id.clone(),
                            previous: origin.installed_at,
                            updated: release,
                        });
                    }
                    continue;
                }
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
            let _ = tx.send(Scan { available: result, requirements, offline, verified });
            ctx.request_repaint();
        });
        Ok(())
    }
}
