use crate::{
    App, Library, Profile, WorkUpdate, deadlock, online, profile,
    vpk::{self, Result},
};
use eframe::egui::{self, Context, RichText};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

const MANIFEST: &str = "mod-interchange.json";
mod native;
const LIMIT: u64 = 8 << 20;

#[derive(Deserialize)]
struct Bundle {
    format: String,
    version: u32,
    source: Option<serde_json::Value>,
    mods: Vec<serde_json::Value>,
    #[serde(default)]
    profiles: Vec<Group>,
    #[serde(default)]
    warnings: Vec<String>,
}

#[derive(Deserialize)]
struct Group {
    name: String,
    #[serde(default)]
    mods: Vec<Reference>,
}

#[derive(Deserialize)]
struct Reference {
    #[serde(rename = "modKey")]
    key: String,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    order: u32,
}

#[derive(Deserialize)]
struct Entry {
    key: String,
    name: Option<String>,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    order: u32,
    origin: Option<serde_json::Value>,
    files: Vec<Part>,
}

#[derive(Deserialize)]
struct Part {
    path: String,
    name: Option<String>,
    sha256: Option<String>,
    size: Option<u64>,
    selected: Option<bool>,
}

struct Package {
    base: PathBuf,
    name: String,
    filename: String,
    origin: Option<online::Origin>,
    selected: bool,
    size: u128,
    parts: Vec<(String, Part)>,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Enabled,
    Disabled,
    Skip,
}
impl State {
    fn label(self) -> &'static str {
        match self {
            Self::Enabled => "Enabled",
            Self::Disabled => "Disabled",
            Self::Skip => "Skip",
        }
    }
}

struct Plan {
    name: String,
    include: bool,
    rows: Vec<(usize, State)>,
}

#[derive(Default)]
pub(crate) struct Preview {
    found: Option<[Option<PathBuf>; native::MANAGERS.len()]>,
    base: PathBuf,
    plans: Vec<Plan>,
    packages: Vec<Package>,
    warnings: Vec<String>,
    error: Option<String>,
}

fn title(s: &str) -> String {
    s.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(180)
        .collect()
}

// Reject devices, streams and reparse points before opening a bundle member.
fn checked(base: &Path, rel: &str) -> Result<PathBuf> {
    let path = within(base, rel)?;
    if !path.is_file() {
        return Err("File is missing.".into());
    }
    Ok(path)
}

fn within(base: &Path, rel: &str) -> Result<PathBuf> {
    let mut path = base.to_owned();
    for segment in rel.split('/') {
        let stem = segment
            .split('.')
            .next()
            .unwrap()
            .trim_end()
            .to_ascii_uppercase();
        if segment.is_empty()
            || segment.ends_with(['.', ' '])
            || segment.contains(['\\', ':', '?', '*', '<', '>', '|', '"'])
            || segment.chars().any(char::is_control)
            || matches!(
                stem.as_str(),
                "AUX" | "CON" | "PRN" | "NUL" | "CONIN$" | "CONOUT$"
            )
            || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.chars().count() == 4)
        {
            return Err("Unsafe file path.".into());
        }
        path.push(segment);
        if fs::symlink_metadata(&path)?.file_attributes() & 0x400 != 0 {
            return Err("File links are not supported.".into());
        }
    }
    if !path.canonicalize()?.starts_with(base) {
        return Err("Path is outside the source folder.".into());
    }
    Ok(path)
}

fn origin(e: &Entry) -> Option<online::Origin> {
    let id: u64 = e.key.strip_prefix("gamebanana:mod:")?.parse().ok()?;
    let o = e.origin.as_ref()?;
    if id == 0
        || o["provider"] != "gamebanana"
        || o["submissionType"] != "mod"
        || o["submissionId"].as_str()? != id.to_string()
    {
        return None;
    }
    Some(banana(id))
}

fn banana(id: u64) -> online::Origin {
    online::Origin {
        site: online::Site::GameBanana,
        id: id.to_string(),
        gamebanana: Some(id),
        installed_at: None,
        package: None,
    }
}

impl Preview {
    pub(crate) fn open(path: &Path, library: &Library) -> Result<Self> {
        let base = if path.is_dir() {
            path
        } else {
            if !path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(MANIFEST))
            {
                return Err("Choose mod-interchange.json from a full export.".into());
            }
            path.parent().ok_or("Missing export folder.")?
        }
        .canonicalize()?;
        let mut bytes = Vec::new();
        let file = checked(&base, MANIFEST).map_err(|e| format!("Cannot open {MANIFEST}. {e}"))?;
        File::open(file)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err("Export manifest exceeds 8 MiB.".into());
        }
        let bundle: Bundle = serde_json::from_slice(&bytes)?;
        if bundle.format != "deadlock-mod-interchange" || bundle.version != 1 {
            return Err("Only Deadlock Mod Interchange version 1 is supported.".into());
        }
        if bundle.mods.len() > 8192 || bundle.profiles.len() > 256 {
            return Err("Too many mods or profiles.".into());
        }
        let mut view = Self {
            base: base.clone(),
            warnings: bundle.warnings,
            ..Self::default()
        };
        let mut refs = Vec::new();
        let mut map = HashMap::new();
        for (idx, raw) in bundle.mods.into_iter().enumerate() {
            let e: Entry = match serde_json::from_value(raw) {
                Ok(e) => e,
                Err(err) => {
                    view.warnings
                        .push(format!("Skipped mod {}. {err}", idx + 1));
                    continue;
                }
            };
            if e.key.trim().is_empty() || map.contains_key(&e.key) {
                return Err("Empty or duplicate mod key in export.".into());
            }
            let start = view.packages.len();
            view.read_entry(&base, &e)?;
            map.insert(e.key.clone(), start..view.packages.len());
            refs.push(Reference {
                key: e.key,
                enabled: e.enabled,
                order: e.order,
            });
        }
        let mut groups = bundle.profiles;
        if groups.is_empty() {
            let name = bundle
                .source
                .as_ref()
                .and_then(|v| v["profileName"].as_str())
                .unwrap_or("Imported profile");
            groups.push(Group {
                name: name.into(),
                mods: refs,
            });
        } else {
            let used: HashSet<_> = groups
                .iter()
                .flat_map(|p| p.mods.iter().map(|m| &m.key))
                .collect();
            refs.retain(|m| !used.contains(&m.key));
            if !refs.is_empty() {
                groups.push(Group {
                    name: "Other installed mods".into(),
                    mods: refs,
                });
            }
        }
        let mut total = 0;
        for mut group in groups {
            group.mods.sort_by_key(|m| m.order);
            let name = title(&group.name);
            let mut rows = Vec::new();
            let mut seen = HashSet::new();
            for m in &group.mods {
                if !seen.insert(&m.key) {
                    continue;
                }
                let Some(range) = map.get(&m.key) else {
                    view.warnings
                        .push(format!("{name} is missing {}.", title(&m.key)));
                    continue;
                };
                total += range.len();
                if total > 32768 {
                    return Err("Too many profile entries.".into());
                }
                for idx in range.clone() {
                    rows.push((
                        idx,
                        if m.enabled && view.packages[idx].selected {
                            State::Enabled
                        } else {
                            State::Disabled
                        },
                    ));
                }
            }
            if rows.is_empty() {
                view.warnings.push(format!("{name} has no usable mods."));
                continue;
            }
            view.plans.push(Plan {
                name,
                include: true,
                rows,
            });
        }
        view.finish(library)
    }

    fn finish(mut self, library: &Library) -> Result<Self> {
        if self.plans.len() > 257 || self.plans.iter().map(|p| p.rows.len()).sum::<usize>() > 32768
        {
            return Err("Too many profile entries.".into());
        }
        if let Some(install) = &library.install
            && let Err(e) = deadlock::check_import_launch(install)
        {
            self.warnings
                .insert(0, format!("{e} Import will leave Steam files unchanged."));
        }
        let mut names = library.clone();
        for plan in &mut self.plans {
            plan.name = profile::unique_name(&names, &title(&plan.name));
            names.profiles.push(Profile {
                pack_revisions: Default::default(),
                saved_modpacks: Default::default(),
                sounds: Default::default(),
                name: plan.name.clone(),
                graphics: Default::default(),
                autoexec: Default::default(),
                mods: vec![],
            });
        }
        Ok(self)
    }

    fn read_entry(&mut self, base: &Path, e: &Entry) -> Result<()> {
        if e.files.len() > 2048 {
            return Err("Too many files in one mod.".into());
        }
        let mut files = HashMap::new();
        for f in &e.files {
            if files.insert(f.path.to_ascii_lowercase(), f).is_some() {
                return Err("Duplicate file in mod.".into());
            }
        }
        let name = title(e.name.as_deref().unwrap_or(&e.key));
        if files.is_empty() {
            self.warnings.push(format!("{name} has no files."));
        }
        let source = origin(e);
        // Numbered parts can come before their index in the manifest.
        let mut used = HashSet::new();
        let mut valid = Vec::new();
        let mut errors = Vec::new();
        for f in &e.files {
            if used.contains(&f.path.to_ascii_lowercase()) {
                continue;
            }
            let result = (|| -> Result<Package> {
                if !f.path.to_ascii_lowercase().ends_with(".vpk") {
                    return Err("Expected a VPK file.".into());
                }
                let path = checked(base, &f.path)?;
                let parts = vpk::files(&path)?;
                let filename = f
                    .name
                    .as_deref()
                    .filter(|n| {
                        !n.contains(['/', '\\', ':']) && n.to_ascii_lowercase().ends_with(".vpk")
                    })
                    .unwrap_or(f.path.rsplit('/').next().unwrap());
                let mut package = Package {
                    base: base.to_owned(),
                    name: name.clone(),
                    filename: title(filename),
                    origin: source.clone(),
                    selected: f.selected.unwrap_or(true),
                    size: 0,
                    parts: Vec::new(),
                };
                for (file, suffix) in parts {
                    let rel = file
                        .strip_prefix(base)?
                        .to_str()
                        .ok_or("Invalid VPK path.")?
                        .replace('\\', "/");
                    let k = rel.to_ascii_lowercase();
                    if suffix != "_dir.vpk" {
                        used.insert(k.clone());
                    }
                    let actual = checked(base, &rel)?.metadata()?.len();
                    let spec = files.get(&k);
                    if let Some(expected) = spec.and_then(|p| p.size)
                        && actual != expected
                    {
                        return Err("File size does not match the export.".into());
                    }
                    let hash = spec.and_then(|p| p.sha256.clone());
                    if hash
                        .as_ref()
                        .is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
                    {
                        return Err("Invalid SHA-256 hash.".into());
                    }
                    package.size += actual as u128;
                    package.parts.push((
                        suffix,
                        Part {
                            path: rel,
                            size: Some(actual),
                            sha256: hash,
                            selected: None,
                            name: None,
                        },
                    ));
                }
                Ok(package)
            })();
            match result {
                Ok(pkg) => valid.push(pkg),
                Err(error) => errors.push((
                    f.path.to_ascii_lowercase(),
                    format!("Skipped {name} ({}). {error}", title(&f.path)),
                )),
            }
        }
        self.warnings.extend(
            errors
                .into_iter()
                .filter(|(key, _)| !used.contains(key))
                .map(|(_, msg)| msg),
        );
        valid.retain(|v| !used.contains(&v.parts[0].1.path.to_ascii_lowercase()));
        if valid.len() > 1 {
            for (i, p) in valid.iter_mut().enumerate() {
                p.name = format!("{name} ({})", i + 1);
            }
        }
        self.packages.extend(valid);
        Ok(())
    }

    fn install(&self, root: &Path, mut next: Library) -> Result<Library> {
        let mut folders = Vec::new();
        let mut buffer = vec![0u8; 256 * 1024];
        for plan in self.plans.iter().filter(|p| p.include) {
            let mut imported = Profile {
                pack_revisions: Default::default(),
                saved_modpacks: Default::default(),
                sounds: Default::default(),
                name: profile::unique_name(&next, &title(&plan.name)),
                graphics: Default::default(),
                autoexec: Default::default(),
                mods: vec![],
            };
            for &(i, state) in &plan.rows {
                if state == State::Skip {
                    continue;
                }
                let pkg = &self.packages[i];
                let dir = tempfile::Builder::new().prefix("mod-").tempdir_in(root)?;
                for (suffix, part) in &pkg.parts {
                    let result = (|| -> Result<()> {
                        let input = File::open(checked(&pkg.base, &part.path)?)?;
                        let size = part.size.unwrap();
                        if input.metadata()?.len() != size {
                            return Err("The file size changed.".into());
                        }
                        let mut input = input.take(size);
                        let mut output = File::create_new(dir.path().join(format!("pak{suffix}")))?;
                        let mut hash = Sha256::new();
                        while input.limit() != 0 {
                            let n = input.read(&mut buffer)?;
                            if n == 0 {
                                return Err("Incomplete file.".into());
                            }
                            output.write_all(&buffer[..n])?;
                            if part.sha256.is_some() {
                                hash.update(&buffer[..n]);
                            }
                        }
                        if let Some(expected) = &part.sha256
                            && !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(expected)
                        {
                            return Err("File hash does not match the export.".into());
                        }
                        Ok(())
                    })();
                    result.map_err(|e| format!("{} ({}). {e}", pkg.name, title(&part.path)))?;
                }
                let verified = vpk::files(&dir.path().join("pak_dir.vpk"))?;
                if verified
                    .iter()
                    .map(|(_, s)| s)
                    .ne(pkg.parts.iter().map(|(s, _)| s))
                {
                    return Err(format!("{} changed during import.", pkg.name).into());
                }
                if !deadlock::available_package(pkg.origin.as_ref(), &pkg.filename) { continue; }
                imported.mods.push(deadlock::Mod {
                    modpacks: Vec::new(),
                    folder: dir
                        .path()
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    name: pkg.name.clone(),
                    filename: pkg.filename.clone(),
                    enabled: state == State::Enabled,
                    origin: pkg.origin.clone(),
                });
                folders.push(dir);
            }
            if !imported.mods.is_empty() {
                next.profiles.push(imported);
            }
        }
        if folders.is_empty() {
            return Err("Choose at least one mod.".into());
        }
        deadlock::save(root, &next)?;
        for folder in folders {
            let _ = folder.keep();
        }
        Ok(next)
    }
}

enum Source {
    Manager(usize, Option<PathBuf>),
    Folder,
    Manifest,
}

impl Source {
    fn preview(self, library: &Library) -> Option<Result<Preview>> {
        let dialog = rfd::FileDialog::new();
        let file = match self {
            Self::Manager(id, path) => {
                let path = path.or_else(|| {
                    dialog
                        .set_title(format!("Choose the {} data folder", native::MANAGERS[id].0))
                        .pick_folder()
                })?;
                return Some(native::open(id, &path, library));
            }
            Self::Folder => dialog.set_title("Choose an export folder").pick_folder()?,
            Self::Manifest => dialog
                .set_title("Choose mod-interchange.json")
                .add_filter("Mod export", &["json"])
                .pick_file()?,
        };
        Some(Preview::open(&file, library))
    }
}

fn sources(ui: &mut egui::Ui, found: &[Option<PathBuf>; native::MANAGERS.len()]) -> Option<Source> {
    let mut pick = None;
    let c = crate::colors(ui);
    ui.add_space(4.);
    let export = (
        "Saved export",
        "Select an export with mod-interchange.json and its files folder.",
    );
    for (id, (name, requirements)) in native::MANAGERS.iter().chain([&export]).enumerate() {
        let manager = found.get(id);
        let path = manager.and_then(Option::as_ref);
        egui::Frame::new()
            .fill(c.base)
            .stroke(egui::Stroke::new(1.0_f32, c.line))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 5.;
                let title = RichText::new(*name).size(16.).strong();
                let stacked = ui.available_width() < 350.;
                if stacked {
                    ui.add(egui::Label::new(title.clone()).wrap());
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    ui.spacing_mut().interact_size.y = 32.;
                    if !stacked {
                        let w = ui.available_width() - if manager.is_some() { 168. } else { 236. };
                        ui.allocate_ui_with_layout(
                            egui::vec2(w, 32.),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_width(w);
                                ui.label(title);
                            },
                        );
                    }
                    if manager.is_none() {
                        for (label, source) in [
                            ("Choose folder", Source::Folder),
                            ("Choose file", Source::Manifest),
                        ] {
                            if ui
                                .add_sized([110., 32.], egui::Button::new(label))
                                .clicked()
                            {
                                pick = Some(source);
                            }
                        }
                    } else if let Some(path) = path {
                        if ui
                            .add_sized([76., 32.], egui::Button::new("Locate"))
                            .on_hover_text("Select another data folder")
                            .clicked()
                        {
                            pick = Some(Source::Manager(id, None));
                        }
                        if ui
                            .add_sized([76., 32.], crate::primary(ui, "Preview"))
                            .clicked()
                        {
                            pick = Some(Source::Manager(id, Some(path.clone())));
                        }
                    } else {
                        ui.add_sized(
                            [76., 32.],
                            egui::Label::new(RichText::new("Not found").color(c.muted)),
                        );
                        if ui
                            .add_sized([76., 32.], egui::Button::new("Locate"))
                            .clicked()
                        {
                            pick = Some(Source::Manager(id, None));
                        }
                    }
                });
                if let Some(path) = path {
                    let path = path.to_string_lossy().replace('/', "\\");
                    let path = path.trim_start_matches(r"\\?\");
                    ui.add(egui::Label::new(RichText::new(path).color(c.muted)).truncate())
                        .on_hover_text(path);
                } else {
                    ui.add(egui::Label::new(RichText::new(*requirements).color(c.muted)).wrap());
                }
            });
    }
    pick
}

impl App {
    pub(crate) fn migration_dialog(&mut self, ctx: &Context) {
        let Some(mut view) = self.migration.take() else {
            return;
        };
        if view.base.as_os_str().is_empty() && view.found.is_none() {
            let library = self.library.clone();
            self.start(ctx, move || {
                view.found = Some(native::detect(&library));
                Ok(WorkUpdate::Migration(view))
            });
            return;
        }
        let mut pick = None;
        let mut submit = false;
        let dialog = crate::profile_modal(ctx, "migration").show(ctx, |ui| {
            crate::profile_modal_size(ui);
            ui.spacing_mut().item_spacing.y = 8.;
            ui.heading("Import from another manager");
            let loaded = !view.base.as_os_str().is_empty();
            let mut count = 0;
            let mut bytes = 0u128;
            crate::scroll::show(egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 205.).max(90.))
                , ui, |ui| {
                    if let Some(e) = &view.error {
                        ui.add(
                            egui::Label::new(RichText::new(e).color(crate::colors(ui).error))
                                .wrap(),
                        );
                    }
                    if !loaded {
                        pick = sources(ui, view.found.as_ref().unwrap());
                        return;
                    }
                    ui.label("Choose profiles to copy. You can rename them and review each mod.");
                    ui.label("Your current profile and the original files stay unchanged.");
                    if !view.warnings.is_empty() {
                        egui::CollapsingHeader::new(format!(
                            "Import warnings ({})",
                            view.warnings.len()
                        ))
                        .default_open(true)
                        .show(ui, |ui| {
                            if view.warnings.len() > 100 {
                                ui.label("Showing the first 100 warnings.");
                            }
                            for issue in view.warnings.iter().take(100) {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(issue.chars().take(500).collect::<String>())
                                            .color(crate::colors(ui).error),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                    }
                    for (id, plan) in view.plans.iter_mut().enumerate() {
                        ui.push_id(id, |ui| {
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut plan.include, "Import");
                                crate::text_field(
                                    ui,
                                    [ui.available_width(), 28.],
                                    egui::TextEdit::singleline(&mut plan.name)
                                        .char_limit(180)
                                        .hint_text("Imported profile"),
                                );
                            });
                            let active = plan
                                .rows
                                .iter()
                                .filter(|(_, s)| *s == State::Enabled)
                                .count();
                            let disabled = plan
                                .rows
                                .iter()
                                .filter(|(_, s)| *s == State::Disabled)
                                .count();
                            ui.add_enabled_ui(plan.include, |ui| {
                                egui::CollapsingHeader::new(format!(
                                    "Review mods   ({active} enabled, {disabled} disabled)"
                                ))
                                .id_salt("mods")
                                .show(ui, |ui| {
                                    for (idx, state) in &mut plan.rows {
                                        let pkg = &view.packages[*idx];
                                        ui.horizontal(|ui| {
                                            crate::dropdown::Dropdown::from_id_salt(*idx)
                                                .width(98.)
                                                .selected_text(state.label())
                                                .show_ui(ui, |ui| {
                                                    for item in [
                                                        State::Enabled,
                                                        State::Disabled,
                                                        State::Skip,
                                                    ] {
                                                        ui.selectable_value(
                                                            state,
                                                            item,
                                                            item.label(),
                                                        );
                                                    }
                                                });
                                            ui.vertical(|ui| {
                                                ui.add(egui::Label::new(&pkg.name).truncate())
                                                    .on_hover_text(&pkg.name);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&pkg.filename)
                                                            .color(crate::colors(ui).muted),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&pkg.parts[0].1.path);
                                            });
                                        });
                                    }
                                });
                            });
                            if plan.include && plan.rows.iter().any(|(_, s)| *s != State::Skip) {
                                count += 1;
                                for (idx, _) in plan.rows.iter().filter(|(_, s)| *s != State::Skip)
                                {
                                    bytes += view.packages[*idx].size;
                                }
                            }
                        });
                    }
                });
            if loaded {
                ui.label(format!(
                    "Profiles selected   {count}      Disk space   {:.1} MiB",
                    bytes as f64 / 1048576.
                ));
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if loaded {
                    submit = ui
                        .add_enabled(count > 0, crate::primary(ui, "Import selected"))
                        .clicked();
                    if ui.button("Back").clicked() {
                        view = Preview::default();
                    }
                }
                ui.button("Close").clicked()
            })
            .inner
        });
        if let Some(source) = pick {
            let library = self.library.clone();
            self.start(ctx, move || {
                if let Some(result) = source.preview(&library) {
                    match result {
                        Ok(next) => view = next,
                        Err(error) => view.error = Some(error.to_string()),
                    }
                }
                Ok(WorkUpdate::Migration(view))
            });
        } else if submit {
            let root = self.root.clone();
            let library = self.library.clone();
            self.start(ctx, move || {
                let prior = library.profiles.len();
                match view.install(&root, library) {
                    Ok(next) => {
                        let n = next.profiles.len() - prior;
                        let message = if n == 1 {
                            format!("Imported {}.", next.profiles[prior].name)
                        } else {
                            format!("Imported {n} profiles.")
                        };
                        Ok(WorkUpdate::Done(Some(next), message))
                    }
                    Err(e) => {
                        view.error = Some(format!("No profiles imported. {e}"));
                        Ok(WorkUpdate::Migration(view))
                    }
                }
            });
        } else if !dialog.inner && !dialog.should_close() {
            self.migration = Some(view);
        }
    }
}
