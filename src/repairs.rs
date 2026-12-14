use crate::{
    deadlock::{Mod, mod_folder},
    vpk::{self, Result},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

mod native;
const ENGINE: &str = "native-2";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    engine: String,
    build: String,
    parts: Vec<(String, u64, u128)>,
}

fn stamp(folder: &Path, game: &Path) -> Result<Stamp> {
    let build = fs::read_to_string(game.join("game/citadel/steam.inf"))?;
    let mut parts = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("pak_") && name.ends_with(".vpk") {
            let m = entry.metadata()?;
            parts.push((
                name,
                m.len(),
                m.modified()?
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_nanos(),
            ));
        }
    }
    parts.sort();
    Ok(Stamp {
        engine: ENGINE.into(),
        build,
        parts,
    })
}

#[derive(Serialize, Deserialize)]
struct Check {
    stamp: Stamp,
    paths: Vec<String>,
    #[serde(default)]
    unresolved: Vec<String>,
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_reader(fs::File::open(path).ok()?).ok()
}
fn write<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    serde_json::to_writer(&mut file, value)?;
    file.flush()?;
    file.persist(path)?;
    Ok(())
}
type Owners<'a> = BTreeMap<String, Vec<(&'a str, u32)>>;

fn compatible(check: &Check, folder: &str, owners: &Owners<'_>) -> bool {
    !check.paths.is_empty()
        && check.paths.iter().all(|p| {
            owners
                .get(p)
                .is_none_or(|ids| ids.iter().all(|(id, _)| *id == folder))
        })
}
fn owners<'a>(
    root: &Path,
    mods: &'a [Mod],
    mut review: Option<&mut FileReview>,
) -> Result<Owners<'a>> {
    let mut owners = Owners::new();
    for (i, m) in mods.iter().enumerate().filter(|(_, m)| m.available()) {
        if !m.enabled && review.is_none() {
            continue;
        }
        let input = mod_folder(root, m)?.join("pak_dir.vpk");
        let entries = match vpk::entries(&input) {
            Ok(entries) => entries,
            Err(e) => {
                let Some(r) = &mut review else {
                    return Err(format!("{}: {e}", m.name).into());
                };
                r.broken.insert(
                    i,
                    if input.try_exists().is_ok_and(|v| !v) {
                        "The mod file is missing.".into()
                    } else {
                        e.to_string()
                    },
                );
                continue;
            }
        };
        if !m.enabled {
            continue;
        }
        for (path, crc) in entries {
            owners.entry(path).or_default().push((&m.folder, crc));
        }
    }
    if let Some(r) = review {
        let ids: BTreeMap<_, _> = mods
            .iter()
            .enumerate()
            .map(|(i, m)| (m.folder.as_str(), i))
            .collect();
        for (path, items) in &owners {
            if items.len() < 2 || path == "deadlock_local/settings.json" || path == "readme.txt" {
                continue;
            }
            for (n, (a, crc)) in items.iter().enumerate() {
                for (b, other) in &items[n + 1..] {
                    if crc != other {
                        r.overlaps
                            .entry((ids[a], ids[b]))
                            .or_default()
                            .push(path.clone());
                    }
                }
            }
        }
    }
    Ok(owners)
}

fn usable(check: &Check, key: &Stamp, m: &Mod, folder: &Path, owners: &Owners<'_>) -> bool {
    // Existing repairs from the old manager still work on the same build and package.
    check.stamp.build == key.build
        && check.stamp.parts == key.parts
        && compatible(check, &m.folder, owners)
        && vpk::files(&folder.join("repair/pak_dir.vpk")).is_ok()
}

pub fn launch_files(root: &Path, game: &Path, mods: &[Mod]) -> Result<BTreeMap<String, PathBuf>> {
    let mut result = BTreeMap::new();
    let mut paths = None;
    for m in mods.iter().filter(|m| m.enabled) {
        let folder = mod_folder(root, m)?;
        let Some(active) = read::<Check>(&folder.join("active-repair.json")) else {
            continue;
        };
        if paths.is_none() {
            paths = Some(owners(root, mods, None)?);
        }
        if usable(
            &active,
            &stamp(&folder, game)?,
            m,
            &folder,
            paths.as_ref().unwrap(),
        ) {
            result.insert(m.folder.clone(), folder.join("repair/pak_dir.vpk"));
        }
    }
    Ok(result)
}

fn apply(root: &Path, game: &Path, mods: &[Mod], m: &Mod) -> Result<()> {
    let folder = mod_folder(root, m)?;
    let marker = folder.join("active-repair.json");
    if marker.try_exists()? {
        return Err("Undo the previous repair first.".into());
    }
    let before = stamp(&folder, game)?;
    let work = tempfile::Builder::new()
        .prefix("repair-")
        .tempdir_in(&folder)?;
    let output = work.path().join("pak_dir.vpk");
    let (paths, unresolved) = native::Stock::default().run(&folder, game, Some(&output))?;
    let check = Check {
        stamp: before,
        paths,
        unresolved,
    };
    if !check.unresolved.is_empty()
        || !compatible(&check, &m.folder, &owners(root, mods, None)?)
        || check.stamp != stamp(&folder, game)?
    {
        return Err("No safe repair is available. Check the mod and the game files again.".into());
    }
    let mut original = vpk::entries(&folder.join("pak_dir.vpk"))?;
    let mut fixed = vpk::entries(&output)?;
    for path in &check.paths {
        if original.remove(path).is_none() || fixed.remove(path).is_none() {
            return Err("The repaired mod is missing a file.".into());
        }
    }
    if original != fixed {
        return Err("The repair changed an unrelated file. The original is still selected.".into());
    }
    let dest = folder.join("repair");
    if dest.exists() {
        fs::remove_dir_all(&dest)?;
    }
    fs::rename(work.path(), dest)?;
    write(&marker, &check)
}

pub enum Action {
    Repair(Mod),
    Undo(Mod),
}

impl crate::App {
    pub(super) fn repair_mod(&mut self, ctx: &eframe::egui::Context, action: Action) {
        let root = self.root.clone();
        let mods = self.library.profile().mods.clone();
        let game = self.library.install.clone().unwrap_or_default();
        self.start(ctx, move || {
            let message = match action {
                Action::Repair(m) => {
                    apply(&root, &game, &mods, &m).map_err(|e| e.to_string())?;
                    "Repair applied. Restart modded Deadlock to use it."
                }
                Action::Undo(m) => {
                    rollback(&mod_folder(&root, &m).map_err(|e| e.to_string())?)
                        .map_err(|e| e.to_string())?;
                    "Repair undone. The next launch uses the original mod."
                }
            };
            Ok(crate::WorkUpdate::Done(None, message.into()))
        });
    }
}

fn rollback(folder: &Path) -> Result<()> {
    fs::remove_file(folder.join("active-repair.json"))?;
    // A running game may still hold the copy. Without the marker it won't load again.
    let _ = fs::remove_dir_all(folder.join("repair"));
    Ok(())
}

#[derive(Default)]
pub struct FileReview {
    pub broken: BTreeMap<usize, String>,
    pub overlaps: BTreeMap<(usize, usize), Vec<String>>,
}

pub(crate) fn file_review(root: &Path, mods: &[Mod]) -> Result<FileReview> {
    let mut review = FileReview::default();
    owners(root, mods, Some(&mut review))?;
    Ok(review)
}

enum State {
    Available(Vec<String>),
    Repaired(bool),
    Review(String),
}

#[derive(Default)]
struct Findings {
    files: FileReview,
    states: BTreeMap<String, State>,
    errors: Vec<String>,
}

fn scan(root: &Path, game: &Path, mods: &[Mod]) -> Result<Findings> {
    let mut findings = Findings::default();
    let owners = owners(root, mods, Some(&mut findings.files))?;
    let complete = !findings.files.broken.keys().any(|&i| mods[i].enabled);
    let installed = game.join("game/citadel/steam.inf").is_file() && !game.as_os_str().is_empty();
    let mut stock = native::Stock::default();
    for (i, m) in mods.iter().enumerate().filter(|(_, m)| m.available()) {
        let folder = mod_folder(root, m)?;
        let broken = findings.files.broken.get(&i);
        if let Some(error) = broken {
            findings.errors.push(format!("{}: {error}", m.name));
        }
        let marker = folder.join("active-repair.json");
        if marker.is_file() {
            let usable = installed
                && broken.is_none()
                && read::<Check>(&marker)
                    .zip(stamp(&folder, game).ok())
                    .is_some_and(|(c, k)| usable(&c, &k, m, &folder, &owners));
            findings
                .states
                .insert(m.folder.clone(), State::Repaired(usable));
            continue;
        }
        if broken.is_some() || !installed {
            continue;
        }
        let result = (|| -> Result<Check> {
            let key = stamp(&folder, game)?;
            let cache = folder.join("repair-check.json");
            if let Some(c) = read::<Check>(&cache).filter(|c| c.stamp == key) {
                return Ok(c);
            }
            let (paths, unresolved) = stock.run(&folder, game, None)?;
            let c = Check {
                stamp: key,
                paths,
                unresolved,
            };
            write(&cache, &c)?;
            Ok(c)
        })();
        let state = match result {
            Err(e) => {
                findings.errors.push(format!("{}: {e}", m.name));
                State::Review(format!("Could not check this mod. {e}"))
            }
            Ok(check) if !check.unresolved.is_empty() => State::Review(format!(
                "The game updated a file this mod replaces. Check for a mod update or test it in game.\n\n{}",
                path_list(&check.unresolved)
            )),
            Ok(check) if check.paths.is_empty() => continue,
            Ok(_) if !complete => State::Review(
                "Fix or disable mods with missing files before you repair this mod.".into(),
            ),
            Ok(check) if !compatible(&check, &m.folder, &owners) => State::Review(
                "Another enabled mod replaces a file this repair needs. Check Review mods first."
                    .into(),
            ),
            Ok(check) => State::Available(check.paths),
        };
        findings.states.insert(m.folder.clone(), state);
    }
    Ok(findings)
}

fn path_list(paths: &[String]) -> String {
    let mut list = paths[..paths.len().min(6)].join("\n");
    if paths.len() > 6 {
        list.push_str(&format!("\n{} more files", paths.len() - 6));
    }
    list
}

#[derive(Default)]
pub struct Checks {
    key: Option<(PathBuf, Vec<(String, bool)>, String)>,
    pending: Option<mpsc::Receiver<Result<Findings>>>,
    found: Findings,
    last: Option<Instant>,
}
impl Checks {
    pub fn files(&self) -> &FileReview {
        &self.found.files
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some() || self.key.is_none()
    }
    pub fn has_control(&self, item: &Mod) -> bool {
        self.found.states.contains_key(&item.folder)
    }

    pub fn review_reason(&self, item: &Mod) -> Option<&str> {
        match self.found.states.get(&item.folder)? {
            State::Review(reason) => Some(reason),
            _ => None,
        }
    }

    pub fn issue(&self, item: &Mod) -> Option<&str> {
        match self.found.states.get(&item.folder)? {
            State::Available(_) => Some("Repair available"),
            State::Repaired(false) => Some("Repair inactive"),
            State::Review(_) => Some("Check compatibility"),
            State::Repaired(true) => None,
        }
    }

    pub fn control(&self, ui: &mut eframe::egui::Ui, item: &Mod, busy: bool) -> Option<Action> {
        use eframe::egui::Button;
        match self.found.states.get(&item.folder)? {
            State::Available(paths) => ui
                .add_enabled(!busy, Button::new("Repair"))
                .on_hover_ui(|ui| {
                    ui.label("Apply game changes to a local copy. You can undo this repair.");
                    ui.label(path_list(paths));
                })
                .clicked()
                .then(|| Action::Repair(item.clone())),
            State::Repaired(valid) => {
                let text = if *valid {
                    "Repaired. Use the original file on the next modded launch."
                } else {
                    "Repair inactive. The game, files or enabled mods changed. Undo to check again."
                };
                let title = if *valid {
                    "Undo Repair"
                } else {
                    "Undo Repair *"
                };
                ui.add_enabled(!busy, Button::new(title))
                    .on_hover_text(text)
                    .clicked()
                    .then(|| Action::Undo(item.clone()))
            }
            State::Review(reason) => {
                let response = ui.button("Check mod").on_hover_text("Show repair details");
                crate::dropdown::menu(&response).width(310.0).show(|ui| {
                    ui.add(eframe::egui::Label::new(reason).wrap());
                });
                None
            }
        }
    }

    pub fn poll(&mut self, root: &Path, game: &Path, mods: &[Mod], ctx: &eframe::egui::Context) {
        let changed = self.key.as_ref().is_none_or(|(g, f, _)| {
            g != game
                || f.len() != mods.len()
                || f.iter()
                    .zip(mods)
                    .any(|((id, on), m)| id != &m.folder || *on != m.enabled)
        });
        if changed
            || self
                .last
                .is_none_or(|t| t.elapsed() > Duration::from_secs(15))
        {
            self.last = Some(Instant::now());
            let build = fs::read_to_string(game.join("game/citadel/steam.inf")).unwrap_or_default();
            let folders = mods.iter().map(|m| (m.folder.clone(), m.enabled)).collect();
            let key = (game.to_owned(), folders, build);
            if self.key.as_ref() != Some(&key) {
                self.key = Some(key);
                self.found = Findings::default();
                let (tx, rx) = mpsc::channel();
                self.pending = Some(rx);
                let (r, g, mods, ctx) =
                    (root.to_owned(), game.to_owned(), mods.to_vec(), ctx.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(scan(&r, &g, &mods));
                    ctx.request_repaint();
                });
            }
        }
        if let Some(rx) = &self.pending
            && let Ok(result) = rx.try_recv()
        {
            self.found = result.unwrap_or_else(|e| Findings {
                errors: vec![format!("Compatibility check: {e}")],
                ..Default::default()
            });
            let _ = fs::write(
                root.join("compatibility-check.log"),
                self.found.errors.join("\n"),
            );
            self.pending = None;
        }
    }
}
