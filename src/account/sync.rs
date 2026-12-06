use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;

#[derive(Serialize, Deserialize)]
struct Base {
    steam: String,
    revision: i64,
    device: String,
}
fn digest(data: &Snapshot) -> String {
    format!("{:x}", Sha256::digest(serde_json::to_vec(data).unwrap()))
}
fn persist(root: &Path, file: &str, v: &impl Serialize) -> Result<(), String> {
    let write = || -> crate::vpk::Result<()> {
        let tmp = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer(tmp.as_file(), v)?;
        tmp.persist(root.join(file))?;
        Ok(())
    };
    write().map_err(|e| format!("Could not record account changes. {e}"))
}
const BASE: &str = "account-sync.json";
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Action {
    Current,
    Upload,
    NewDevice,
    Incoming,
    Conflict,
    Deleted,
}
fn decide(base: Option<&Base>, rev: i64, remote: Option<&str>, device: &str) -> Action {
    if remote == Some(device) {
        return Action::Current;
    }
    if remote.is_none() {
        return if rev == 0 && base.is_none() {
            Action::Upload
        } else {
            Action::Deleted
        };
    }
    let Some(b) = base else {
        return Action::NewDevice;
    };
    match (b.revision != rev, b.device != device) {
        (false, false) => Action::Current,
        (false, true) => Action::Upload,
        (true, false) => Action::Incoming,
        (true, true) => Action::Conflict,
    }
}
pub struct Check {
    pub info: Account,
    pub action: Action,
    pub automatic: bool,
}
// Apply changes silently only when no new packages or commands need approval.
fn familiar(copy: &Snapshot, device: &Snapshot) -> bool {
    copy.profiles.iter().all(|p| {
        let prev = device.profiles.iter().find(|o| o.name == p.name);
        if p.autoexec.as_ref().is_some_and(|a| {
            !a.commands.is_empty() && Some(a) != prev.and_then(|o| o.autoexec.as_ref())
        }) {
            return false;
        }
        p.mods.iter().all(|m| {
            prev.is_some_and(|o| {
                o.mods.iter().any(|v| {
                    v.link.site == m.link.site
                        && v.link.id == m.link.id
                        && v.package == m.package
                        && v.choices == m.choices
                })
            })
        })
    })
}
pub fn sync(
    root: &Path,
    l: &Library,
    ctx: &Context,
    token: &str,
    unchanged: Option<i64>,
    confirm: Option<i64>,
) -> Result<Check, String> {
    let mut info: Account = auth::request("GET", "data", token, None)?;
    let rev = info.backup.revision;
    if info.backup.data.as_ref().is_some_and(|s| !s.valid()) {
        return Err("Unsupported account data.".into());
    }
    // Idle refreshes never open mod packages.
    if unchanged == Some(rev) && confirm.is_none() {
        return Ok(Check {
            info,
            action: Action::Current,
            automatic: false,
        });
    }
    let data = snapshot(root, l, ctx)?;
    let local = digest(&data);
    let base: Option<Base> = File::open(root.join(BASE))
        .ok()
        .and_then(|f| serde_json::from_reader(f).ok())
        .filter(|b: &Base| b.steam == info.steam);
    let remote = info.backup.data.as_ref().map(digest);
    let mut action = decide(base.as_ref(), rev, remote.as_deref(), &local);
    if confirm == Some(rev) {
        action = Action::Upload
    }
    let automatic = action == Action::Incoming
        && info
            .backup
            .data
            .as_ref()
            .is_some_and(|s| familiar(s, &data));
    if action == Action::Upload {
        let body = serde_json::to_string(&Save {
            revision: rev,
            data: Some(data),
        })
        .unwrap();
        info = auth::request("PUT", "data", token, Some(body))?;
        action = Action::Current;
    }
    if action == Action::Current
        && !base
            .as_ref()
            .is_some_and(|b| b.revision == info.backup.revision && b.device == local)
    {
        persist(
            root,
            BASE,
            &Base {
                steam: info.steam.clone(),
                revision: info.backup.revision,
                device: local,
            },
        )?;
    }
    Ok(Check {
        info,
        action,
        automatic,
    })
}

pub fn requires_review(p: &Profile, l: &Library) -> bool {
    p.autoexec.as_ref().is_some_and(|a| {
        !a.commands.is_empty()
            && !l
                .profiles
                .iter()
                .any(|old| old.name == p.name && &old.autoexec == a)
    })
}

pub fn apply(
    root: &Path,
    mut next: Library,
    account: &Account,
    presets: Vec<Preset>,
    ctx: &Context,
    approved: bool,
    token: Option<&str>,
) -> crate::WorkResult {
    let s = account
        .backup
        .data
        .as_ref()
        .filter(|s| s.valid())
        .ok_or("Unsupported account data.")?;
    if !approved && s.profiles.iter().any(|p| requires_review(p, &next)) {
        return Err("Review the Autoexec commands before applying this copy.".into());
    }
    let old = next.clone();
    let mut previous = std::mem::take(&mut next.profiles);
    let mut folders = vec![];
    for p in &s.profiles {
        let existing = previous
            .iter()
            .position(|v| v.name == p.name)
            .map(|n| previous.remove(n));
        let preset = match p.preset.as_str() {
            "Off" => Preset::Off,
            "Balanced" => Preset::Balanced,
            "Performance" => Preset::Performance,
            _ => presets
                .iter()
                .find(|v| matches!(v,Preset::Community(e) if e.id==p.preset))
                .cloned()
                .ok_or_else(|| {
                    format!(
                        "Missing preset {}. Refresh presets in Settings and retry.",
                        p.preset
                    )
                })?,
        };
        let mut profile = deadlock::Profile {
            sounds: existing.as_ref().map(|v| v.sounds.clone()).unwrap_or_default(),
            name: p.name.clone(),
            mods: vec![],
            autoexec: p
                .autoexec
                .clone()
                .or_else(|| existing.as_ref().map(|v| v.autoexec.clone()))
                .unwrap_or_default(),
            graphics: Graphics {
                preset,
                skipped: p.skipped.clone(),
                reduce_particle_lighting: p.particles,
            },
        };
        let (locals, mut installed): (Vec<_>, Vec<_>) = existing
            .into_iter()
            .flat_map(|p| p.mods)
            .enumerate()
            .partition(|(_, m)| m.origin.is_none());
        let mut remaining = 2 * 1024 * 1024 * 1024;
        for m in &p.mods {
            let matched = installed.iter().position(|(_, item)| {
                let o = item.origin.as_ref().unwrap();
                o.site == m.link.site
                    && o.id == m.link.id
                    && o.package.as_ref().unwrap_or(&item.filename) == &m.package
            });
            if let Some(n) = matched {
                let (_, mut item) = installed.swap_remove(n);
                if deadlock::mod_folder(root, &item).is_ok_and(|d| d.join("pak_dir.vpk").is_file())
                    && mod_config::export_choices(root, &item)
                        .is_ok_and(|c| c.unwrap_or_default() == m.choices)
                {
                    item.enabled = m.enabled;
                    item.name = m.link.name.clone();
                    profile.mods.push(item);
                    continue;
                }
            }
            folders.push(
                profile::fetch_saved(root, &mut profile, m.clone(), &mut remaining)
                    .map_err(|e| e.to_string())?,
            );
        }
        for (index, item) in locals {
            profile.mods.insert(index.min(profile.mods.len()), item);
        }
        next.profiles.push(profile);
    }
    // Keep device-only mods accessible even if their profile disappeared remotely.
    for mut p in previous {
        p.mods.retain(|m| m.origin.is_none());
        if !p.mods.is_empty() || !p.sounds.is_empty() {
            next.profiles.push(p);
        }
    }
    next.active = s.active;
    next.rules = s.rules.clone();
    next.bookmark_folders = s.bookmark_folders.clone();
    next.folder_styles = s.folder_styles.clone();
    next.bookmarks = s
        .bookmarks
        .iter()
        .map(|b| {
            let origin = b.origin();
            old.bookmarks
                .iter()
                .find(|x| x.origin.site == origin.site && x.origin.id == origin.id
                    && x.origin.gamebanana == origin.gamebanana)
                .cloned()
                .unwrap_or_else(|| Listing {
                    origin,
                    safe_for_browse: b.safe_for_browse,
                    name: b.name.clone(),
                    detail: String::new(),
                    author: b.author.clone(),
                    thumbnail: None,
                    page: None,
                    downloadable: true,
                    updated: None,
                    downloads: 0,
                })
        })
        .collect();
    next.set_appearance(s.theme);
    next.hide_nsfw = s.hide_nsfw;
    next.hide_crygup_tab = s.hide_crygup;
    let mut actual = snapshot(root, &next, ctx)?;
    actual.installed_grid = s.installed_grid;
    actual.online_grid = s.online_grid;
    // Check again after downloading. A newer revision must get its own review.
    if let Some(token) = token {
        let now: Account = auth::request("GET", "data", token, None)?;
        if account.steam != now.steam || account.backup.revision != now.backup.revision {
            return Err("Your account changed during download. Review the new copy.".into());
        }
    }
    persist(root, "before-account-sync.json", &old)?;
    deadlock::save(root, &next).map_err(|e| e.to_string())?;
    for f in folders {
        let _ = f.keep();
    }
    crate::theme::apply(ctx, &next);
    ctx.data_mut(|d| {
        d.insert_persisted(Id::new(("grid view", "installed")), s.installed_grid);
        d.insert_persisted(Id::new(("grid view", "online")), s.online_grid);
    });
    let result = persist(
        root,
        BASE,
        &Base {
            steam: account.steam.clone(),
            revision: account.backup.revision,
            device: digest(&actual),
        },
    );
    Ok(WorkUpdate::Done(
        Some(next),
        result
            .err()
            .unwrap_or_else(|| "Applied the account copy.".into()),
    ))
}
