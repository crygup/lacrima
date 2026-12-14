mod cache;
use super::{Entry, Pack};
use crate::{
    App, WorkResult, WorkUpdate,
    deadlock::{self, Library, Mod},
    online::{Download, Listing, Origin, Site},
    transfer::Progress,
    vpk,
    vpk::Result,
};
use eframe::egui;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Install,
    Uninstall,
    Launch,
}

pub(crate) struct Decision {
    plan: Plan,
    prompt: Prompt,
}

enum Prompt {
    Package(Download),
    Overlap(Vec<String>),
}

struct Plan {
    root: PathBuf,
    steam: Option<PathBuf>,
    library: Library,
    initial: Vec<u8>,
    pack: Pack,
    keys: Vec<String>,
    mode: Mode,
    next: usize,
    staged: Vec<TempDir>,
    selected: Vec<String>,
    discarded: Vec<Mod>,
}

fn pack_keys(local: &str, remote: &str) -> Vec<String> {
    let mut keys = Vec::new();
    if !remote.is_empty() {
        keys.push(format!("public/{remote}"));
    }
    if !local.is_empty() && local != remote {
        keys.push(format!("local/{local}"));
    }
    keys
}

pub(crate) fn installed_revision(profile: &deadlock::Profile, pack: &Pack) -> Option<u64> {
    pack_keys(&pack.key, &pack.remote_id)
        .iter()
        .filter_map(|key| profile.pack_revisions.get(key).copied())
        .max()
}

fn owns(keys: &[String], item: &Mod) -> bool {
    item.modpacks.iter().any(|key| keys.contains(key))
}

fn release_unused(mods: &mut Vec<Mod>, keys: &[String], keep: &[String]) -> Vec<Mod> {
    let mut removed = Vec::new();
    mods.retain_mut(|m| {
        if !owns(keys, m) || keep.contains(&m.folder) {
            return true;
        }
        m.modpacks.retain(|k| !keys.contains(k));
        if !m.modpacks.is_empty() {
            return true;
        }
        removed.push(m.clone());
        false
    });
    removed
}

fn has_variant(item: &Mod, package: Option<&str>) -> bool {
    package.is_none_or(|p| match &item.origin {
        Some(origin) => origin.package.as_deref() == Some(p),
        None => item.filename == p,
    })
}

fn trusted_origin(entry: &Entry) -> Origin {
    let mut origin = entry.origin();
    // A modpack author cannot establish that two sites host the same mod.
    origin.gamebanana = if origin.site == Site::GameBanana {
        origin.id.parse().ok()
    } else {
        None
    };
    origin
}

pub(crate) fn downloaded(
    root: &Path,
    profile: &deadlock::Profile,
    pack: &Pack,
    entry: &Entry,
) -> bool {
    let origin = trusted_origin(entry);
    let available = origin.available();
    let listing = Listing::from_origin(String::new(), origin);
    available
        && (profile.mods.iter().any(|m| {
            m.available()
                && listing.installed_as(m)
                && has_variant(m, entry.package.as_deref())
                && deadlock::mod_folder(root, m).is_ok_and(|d| d.join("pak_dir.vpk").is_file())
        }) || cache::present(root, pack, entry))
}

impl Plan {
    fn new(app: &App, pack: Pack, mode: Mode) -> Result<Self> {
        let keys = pack_keys(&pack.key, &pack.remote_id);
        if keys.is_empty() {
            return Err("The modpack ID is missing.".into());
        }
        if mode == Mode::Install
            && pack.published()
            && installed_revision(app.library.profile(), &pack)
                .is_some_and(|saved| saved > pack.revision)
        {
            return Err(
                "This profile already has a newer version of the modpack. Refresh Browse.".into(),
            );
        }
        if mode == Mode::Launch && (app.steam.is_none() || app.library.install.is_none()) {
            return Err("Choose the Deadlock installation folder in Settings.".into());
        }
        Ok(Self {
            root: app.root.clone(),
            steam: app.steam.clone(),
            initial: serde_json::to_vec(&app.library)?,
            library: app.library.clone(),
            pack,
            keys,
            mode,
            next: 0,
            staged: Vec::new(),
            selected: Vec::new(),
            discarded: Vec::new(),
        })
    }

    fn accept(&mut self, index: usize) {
        let item = &mut self.library.mods_mut()[index];
        if self.mode == Mode::Install && !item.modpacks.is_empty() {
            item.modpacks.retain(|k| !self.keys.contains(k));
            item.modpacks.push(self.keys[0].clone());
        }
        if !self.selected.contains(&item.folder) {
            self.selected.push(item.folder.clone());
        }
    }

    fn existing(&self, origin: &Origin) -> Option<usize> {
        let listing = Listing::from_origin(String::new(), origin.clone());
        self.library
            .profile()
            .mods
            .iter()
            .position(|m| listing.installed_as(m))
    }

    fn stage(&mut self, download: &Download, choice: usize, progress: &Progress) -> Result<()> {
        let package = download
            .packages
            .get(choice)
            .ok_or("The chosen package is unavailable.")?;
        let path = download.unpack(choice, progress)?;
        let (folder, item) =
            deadlock::stage_package(&self.root, &path, Some((&download.listing, package)))?;
        self.add_package(folder, item, true)
    }

    fn add_package(&mut self, folder: TempDir, mut item: Mod, downloaded: bool) -> Result<()> {
        let origin = item.origin.as_ref().ok_or("Missing mod source.")?;
        let previous = self.existing(origin);
        if let Some(index) = previous {
            let existing = &self.library.profile().mods[index];
            if has_variant(existing, origin.package.as_deref())
                && deadlock::mod_folder(&self.root, existing)
                    .is_ok_and(|p| vpk::files(&p.join("pak_dir.vpk")).is_ok())
            {
                if self.mode == Mode::Launch {
                    cache::store(
                        &self.root,
                        &self.pack,
                        &self.pack.mods[self.next - 1],
                        existing,
                    )?;
                }
                self.accept(index);
                return Ok(());
            }
            if self.selected.contains(&existing.folder) {
                return Err(
                    format!("This modpack contains two variants of {}.", existing.name).into(),
                );
            }
            if self.mode == Mode::Install
                && (!owns(&self.keys, existing)
                    || existing.modpacks.iter().any(|key| !self.keys.contains(key)))
            {
                return Err(format!(
                    "{} is installed with a different package. Choose that package in the modpack or remove the installed copy first.",
                    existing.name
                ).into());
            }
        }
        if self.mode == Mode::Launch && downloaded {
            cache::store(
                &self.root,
                &self.pack,
                &self.pack.mods[self.next - 1],
                &item,
            )?;
        }
        item.modpacks.push(self.keys[0].clone());
        let index = if let Some(i) = previous {
            let old = &self.library.profile().mods[i];
            if vpk::files(&deadlock::mod_folder(&self.root, old)?.join("pak_dir.vpk")).is_ok()
                && let Some(values) = crate::mod_config::export_choices(&self.root, old)?
            {
                crate::mod_config::import_choices(&self.root, &item, &values)?;
            }
            item.enabled = old.enabled;
            let old = std::mem::replace(&mut self.library.mods_mut()[i], item);
            self.discarded.push(old);
            i
        } else {
            self.library.mods_mut().push(item);
            self.library.profile().mods.len() - 1
        };
        let settings = folder.path().join("profile-settings.json");
        if !settings.exists()
            && vpk::config_sources(&folder.path().join("pak_dir.vpk"))?
                .0
                .is_some()
        {
            fs::write(settings, b"{}")?;
        }
        self.staged.push(folder);
        self.accept(index);
        Ok(())
    }

    fn prepare(self, progress: &Progress) -> Result<WorkUpdate> {
        let (plan, prompt) = self.resolve(progress)?;
        match prompt {
            Some(prompt) => Ok(WorkUpdate::PackDecision(Box::new(Decision {
                plan,
                prompt,
            }))),
            None => plan.commit(progress),
        }
    }

    fn resolve(self, progress: &Progress) -> Result<(Self, Option<Prompt>)> {
        self.resolve_with(progress, |listing, p| Download::fetch(listing, &[], p))
    }

    fn resolve_with(
        mut self,
        progress: &Progress,
        fetch: impl Fn(Listing, &Progress) -> Result<Download>,
    ) -> Result<(Self, Option<Prompt>)> {
        if self.mode == Mode::Uninstall {
            self.discarded = release_unused(self.library.mods_mut(), &self.keys, &[]);
            return Ok((self, None));
        }
        if self.pack.mods.is_empty() {
            return Err("This modpack is empty.".into());
        }
        while let Some(entry) = self.pack.mods.get(self.next) {
            self.next += 1;
            progress.finding(&entry.name)?;
            let origin = trusted_origin(entry);
            if !origin.available() {
                return Err(format!("{} is unavailable.", entry.name).into());
            }
            if let Some(index) = self.existing(&origin)
                && has_variant(
                    &self.library.profile().mods[index],
                    entry.package.as_deref(),
                )
                && deadlock::mod_folder(&self.root, &self.library.profile().mods[index])
                    .is_ok_and(|p| vpk::files(&p.join("pak_dir.vpk")).is_ok())
            {
                if self.mode == Mode::Launch {
                    cache::store(
                        &self.root,
                        &self.pack,
                        entry,
                        &self.library.profile().mods[index],
                    )?;
                }
                self.accept(index);
                continue;
            }
            if let Some((folder, item)) = cache::load(&self.root, &self.pack, entry)? {
                self.add_package(folder, item, false)?;
                continue;
            }
            let desired = entry.package.clone();
            let listing = Listing::from_origin(entry.name.clone(), origin);
            let download = fetch(listing, progress).map_err(|e| format!("{}: {e}", entry.name))?;
            let index = if let Some(p) = desired {
                download
                    .packages
                    .iter()
                    .position(|x| x == &p)
                    .ok_or_else(|| {
                        format!("{} no longer contains {p}. Update the modpack.", entry.name)
                    })?
            } else if download.packages.len() == 1 {
                0
            } else {
                return Ok((self, Some(Prompt::Package(download))));
            };
            self.stage(&download, index, progress)?;
        }
        if self.mode == Mode::Launch {
            let mods = &self.library.profile().mods;
            let mut launch = Vec::with_capacity(self.selected.len());
            for folder in &self.selected {
                let mut item = mods
                    .iter()
                    .find(|m| &m.folder == folder)
                    .ok_or("The modpack changed.")?
                    .clone();
                item.enabled = true;
                launch.push(item);
            }
            *self.library.mods_mut() = launch;
            let active = self.library.active;
            self.library.profiles[active].sounds.clear();
        } else {
            self.discarded.extend(release_unused(
                self.library.mods_mut(),
                &self.keys,
                &self.selected,
            ));
        }
        let mods = &self.library.profile().mods;
        let review = crate::repairs::file_review(&self.root, mods)?;
        for (i, reason) in review.broken {
            if self.selected.contains(&mods[i].folder) {
                return Err(format!("{} needs repair: {reason}", mods[i].name).into());
            }
        }
        let conflicts: Vec<_> = review
            .overlaps
            .into_iter()
            .filter(|((a, b), _)| {
                self.selected.contains(&mods[*a].folder) || self.selected.contains(&mods[*b].folder)
            })
            .map(|((a, b), files)| {
                format!(
                    "{} / {} · {} shared {}",
                    mods[a].name,
                    mods[b].name,
                    files.len(),
                    if files.len() == 1 { "file" } else { "files" }
                )
            })
            .collect();
        if !conflicts.is_empty() {
            return Ok((self, Some(Prompt::Overlap(conflicts))));
        }
        Ok((self, None))
    }

    fn commit(mut self, progress: &Progress) -> Result<WorkUpdate> {
        progress.installing()?;
        let path = self.root.join("library.json");
        if path.exists()
            && serde_json::to_vec(&deadlock::read_library(fs::File::open(path)?)?)? != self.initial
        {
            return Err("Your profile changed. Apply the modpack again.".into());
        }
        if self.mode == Mode::Launch {
            let steam = self.steam.as_deref().ok_or("Steam was not found.")?;
            let install = self
                .library
                .install
                .as_deref()
                .ok_or("Choose your Deadlock folder in Settings.")?;
            deadlock::launch(&self.root, steam, install, self.library.profile(), true)?;
            cache::prune(&self.root, &self.pack);
            return Ok(WorkUpdate::Done(
                None,
                format!("Started {}.", self.pack.title),
            ));
        }
        let original: Library = serde_json::from_slice(&self.initial)?;
        crate::recovery::capture(&self.root,original.profile(),"Before modpack change")?;
        let revisions = &mut self.library.profiles[self.library.active].pack_revisions;
        for key in &self.keys {
            revisions.remove(key);
        }
        if self.mode == Mode::Install {
            revisions.insert(self.keys[0].clone(), self.pack.revision);
        }
        let managed = self.discarded.len();
        let added = self.staged.len();
        let remaining: BTreeSet<_> = self
            .library
            .profiles
            .iter()
            .flat_map(|p| &p.mods)
            .map(|m| m.folder.to_ascii_lowercase())
            .collect();
        let folders: Vec<_> = self
            .discarded
            .iter()
            .filter(|m| !remaining.contains(&m.folder.to_ascii_lowercase()))
            .map(|m| deadlock::mod_folder(&self.root, m))
            .collect::<Result<_>>()?;
        deadlock::save(&self.root, &self.library)?;
        for folder in self.staged {
            let _ = folder.keep();
        }
        let mut cleanup_errors = 0;
        for folder in folders {
            if let Err(e) = fs::remove_dir_all(folder)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                cleanup_errors += 1;
            }
        }
        let name = &self.library.profile().name;
        let mut message = if self.mode == Mode::Uninstall {
            format!(
                "Removed {managed} {} from {name}.",
                if managed == 1 { "mod" } else { "mods" }
            )
        } else {
            format!(
                "Applied {} to {name}. Added {added}, removed {managed}.",
                self.pack.title
            )
        };
        if cleanup_errors > 0 {
            message.push_str(" Windows could not delete all unused package folders.");
        }
        Ok(WorkUpdate::Done(Some(self.library), message))
    }
}

impl App {
    pub(crate) fn apply_modpack(&mut self, ctx: &egui::Context, pack: Pack, mode: Mode) {
        if self.work.is_some() || self.pack_decision.is_some() {
            return;
        }
        if mode == Mode::Launch {
            self.tracking.stop_full_history();
            self.config_editor = None;
            if deadlock::processes().is_ok_and(|p| p.game.is_some()) {
                self.notice = Some(crate::Notice::new("Close Deadlock before starting a modpack.".into(), true));
                return;
            }
        }
        match Plan::new(self, pack, mode) {
            Ok(plan) => {
                self.start_transfer(ctx, move |p| plan.prepare(&p).map_err(|e| e.to_string()))
            }
            Err(e) => self.notice = Some(crate::Notice::new(e.to_string(), true)),
        }
    }

    pub(crate) fn modpack_decision(&mut self, ctx: &egui::Context) {
        let Some(decision) = &self.pack_decision else {
            return;
        };
        let mut choice = None;
        let answer = crate::profile_modal(ctx, "modpack package review").show(ctx, |ui| {
            crate::profile_modal_size(ui);
            match &decision.prompt {
                Prompt::Package(download) => {
                    ui.heading(&download.listing.name);
                    ui.label("Choose a package for this modpack.");
                    crate::scroll::show(egui::ScrollArea::vertical().max_height(280.0), ui, |ui| {
                        for (index, name) in download.packages.iter().enumerate() {
                            if ui.button(name).clicked() {
                                choice = Some(index);
                            }
                        }
                    });
                }
                Prompt::Overlap(conflicts) => {
                    ui.heading("Mod conflicts");
                    ui.label("These mods change the same files. Load order decides which version appears in game.");
                    crate::scroll::show(egui::ScrollArea::vertical().max_height(280.0), ui, |ui| {
                        for pair in conflicts {
                            ui.label(pair);
                        }
                    });
                    let label = if decision.plan.mode == Mode::Launch {
                        "Launch anyway"
                    } else {
                        "Install anyway"
                    };
                    if ui.add(crate::primary(ui, label)).clicked() {
                        choice = Some(0);
                    }
                }
            }
            ui.button("Cancel").clicked()
        });
        if let Some(index) = choice {
            let Decision { mut plan, prompt } = *self.pack_decision.take().unwrap();
            self.start_transfer(ctx, move |p| -> WorkResult {
                match prompt {
                    Prompt::Package(download) => {
                        plan.stage(&download, index, &p)
                            .map_err(|e| e.to_string())?;
                        plan.prepare(&p)
                    }
                    Prompt::Overlap(_) => plan.commit(&p),
                }
                .map_err(|e| e.to_string())
            });
        } else if answer.inner || answer.should_close() {
            self.pack_decision = None;
        }
    }
}
