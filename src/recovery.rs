use crate::{
    App, WorkUpdate,
    deadlock::{self, Library, Profile},
    vpk::Result,
};
use eframe::egui::{self, Context};
use serde::{Deserialize, Serialize};
use std::{fs, os::windows::fs::MetadataExt, path::Path};

#[derive(Serialize, Deserialize)]
struct Point {
    reason: String,
    profile: Profile,
}

fn plain(path: &Path) -> Result<()> {
    if fs::symlink_metadata(path)?.file_attributes() & 0x400 != 0 {
        return Err(format!("Cannot copy a linked path: {}", path.display()).into());
    }
    Ok(())
}

fn copy_contents(from: &Path, to: &Path) -> Result<()> {
    plain(from)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let path = entry.path();
        plain(&path)?;
        let dst = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            fs::create_dir(&dst)?;
            copy_contents(&path, &dst)?;
        } else {
            fs::copy(path, dst)?;
        }
    }
    Ok(())
}

fn points(root: &Path) -> Result<Vec<i64>> {
    let dir = root.join("restore-points");
    if !dir.try_exists()? {
        return Ok(vec![]);
    }
    plain(&dir)?;
    let mut ids = vec![];
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<i64>().ok())
        {
            plain(&entry.path())?;
            if entry.file_type()?.is_dir() {
                ids.push(id);
            }
        }
    }
    ids.sort_unstable_by(|a, b| b.cmp(a));
    Ok(ids)
}

pub(super) fn capture(root: &Path, profile: &Profile, reason: &str) -> Result<()> {
    let dir = root.join("restore-points");
    fs::create_dir_all(&dir)?;
    plain(&dir)?;
    let staging = tempfile::Builder::new()
        .prefix(".writing-")
        .tempdir_in(&dir)?;
    for item in &profile.mods {
        let dst = deadlock::mod_folder(staging.path(), item)?;
        if !dst.exists() {
            fs::create_dir(&dst)?;
            copy_contents(&deadlock::mod_folder(root, item)?, &dst)?;
        }
    }
    let file = fs::File::create(staging.path().join("point.json"))?;
    serde_json::to_writer(
        &file,
        &Point {
            reason: reason.into(),
            profile: profile.clone(),
        },
    )?;
    file.sync_all()?;
    drop(file);
    fs::rename(
        staging.path(),
        dir.join(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_micros()
                .to_string(),
        ),
    )?;
    for id in points(root)?.into_iter().skip(3) {
        fs::remove_dir_all(dir.join(id.to_string()))?;
    }
    Ok(())
}

fn read(root: &Path, id: i64) -> Result<Point> {
    let dir = root.join("restore-points");
    plain(&dir)?;
    let dir = dir.join(id.to_string());
    plain(&dir)?;
    let manifest = dir.join("point.json");
    plain(&manifest)?;
    Ok(serde_json::from_reader(fs::File::open(manifest)?)?)
}

fn delete_point(root: &Path, id: i64) -> Result<()> {
    let dir = root.join("restore-points");
    plain(&dir)?;
    let source = dir.join(id.to_string());
    plain(&source)?;
    let trash = tempfile::Builder::new().prefix(".deleting-").tempdir_in(dir)?;
    fs::rename(source, trash.path().join("point"))?;
    trash.close()?;
    Ok(())
}

fn restore(root: &Path, lib: &mut Library, id: i64) -> Result<String> {
    let mut profile = read(root, id)?.profile;
    let source = root.join("restore-points").join(id.to_string());
    let mut staged = vec![];
    for item in &mut profile.mods {
        let folder = tempfile::Builder::new().prefix("mod-").tempdir_in(root)?;
        copy_contents(&deadlock::mod_folder(&source, item)?, folder.path())?;
        item.folder = folder
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        staged.push(folder);
    }
    let name = crate::profile::unique_name(lib, &format!("{} (restored)", profile.name));
    profile.name.clone_from(&name);
    lib.active = lib.profiles.len();
    lib.profiles.push(profile);
    deadlock::save(root, lib)?;
    for folder in staged {
        let _ = folder.keep();
    }
    Ok(name)
}

#[derive(Default)]
pub(super) struct Recovery {
    list: Option<Vec<(i64, String, String)>>,
    confirm_delete: Option<i64>,
}

impl App {
    pub(super) fn open_restore_points(&mut self) {
        self.recovery.confirm_delete = None;
        let load = || -> Result<Vec<_>> {
            points(&self.root)?
                .into_iter()
                .map(|id| {
                    let p = read(&self.root, id)?;
                    Ok((id, p.profile.name, p.reason))
                })
                .collect()
        };
        match load() {
            Ok(list) => self.recovery.list = Some(list),
            Err(e) => self.notice = Some(crate::Notice::new(e.to_string(), true)),
        }
    }

    pub(super) fn recovery_dialog(&mut self, ctx: &Context) {
        let Some(points) = &self.recovery.list else {
            return;
        };
        let mut selected = None;
        let mut delete = None;
        let modal = crate::profile_modal(ctx,"restore points").show(ctx, |ui| {
            crate::profile_modal_size(ui);
            let close = crate::dialog_heading(ui, "Restore points");
            ui.separator();
            ui.label("Lacrima keeps the last three backups. Restore opens the saved mods and settings in a new profile.");
            ui.separator();
            if points.is_empty() { ui.label("No restore points yet."); }
            for (id,name,reason) in points {
                let date = chrono::DateTime::from_timestamp_micros(*id).unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {ui.strong(name); ui.weak(format!("{} · {reason}",date.format("%b %d, %H:%M UTC")));});
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui| {
                        if self.recovery.confirm_delete == Some(*id) {
                            if ui.button("Cancel").clicked() { self.recovery.confirm_delete = None; }
                            if ui.button("Confirm delete").clicked() { delete = Some(*id); }
                        } else {
                            if ui.button("Delete").clicked() { self.recovery.confirm_delete = Some(*id); }
                            if ui.button("Restore").clicked() { selected = Some(*id); }
                        }
                    });
                });
            }
            ui.separator();
            let create = ui.add(crate::primary(ui, "Create restore point")).clicked();
            (create, close)
        });
        let (create, close) = modal.inner;
        if create || selected.is_some() || delete.is_some() {
            let root = self.root.clone();
            let mut lib = self.library.clone();
            self.recovery.list = None;
            self.start(ctx, move || {
                if let Some(id) = delete {
                    delete_point(&root, id).map_err(|e| e.to_string())?;
                    Ok(WorkUpdate::Done(None, "Restore point deleted.".into()))
                } else if let Some(id) = selected {
                    let name = restore(&root, &mut lib, id).map_err(|e| e.to_string())?;
                    Ok(WorkUpdate::Done(Some(lib), format!("Restored {name}.")))
                } else {
                    capture(&root, lib.profile(), "Manual").map_err(|e| e.to_string())?;
                    Ok(WorkUpdate::Done(None, "Restore point saved.".into()))
                }
            });
        } else if close || modal.should_close() {
            self.recovery.list = None;
        }
    }
}
