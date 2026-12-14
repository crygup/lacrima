use super::*;
use serde_json::Value;
use std::{collections::BTreeMap, env};
mod hideout;

const DMM: &str = "dev.stormix.deadlock-mod-manager";
pub(super) const MANAGERS: [(&str, &str); 3] = [
    (
        "Deadlock Mod Manager",
        "Select the folder with state.json or the addons folder with .dmm.json.",
    ),
    (
        "Grimoire",
        "Select the folder with profiles.json or mod-metadata.json.",
    ),
    ("Hideout", "Select the Hideout data folder containing library.json."),
];

fn app_dirs(name: &str) -> impl Iterator<Item = PathBuf> + '_ {
    ["APPDATA", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(env::var_os)
        .map(move |p| PathBuf::from(p).join(name))
}
fn citadel(library: &Library) -> Option<PathBuf> {
    library
        .install
        .as_ref()?
        .join("game/citadel")
        .canonicalize()
        .ok()
}
fn has_metadata(id: usize, p: &Path) -> bool {
    if id == 0 {
        p.join("state.json").is_file()
    } else if id == 2 {
        p.join("library.json").is_file()
    } else {
        [
            "profiles.json",
            "mod-metadata.json",
            "mod-metadata.json.bak",
        ]
        .iter()
        .any(|n| p.join(n).is_file())
    }
}
fn children(base: &Path, rel: &str) -> Result<Vec<String>> {
    let dir = if rel.is_empty() {
        base.to_owned()
    } else {
        within(base, rel)?
    };
    let mut items = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?;
        if item.metadata()?.file_attributes() & 0x400 == 0 {
            items.push(item.file_name().to_string_lossy().into_owned());
        }
        if items.len() > 32768 {
            return Err("Too many files in one folder.".into());
        }
    }
    items.sort();
    Ok(items)
}

fn manifests(game: &Path) -> Vec<String> {
    std::iter::once(String::new())
        .chain(children(game, "addons").unwrap_or_default())
        .filter(|s| checked(game, &format!("{}/.dmm.json", dmm_dir(s, 1))).is_ok())
        .collect()
}

pub(super) fn detect(library: &Library) -> [Option<PathBuf>; MANAGERS.len()] {
    [
        app_dirs(DMM).find(|p| has_metadata(0, p)).or_else(|| {
            let game = citadel(library)?;
            (!manifests(&game).is_empty()).then(|| game.join("addons"))
        }),
        app_dirs("Grimoire").find(|p| has_metadata(1, p)),
        env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("gg.hideouthq.Hideout"))
            .filter(|p| has_metadata(2, p)),
    ]
}

fn json(base: &Path, rel: &str) -> Result<Value> {
    let file = match checked(base, rel) {
        Ok(path) => File::open(path)?,
        Err(e)
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            return Ok(Value::Null);
        }
        Err(e) => return Err(e),
    };
    // DMM may embed preview images in state.json.
    let max = 64 << 20;
    let mut bytes = vec![];
    file.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(format!("{rel} exceeds 64 MiB.").into());
    }
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
        .map_err(|e| format!("Cannot read {rel}. {e}").into())
}

fn string<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn object(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flat_map(|m| m.iter())
}
fn leaf(s: &str) -> bool {
    !s.is_empty() && !s.contains(['/', '\\', ':']) && !s.ends_with(['.', ' '])
}
fn index(name: &str) -> bool {
    let s = name.to_ascii_lowercase();
    s.strip_suffix(".vpk").is_some_and(|n| {
        !n.rsplit_once('_')
            .is_some_and(|(_, n)| n.len() == 3 && n.bytes().all(|b| b.is_ascii_digit()))
    })
}
fn slot(s: &str) -> Option<u64> {
    s.to_ascii_lowercase()
        .strip_prefix("pak")?
        .strip_suffix("_dir.vpk")?
        .parse()
        .ok()
}
fn state(enabled: bool) -> State {
    if enabled {
        State::Enabled
    } else {
        State::Disabled
    }
}
fn plan(name: &str) -> Plan {
    Plan {
        name: title(name),
        include: true,
        rows: vec![],
    }
}

pub(super) fn open(id: usize, path: &Path, library: &Library) -> Result<Preview> {
    let data = path.canonicalize()?;
    let game = citadel(library);
    let mut view = Preview {
        base: data.clone(),
        ..Preview::default()
    };
    if id == 0 {
        let manifest_only = !has_metadata(id, &data);
        let game = if manifest_only {
            if !data
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("addons"))
            {
                return Err(MANAGERS[id].1.into());
            }
            data.parent().map(Path::to_owned)
        } else {
            game
        };
        let mut stores = vec![data.clone()];
        let defaults: Vec<_> = app_dirs(DMM)
            .filter_map(|p| p.canonicalize().ok())
            .collect();
        if defaults.contains(&data) || (manifest_only && game == citadel(library)) {
            stores.extend(defaults.into_iter().filter(|dir| dir != &data));
        }
        dmm(&mut view, &data, game.as_deref(), &stores)?;
    } else if id == 2 {
        let game = game.ok_or("Set the Deadlock installation folder in Settings first.")?;
        hideout::preview(&mut view, &data, &game)?;
    } else {
        if !has_metadata(id, &data) {
            return Err(MANAGERS[id].1.into());
        }
        let game = game.ok_or("Set the Deadlock installation folder in Settings first.")?;
        let settings = json(&data, "settings.json")?;
        let recorded = string(
            &settings,
            if settings["devMode"] == true {
                "devDeadlockPath"
            } else {
                "deadlockPath"
            },
        );
        if !recorded.is_empty() {
            // Never open arbitrary paths from another app's settings.
            let expected = library
                .install
                .as_ref()
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if !recorded
                .replace('\\', "/")
                .trim_end_matches('/')
                .eq_ignore_ascii_case(expected.trim_start_matches("//?/").trim_end_matches('/'))
            {
                view.warnings.push("Grimoire lists a different Deadlock folder. Check the Deadlock installation in Settings.".into());
            }
        }
        grimoire(&mut view, &data, &game)?;
    }
    if view.plans.is_empty() {
        view.warnings.insert(
            0,
            "No usable mods found. Check the data folder and Deadlock installation.".into(),
        );
    }
    view.finish(library)
}

fn fingerprint(base: &Path, rel: &str) -> Result<String> {
    let mut f = File::open(checked(base, rel)?)?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}

// The game can reuse a slot between preview and import. Pin every part to its bytes.
fn add(view: &mut Preview, base: &Path, rel: &str, original: &str) -> Result<Option<usize>> {
    let idx = view.packages.len();
    if idx >= 32768 {
        return Err("Too many mod files.".into());
    }
    let e = Entry {
        key: String::new(),
        name: Some(original.into()),
        enabled: false,
        order: 0,
        origin: None,
        files: vec![Part {
            path: rel.into(),
            name: Some(original.into()),
            sha256: None,
            size: None,
            selected: None,
        }],
    };
    view.read_entry(base, &e)?;
    let Some(pkg) = view.packages.get_mut(idx) else {
        return Ok(None);
    };
    for (_, p) in &mut pkg.parts {
        p.sha256 = Some(fingerprint(base, &p.path)?);
    }
    Ok(Some(idx))
}

fn dmm_dir(folder: &str, shard: u64) -> String {
    let mut s = if shard <= 1 {
        "addons".into()
    } else {
        format!("addons{shard}")
    };
    if !folder.is_empty() {
        s.push('/');
        s.push_str(folder);
    }
    s
}

fn stored(base: &Path, dir: &str, depth: usize, out: &mut Vec<String>) -> Result<()> {
    if depth > 8 || out.len() > 8192 {
        return Err("Unexpected mod cache layout.".into());
    }
    for name in children(base, dir)? {
        let rel = format!("{dir}/{name}");
        let p = within(base, &rel)?;
        if p.is_dir() {
            stored(base, &rel, depth + 1, out)?;
        } else if index(&name) {
            out.push(rel);
        }
    }
    Ok(())
}

fn dmm(view: &mut Preview, data: &Path, game: Option<&Path>, stores: &[PathBuf]) -> Result<()> {
    let outer = json(data, "state.json")?;
    let inner = outer.get("local-config").unwrap_or(&outer);
    let parsed;
    let inner = if let Some(s) = inner.as_str() {
        parsed = serde_json::from_str::<Value>(s)?;
        &parsed
    } else {
        inner
    };
    let db = inner.get("state").unwrap_or(inner);
    let local: BTreeMap<_, _> = list(&db["localMods"])
        .iter()
        .map(|m| (string(m, "remoteId"), m))
        .collect();
    let mut groups = Vec::new();
    let mut folders = HashSet::new();
    for (id, p) in object(&db["profiles"]) {
        let folder = string(p, "folderName");
        if !folder.is_empty() && !leaf(folder) {
            view.warnings
                .push(format!("Skipped invalid profile folder for {}.", title(id)));
            continue;
        }
        folders.insert(folder.to_ascii_lowercase());
        groups.push((
            folder.to_owned(),
            p["name"].as_str().unwrap_or(id).to_owned(),
            p,
            id == string(db, "activeProfileId"),
        ));
    }
    if let Some(game) = game {
        for folder in manifests(game) {
            if folders.insert(folder.to_ascii_lowercase()) {
                let name = if folder.is_empty() {
                    "Default".into()
                } else {
                    folder.clone()
                };
                groups.push((folder, name, &Value::Null, false));
            }
        }
    }
    if groups.is_empty() {
        groups.push((String::new(), "Default".into(), db, true));
    }
    if groups.len() > 256 {
        return Err("Too many DMM profiles.".into());
    }
    groups.sort_by_key(|g| !g.3);
    let single = groups.len() == 1;
    let mut cache = HashMap::<String, Vec<usize>>::new();
    for (folder, name, p, active) in groups {
        let mut plan = plan(&name);
        let dir = dmm_dir(&folder, 1);
        let manifest = if let Some(game) = game {
            json(game, &format!("{dir}/.dmm.json"))?
        } else {
            Value::Null
        };
        if number(&manifest["version"]).is_some_and(|n| n > 3) {
            view.warnings.push(format!(
                "Skipped {name}. This DMM manifest version is unsupported."
            ));
            continue;
        }
        let mut meta: BTreeMap<_, _> = list(&p["mods"])
            .iter()
            .map(|m| (string(m, "remoteId"), m))
            .collect();
        for (id, _) in object(&p["enabledMods"]).chain(object(&manifest["mods"])) {
            meta.entry(id)
                .or_insert_with(|| local.get(id.as_str()).copied().unwrap_or(&Value::Null));
        }
        if meta.is_empty() && (single || active) {
            meta = local.clone();
        }
        let mut mods: Vec<_> = meta.into_iter().collect();
        mods.sort_by_key(|(id, m)| {
            let e = &manifest["mods"][*id];
            (
                number(&m["installOrder"])
                    .or_else(|| number(&e["order"]))
                    .unwrap_or(u64::MAX),
                number(&e["shard"]).unwrap_or(1),
                list(&e["currentVpks"])
                    .iter()
                    .filter_map(|n| slot(n.as_str()?))
                    .min()
                    .unwrap_or(u64::MAX),
            )
        });
        let mut claimed = HashSet::new();
        for (id, m) in mods {
            if !leaf(id) {
                view.warnings
                    .push(format!("Skipped an invalid mod ID in {name}."));
                continue;
            }
            let e = &manifest["mods"][id];
            let enabled = e["enabled"]
                .as_bool()
                .or_else(|| p["enabledMods"][id]["enabled"].as_bool())
                .or_else(|| m["enabled"].as_bool())
                .unwrap_or(false);
            let shard = number(&e["shard"]).unwrap_or(1);
            let label = title(string(m, "name"));
            let source = id.parse::<u64>().ok().filter(|v| *v != 0).map(banana);
            let start = plan.rows.len();
            let mut wanted: HashSet<String> = list(&m["installedFileTree"]["files"])
                .iter()
                .filter(|f| f["is_selected"] != false)
                .map(|f| string(f, "name").to_ascii_lowercase())
                .collect();
            let originals = list(&e["originalVpkNames"]);
            let (first, second) = if enabled {
                ("currentVpks", "disabledVpks")
            } else {
                ("disabledVpks", "currentVpks")
            };
            let entries = [&e[first], &e[second], &m["installedVpks"]]
                .into_iter()
                .map(list)
                .find(|a| !a.is_empty())
                .unwrap_or_default();
            let mut taken = HashSet::new();
            let mut missing = Vec::new();
            for (i, file) in entries.iter().enumerate() {
                let file = file.as_str().unwrap_or_default();
                if !leaf(file) {
                    view.warnings
                        .push(format!("Skipped an invalid path in {name}."));
                    continue;
                }
                if !index(file) {
                    continue;
                }
                let original = originals
                    .get(i)
                    .and_then(Value::as_str)
                    .filter(|s| leaf(s) && index(s))
                    .unwrap_or_else(|| file.strip_prefix(&format!("{id}_")).unwrap_or(file));
                let key = original.to_ascii_lowercase();
                wanted.insert(key.clone());
                let rel = format!(
                    "{}/{file}",
                    dmm_dir(&folder, if enabled { shard } else { 1 })
                );
                if let Some(game) = game
                    && checked(game, &rel).is_ok()
                {
                    if !claimed.insert(rel.to_ascii_lowercase()) {
                        view.warnings
                            .push(format!("Multiple mods claim {rel}. Review {name}."));
                        continue;
                    }
                    if let Some(n) = add(view, game, &rel, original)? {
                        let pkg = &mut view.packages[n];
                        if !label.is_empty() {
                            pkg.name = label.clone();
                        }
                        pkg.origin = source.clone();
                        taken.insert(key);
                        plan.rows.push((n, state(enabled)));
                        continue;
                    }
                }
                missing.push(key);
            }
            // DMM's store also contains alternate versions that were never mounted.
            if !cache.contains_key(id) {
                let mut available = vec![];
                for store in stores {
                    let dir = format!("mods/{id}/files");
                    if within(store, &dir).is_err() {
                        continue;
                    }
                    let mut found = vec![];
                    stored(store, &dir, 0, &mut found)?;
                    for f in found {
                        if let Some(n) = add(view, store, &f, f.rsplit('/').next().unwrap())? {
                            if !label.is_empty() {
                                view.packages[n].name = label.clone();
                            }
                            view.packages[n].origin = source.clone();
                            available.push(n);
                        }
                    }
                    if !available.is_empty() {
                        break;
                    }
                }
                cache.insert(id.into(), available);
            }
            let available = &cache[id];
            let live = &plan.rows[start..];
            let hashes: HashSet<_> = live
                .iter()
                .map(|(n, _)| view.packages[*n].parts[0].1.sha256.clone())
                .collect();
            let cached_only = live.is_empty();
            if wanted.is_empty() {
                wanted.extend(
                    originals
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_ascii_lowercase),
                );
            }
            for &n in available {
                let pkg = &view.packages[n];
                let key = pkg.filename.to_ascii_lowercase();
                if hashes.contains(&pkg.parts[0].1.sha256) {
                    continue;
                }
                if taken.contains(&key) {
                    view.warnings.push(format!(
                        "{} in {name} differs from the cached copy. Kept the installed file.",
                        pkg.filename
                    ));
                    continue;
                }
                let selected = enabled
                    && (missing.contains(&key)
                        || cached_only
                            && (wanted.contains(&key)
                                || wanted.is_empty() && available.len() == 1));
                plan.rows.push((n, state(selected)));
            }
            if plan.rows.len() == start {
                view.warnings.push(format!(
                    "{name} has no files for {}.",
                    if label.is_empty() { id } else { &label }
                ));
            } else if !missing.is_empty() || cached_only {
                view.warnings.push(format!(
                    "Some installed files for {} are missing from {name}. Review the cached versions.",
                    if label.is_empty() { id } else { &label }
                ));
            }
        }
        if !plan.rows.is_empty() {
            view.plans.push(plan);
        }
    }
    Ok(())
}

fn grimoire(view: &mut Preview, data: &Path, game: &Path) -> Result<()> {
    let profiles = json(data, "profiles.json")?;
    if !profiles.is_null() && !profiles.is_array() {
        return Err("Unknown Grimoire profile format.".into());
    }
    if list(&profiles).len() > 256 {
        return Err("Too many Grimoire profiles.".into());
    }
    let mut metadata = json(data, "mod-metadata.json")?;
    if metadata.is_null() {
        metadata = json(data, "mod-metadata.json.bak")?;
    }
    let by_name: HashMap<_, _> = object(&metadata)
        .map(|(k, m)| (k.replace('\\', "/").to_ascii_lowercase(), m))
        .collect();
    let by_hash: HashMap<_, _> = object(&metadata)
        .filter_map(|(_, m)| m["sha256"].as_str().map(|s| (s.to_ascii_lowercase(), m)))
        .collect();
    let mut installed = plan("Grimoire installed mods");
    let mut keys = HashMap::new();
    let mut hashes = HashMap::new();
    let mut ids = HashMap::<u64, Vec<usize>>::new();
    let mut globals = HashSet::new();
    let shared = checked(game, "addons/.dmm.json").is_ok();
    let dirs = ["grimoire".to_owned(), "addons".into()]
        .into_iter()
        .chain((1..10).map(|n| format!("addons{n}")))
        .chain(["addons/.disabled".into()]);
    for dir in dirs {
        if within(game, &dir).is_err() {
            continue;
        }
        let global = dir == "grimoire";
        let mut files = children(game, &dir)?;
        files.sort_by_key(|s| slot(s).unwrap_or(u64::MAX));
        for file in files {
            let num = slot(&file);
            if !index(&file) || (global && num.is_none_or(|n| n < 5)) {
                continue;
            }
            let rel = format!("{dir}/{file}");
            let key = if dir == "addons" || dir == "addons/.disabled" {
                file.to_ascii_lowercase()
            } else {
                rel.to_ascii_lowercase()
            };
            let named = by_name.get(&key).copied();
            let Some(idx) = add(view, game, &rel, &file)? else {
                continue;
            };
            let pkg = &mut view.packages[idx];
            let sha = pkg.parts[0].1.sha256.clone().unwrap();
            let matching = named
                .filter(|m| string(m, "sha256").eq_ignore_ascii_case(&sha))
                .or_else(|| by_hash.get(&sha).copied())
                .or_else(|| named.filter(|m| string(m, "sha256").is_empty()));
            if matching.is_none()
                && shared
                && dir.starts_with("addons")
                && dir != "addons/.disabled"
            {
                view.warnings.push(format!("Skipped {rel}. The shared folder has DMM files and no matching Grimoire record."));
                continue;
            }
            let meta = matching.unwrap_or(&Value::Null);
            if [
                "lockerCosmetics",
                "lockerSounds",
                "lockerColors",
                "lockerTrippySkins",
            ]
            .iter()
            .any(|k| meta.get(*k).is_some())
            {
                continue;
            }
            let stale = named.is_some() && matching.is_none();
            if stale {
                view.warnings.push(format!(
                    "The saved identity of {rel} no longer matches. Listed as a disabled local mod."
                ));
            }
            if let Some(name) = meta["modName"].as_str().filter(|s| !s.is_empty()) {
                pkg.name = title(name);
            }
            if let Some(orig) = meta["sourceFileName"]
                .as_str()
                .filter(|s| leaf(s) && index(s))
            {
                pkg.filename = title(orig);
            }
            if let Some(id) = number(&meta["gameBananaId"]).filter(|v| *v > 0) {
                ids.entry(id).or_default().push(idx);
                if !string(meta, "sourceSection").eq_ignore_ascii_case("sound") {
                    pkg.origin = Some(banana(id));
                }
            }
            if global {
                globals.insert(idx);
            }
            hashes.entry(sha).or_insert(idx);
            if !stale {
                // Duplicate slot names are ambiguous without an ID or hash.
                keys.entry(key)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(idx));
            }
            installed.rows.push((
                idx,
                state(!stale && dir != "addons/.disabled" && num.is_some()),
            ));
        }
    }
    for p in list(&profiles) {
        let mut plan = plan(string(p, "name"));
        let mut rows = vec![];
        let mut seen = HashSet::new();
        for (order, m) in list(&p["mods"]).iter().enumerate() {
            let hash = string(m, "sha256").to_ascii_lowercase();
            let id = number(&m["gameBananaId"]);
            let file = string(m, "fileName")
                .replace('\\', "/")
                .to_ascii_lowercase();
            let named = keys.get(&file).copied().flatten();
            let idx = if !hash.is_empty() {
                hashes.get(&hash).copied()
            } else if let Some(id) = id {
                ids.get(&id).and_then(|v| {
                    if v.len() == 1 {
                        Some(v[0])
                    } else {
                        named.filter(|idx| v.contains(idx))
                    }
                })
            } else {
                named
            };
            if let Some(n) = idx {
                if seen.insert(n) {
                    rows.push((
                        !globals.contains(&n),
                        number(&m["priority"]).unwrap_or(order as u64),
                        n,
                        state(m["enabled"] == true),
                    ));
                }
            } else {
                view.warnings.push(format!(
                    "{} has no exact match for {}.",
                    plan.name,
                    if file.is_empty() {
                        format!("mod {}", order + 1)
                    } else {
                        title(&file)
                    }
                ));
            }
        }
        rows.sort_by_key(|(local, priority, _, _)| (*local, *priority));
        plan.rows = rows.into_iter().map(|(_, _, idx, s)| (idx, s)).collect();
        if !plan.rows.is_empty() {
            view.plans.push(plan);
        }
    }
    if !installed.rows.is_empty() && !view.plans.iter().any(|p| p.rows == installed.rows) {
        view.plans.insert(0, installed);
    }
    Ok(())
}
