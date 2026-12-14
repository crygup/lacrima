use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u32,
    pending: Option<Value>,
    records: Vec<Record>,
    profiles: Book,
}

#[derive(Deserialize)]
struct Book {
    profiles: Vec<HideoutProfile>,
}

#[derive(Deserialize)]
struct HideoutProfile {
    name: String,
    enabled: HashSet<String>,
    orders: Vec<Order>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Order {
    game_root: String,
    ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    install_id: String,
    game_root: String,
    title: String,
    placement: Placement,
    sets: Vec<Set>,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Placement {
    On { first: u32 },
    Off,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Set {
    submission_kind: Option<String>,
    submission_id: Option<u64>,
    file_id: Option<u64>,
    file_md5: Option<String>,
    component_key: String,
    local_id: Option<String>,
    variant: Option<String>,
    files: Vec<Image>,
    #[serde(default)]
    edits: Option<Vec<Image>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Image {
    part: String,
    size_bytes: u64,
    sha256: String,
}

fn short_hash(input: &str) -> String {
    format!("{:x}", Sha256::digest(input.as_bytes()))[..12].to_owned()
}

impl Set {
    fn source(&self) -> Option<online::Origin> {
        let id = self.submission_id.filter(|&n| n > 0)?;
        let mut origin = match self.submission_kind.as_deref()? {
            "Mod" => banana(id),
            "Sound" => online::Origin {
                site: online::Site::DeadlockMods,
                id: format!("sound_{id}"),
                gamebanana: None,
                installed_at: None,
                package: None,
            },
            _ => return None,
        };
        // Only a downloaded archive has a known package path for an update.
        if self.file_id.is_some()
            && self.local_id.is_none()
            && self.component_key.to_ascii_lowercase().ends_with(".vpk")
        {
            origin.package = Some(self.component_key.clone());
        }
        Some(origin)
    }

    fn stem(&self, record: &Record, index: usize) -> Result<String> {
        match record.placement {
            Placement::On { first } => {
                if !(1..=990).contains(&first) || index >= 99 {
                    return Err("Invalid Hideout load slot.".into());
                }
                let slot = first + index as u32 - 1;
                if slot / 99 != (first - 1) / 99 {
                    return Err("Mod crosses a Hideout folder boundary.".into());
                }
                let folder = if slot < 99 {
                    "addons".into()
                } else {
                    format!("hideout_addons{}", 1 + slot / 99)
                };
                Ok(format!("{folder}/pak{:02}", 1 + slot % 99))
            }
            Placement::Off => {
                let (folder_id, source) = if let Some(id) = &self.local_id {
                    if id.is_empty()
                        || !id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    {
                        return Err("Invalid Hideout local ID.".into());
                    }
                    (format!("local-{id}"), format!("local/{id}"))
                } else {
                    let kind = match self.submission_kind.as_deref() {
                        Some("Mod") => "mod",
                        Some("Sound") => "sound",
                        _ => return Err("Unknown Hideout source.".into()),
                    };
                    let id = self.submission_id.ok_or("Missing Hideout submission ID.")?;
                    let file = self.file_id.ok_or("Missing Hideout file ID.")?;
                    (
                        format!("{kind}-{id}"),
                        format!("remote/{file}/{}", self.file_md5.as_deref().unwrap_or("")),
                    )
                };
                let key = short_hash(&format!("{source}\n{}", self.component_key));
                let stem = short_hash(&format!("{}\n{key}", record.install_id));
                Ok(format!("hideout_off/{folder_id}/set-{stem}"))
            }
        }
    }

    fn package(&self, record: &Record, index: usize, game: &Path) -> Result<Package> {
        let stem = self.stem(record, index)?;
        let index_path = checked(game, &format!("{stem}_dir.vpk"))?;
        let actual = vpk::files(&index_path)?;
        if self.files.len() != actual.len() {
            return Err("The VPK parts differ from the Hideout record.".into());
        }
        let mut parts = Vec::new();
        let mut size = 0;
        for (_, suffix) in actual {
            let part = suffix.trim_start_matches('_').trim_end_matches(".vpk");
            let original = self
                .files
                .iter()
                .find(|f| f.part == part)
                .ok_or("Unlisted VPK part.")?;
            let expected = self
                .edits
                .iter()
                .flatten()
                .find(|f| f.part == part)
                .unwrap_or(original);
            let path = format!("{stem}{suffix}");
            if checked(game, &path)?.metadata()?.len() != expected.size_bytes
                || fingerprint(game, &path)? != expected.sha256
            {
                return Err("The files differ from the Hideout record.".into());
            }
            size += u128::from(expected.size_bytes);
            parts.push((
                suffix,
                Part {
                    path,
                    size: Some(expected.size_bytes),
                    sha256: Some(expected.sha256.clone()),
                    name: None,
                    selected: None,
                },
            ));
        }
        let file = self.component_key.rsplit(['/', '\\']).next().unwrap_or("");
        let filename = if file.to_ascii_lowercase().ends_with(".vpk") && leaf(file) {
            title(file)
        } else {
            "mod.vpk".to_owned()
        };
        let name = if record.sets.len() > 1 {
            format!(
                "{} ({})",
                record.title,
                self.variant
                    .as_deref()
                    .filter(|v| !v.is_empty())
                    .unwrap_or(&filename)
            )
        } else {
            record.title.clone()
        };
        Ok(Package {
            base: game.to_owned(),
            name: title(&name),
            filename,
            origin: self.source(),
            selected: true,
            size,
            parts,
        })
    }
}

fn normalized(path: &str) -> String {
    path.replace('\\', "/")
        .trim_start_matches("//?/")
        .trim_end_matches('/')
        .to_lowercase()
}

pub(super) fn preview(view: &mut Preview, data: &Path, game: &Path) -> Result<()> {
    let file = File::open(checked(data, "library.json")?)?;
    if file.metadata()?.len() > LIMIT {
        return Err("Hideout library exceeds 8 MiB.".into());
    }
    let mut raw = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > LIMIT {
        return Err("Hideout library exceeds 8 MiB.".into());
    }
    let manifest: Manifest = serde_json::from_slice(&raw)
        .map_err(|e| format!("Cannot read the Hideout library. {e}"))?;
    if manifest.schema_version != 13 {
        return Err(format!(
            "Unsupported Hideout library version {}.",
            manifest.schema_version
        )
        .into());
    }
    if manifest.pending.is_some() {
        return Err("Finish the pending change in Hideout before importing.".into());
    }
    if manifest.records.len() > 4096 || manifest.profiles.profiles.len() > 256 {
        return Err("Too many Hideout profiles or mods.".into());
    }
    let install = game
        .parent()
        .and_then(Path::parent)
        .ok_or("Missing Deadlock installation.")?;
    let root = normalized(&install.to_string_lossy());
    let mut indices = HashMap::new();
    let mut foreign = 0;
    for record in &manifest.records {
        if normalized(&record.game_root) != root {
            foreign += 1;
            continue;
        }
        if record.sets.is_empty() || record.sets.len() > 99 {
            return Err("Invalid number of sets in Hideout mod.".into());
        }
        let start = view.packages.len();
        for (i, set) in record.sets.iter().enumerate() {
            match set.package(record, i, game) {
                Ok(pkg) => view.packages.push(pkg),
                Err(error) => {
                    view.packages.truncate(start);
                    view.warnings
                        .push(format!("Skipped {}. {error}", title(&record.title)));
                    break;
                }
            }
        }
        if view.packages.len() > 32768
            || indices
                .insert(&record.install_id, start..view.packages.len())
                .is_some()
        {
            return Err("Invalid Hideout install list.".into());
        }
    }
    if foreign > 0 {
        view.warnings
            .push(format!("Skipped {foreign} mods from another game folder."));
    }
    for profile in &manifest.profiles.profiles {
        let mut plan = plan(&profile.name);
        let mut seen = HashSet::new();
        for id in profile
            .orders
            .iter()
            .filter(|o| normalized(&o.game_root) == root)
            .flat_map(|o| &o.ids)
        {
            if !seen.insert(id) {
                return Err("Duplicate mod in a Hideout profile.".into());
            }
            if let Some(range) = indices.get(id) {
                plan.rows.extend(
                    range
                        .clone()
                        .map(|i| (i, state(profile.enabled.contains(id)))),
                );
            } else {
                view.warnings
                    .push(format!("{} is missing {}.", plan.name, title(id)));
            }
        }
        if plan.rows.is_empty() {
            view.warnings
                .push(format!("{} has no usable mods.", plan.name));
        } else {
            view.plans.push(plan);
        }
    }
    Ok(())
}
