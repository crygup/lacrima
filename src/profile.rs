use crate::{
    deadlock::{self, Library, Mod, Profile},
    vpk::{self, Result},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const MANIFEST: &str = "deadlock-local-profile.json";
const MANIFEST_LIMIT: u64 = 1024 * 1024;

#[derive(Deserialize, Serialize)]
struct Archive {
    version: u32,
    name: String,
    mods: Vec<Package>,
}

#[derive(Deserialize, Serialize)]
struct Package {
    name: String,
    filename: String,
    enabled: bool,
    parts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settings: Option<crate::mod_config::Choices>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<crate::online::Origin>,
}

fn fetch_package(
    root: &Path,
    profile: &mut Profile,
    package: Package,
    remaining: &mut u64,
    progress: &crate::transfer::Progress,
) -> Result<tempfile::TempDir> {
    let origin = package.origin.ok_or("Missing online mod source.")?;
    let listing = crate::online::Listing {
        safe_for_browse: false,
        origin,
        name: package.name.clone(),
        detail: String::new(),
        author: None,
        thumbnail: None,
        page: None,
        downloadable: true,
        updated: None,
        downloads: 0,
    };
    let download = crate::online::Download::fetch(listing, &[], progress)?;
    let candidates: Vec<_> = download
        .packages
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            download.listing.origin.package.as_ref().map_or_else(
                || p.rsplit('/').next() == Some(package.filename.as_str()),
                |chosen| *p == chosen,
            )
        })
        .collect();
    if candidates.len() != 1 {
        return Err(format!("The source package for {} has changed.", package.name).into());
    }
    let path = download.unpack(candidates[0].0, progress)?;
    let folder = tempfile::Builder::new().prefix("mod-").tempdir_in(root)?;
    for (src, suffix) in vpk::files(&path)? {
        *remaining = remaining
            .checked_sub(src.metadata()?.len())
            .ok_or("Shared profile exceeds 2 GiB.")?;
        std::fs::copy(src, folder.path().join(format!("pak{suffix}")))?;
    }
    let mut origin = download.listing.origin;
    origin.installed_at = download.listing.updated.map(|t| t.timestamp());
    profile.mods.push(Mod {
        modpacks: Vec::new(),
        folder: folder
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        name: package.name,
        filename: package.filename,
        enabled: package.enabled,
        origin: Some(origin),
    });
    if let Some(values) = &package.settings {
        crate::mod_config::import_choices(root, profile.mods.last().unwrap(), values)?;
    }
    Ok(folder)
}

pub fn fetch_saved(
    root: &Path,
    profile: &mut Profile,
    m: crate::cloud::Item,
    remaining: &mut u64,
    progress: &crate::transfer::Progress,
) -> Result<tempfile::TempDir> {
    let mut origin = m.link.origin();
    let filename = m.package.rsplit('/').next().unwrap().to_string();
    origin.package = Some(m.package);
    fetch_package(
        root,
        profile,
        Package {
            origin: Some(origin),
            name: m.link.name.clone(),
            filename,
            enabled: m.enabled,
            parts: vec![],
            settings: (!m.choices.is_empty()).then_some(m.choices),
        },
        remaining,
        progress,
    )
    .map_err(|e| format!("{}: {e} Skip this mod and retry.", m.link.name).into())
}

pub fn unique_name(library: &Library, requested: &str) -> String {
    let trimmed = requested.trim();
    let base = if trimmed.is_empty() {
        "Imported profile"
    } else {
        trimmed
    };
    let used = |candidate: &str| {
        library
            .profiles
            .iter()
            .any(|profile| profile.name.eq_ignore_ascii_case(candidate))
    };
    if !used(base) {
        return base.into();
    }
    (2..)
        .map(|number| format!("{base} ({number})"))
        .find(|candidate| !used(candidate))
        .unwrap()
}

pub fn export(root: &Path, profile: &Profile, destination: &Path) -> Result<()> {
    export_archive(root, profile, destination, None)
}

fn export_archive(
    root: &Path,
    profile: &Profile,
    destination: &Path,
    share_local: Option<bool>,
) -> Result<()> {
    let parent = destination
        .parent()
        .ok_or("Choose where to save the profile.")?;
    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    let mut zip = ZipWriter::new(output.as_file_mut());
    let mut manifest = Archive {
        version: if share_local.is_some() { 2 } else { 1 },
        name: profile.name.clone(),
        mods: Vec::new(),
    };
    let mut size = 0;
    for item in profile.mods.iter().filter(|m| m.available()) {
        if share_local == Some(false) && item.origin.is_none() {
            continue;
        }
        let index = manifest.mods.len();
        let folder = deadlock::mod_folder(root, item)?;
        let mut package = Package {
            name: item.name.clone(),
            filename: item.filename.clone(),
            enabled: item.enabled,
            parts: Vec::new(),
            settings: crate::mod_config::export_choices(root, item)?,
            origin: item.origin.clone(),
        };
        if share_local.is_some() && item.origin.is_some() {
            manifest.mods.push(package);
            continue;
        }
        for (path, suffix) in vpk::files(&folder.join("pak_dir.vpk"))? {
            let mut input = File::open(path)?;
            size += input.metadata()?.len();
            if share_local.is_some() && size > SHARE_LIMIT {
                return Err(
                    "The local mods exceed the 64 MiB share limit. Export a file instead.".into(),
                );
            }
            let options = SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored)
                .large_file(input.metadata()?.len() > u32::MAX.into());
            zip.start_file(format!("mods/{index}/pak{suffix}"), options)?;
            io::copy(&mut input, &mut zip)?;
            package.parts.push(suffix);
        }
        manifest.mods.push(package);
    }
    let bytes = serde_json::to_vec(&manifest)?;
    if bytes.len() as u64 > MANIFEST_LIMIT {
        return Err("The profile has too much mod information to export.".into());
    }
    zip.start_file(
        MANIFEST,
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
    )?;
    zip.write_all(&bytes)?;
    zip.finish()?;
    output.as_file().sync_all()?;
    output.persist(destination)?;
    Ok(())
}

fn is_numbered_part(suffix: &str) -> bool {
    suffix
        .strip_prefix('_')
        .and_then(|name| name.strip_suffix(".vpk"))
        .is_some_and(|number| {
            number.len() >= 3
                && number.bytes().all(|byte| byte.is_ascii_digit())
                && number.parse::<u16>().is_ok()
        })
}

fn archive_manifest(zip: &mut ZipArchive<File>, shared: bool) -> Result<Archive> {
    let manifest: Archive = {
        let member = zip.by_name(MANIFEST)?;
        if member.size() > MANIFEST_LIMIT {
            return Err("The profile manifest is too large.".into());
        }
        serde_json::from_reader(member.take(MANIFEST_LIMIT + 1))?
    };
    if manifest.version != (if shared { 2 } else { 1 }) || (shared && manifest.mods.len() > 128) {
        return Err("This profile file uses an unsupported version.".into());
    }

    Ok(manifest)
}

pub struct Incoming {
    pub name: String,
    path: std::path::PathBuf,
    download: Option<tempfile::TempDir>,
}

impl Incoming {
    pub fn open(path: std::path::PathBuf, download: Option<tempfile::TempDir>) -> Result<Self> {
        let name = archive_manifest(
            &mut ZipArchive::new(File::open(&path)?)?,
            download.is_some(),
        )?
        .name;
        Ok(Self {
            name,
            path,
            download,
        })
    }
    pub fn install(self, root: &Path, library: &mut Library, name: &str, progress: &crate::transfer::Progress) -> Result<()> {
        import_archive(
            root,
            library,
            &self.path,
            self.download.is_some(),
            Some(name),
            Default::default(),
            progress,
        )
    }
}

pub fn duplicate(root: &Path, library: &mut Library, index: usize, name: &str) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let zip = dir.path().join("copy.zip");
    export(root, &library.profiles[index], &zip)?;
    import_archive(root, library, &zip, false, Some(name), Some(index), &Default::default())
}

fn import_archive(
    root: &Path,
    library: &mut Library,
    source: &Path,
    shared: bool,
    name: Option<&str>,
    duplicate_of: Option<usize>,
    progress: &crate::transfer::Progress,
) -> Result<()> {
    let mut zip = ZipArchive::new(File::open(source)?)?;
    let manifest = archive_manifest(&mut zip, shared)?;
    let mut profile = Profile {
        pack_revisions: Default::default(),
        saved_modpacks: Default::default(),
        graphics: Default::default(),
        autoexec: Default::default(),
        sounds: Default::default(),
        name: unique_name(library, name.unwrap_or(&manifest.name)),
        mods: Vec::new(),
    };
    // Launch settings are local. Never take commands from a file or share code.
    if let Some(index) = duplicate_of {
        profile.pack_revisions = library.profiles[index].pack_revisions.clone();
        profile.graphics = library.profiles[index].graphics.clone();
        profile.autoexec = library.profiles[index].autoexec.clone();
        profile.sounds = library.profiles[index].sounds.clone();
    }
    let mut pack_memberships = duplicate_of.into_iter()
        .flat_map(|i| library.profiles[i].mods.iter().filter(|m| m.available()).map(|m| m.modpacks.clone()));
    let mut folders = Vec::new();
    let mut remaining = if shared {
        2 * 1024 * 1024 * 1024u64
    } else {
        u64::MAX
    };
    for (index, package) in manifest.mods.into_iter().enumerate() {
        if !deadlock::available_package(package.origin.as_ref(), &package.filename) { continue; }
        if shared && package.parts.is_empty() {
            folders.push(fetch_package(root, &mut profile, package, &mut remaining, progress)?);
            continue;
        }
        let Some((first, shards)) = package.parts.split_first() else {
            return Err("A mod in the profile has no VPK file.".into());
        };
        if first != "_dir.vpk" || !shards.iter().all(|suffix| is_numbered_part(suffix)) {
            return Err("A mod in the profile has an invalid VPK part name.".into());
        }
        let folder = tempfile::Builder::new().prefix("mod-").tempdir_in(root)?;
        for suffix in &package.parts {
            let mut member = zip.by_name(&format!("mods/{index}/pak{suffix}"))?;
            let mut output = File::create_new(folder.path().join(format!("pak{suffix}")))?;
            let length = member.size();
            remaining = remaining
                .checked_sub(length)
                .ok_or("Profile data exceeds the size limit.")?;
            if member.compression() != zip::CompressionMethod::Stored
                || member.compressed_size() != length
            {
                return Err("Unsupported profile ZIP member.".into());
            }
            if io::copy(
                &mut member.by_ref().take(length.saturating_add(1)),
                &mut output,
            )? != length
            {
                return Err("Invalid profile member size.".into());
            }
        }
        let files = vpk::files(&folder.path().join("pak_dir.vpk"))?;
        if files.iter().map(|(_, suffix)| suffix).ne(&package.parts) {
            return Err("The VPK parts do not match the profile manifest.".into());
        }
        profile.mods.push(Mod {
            modpacks: pack_memberships.next().unwrap_or_default(),
            folder: folder
                .path()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            name: package.name,
            filename: package.filename,
            enabled: package.enabled,
            origin: package.origin,
        });
        if let Some(values) = &package.settings {
            crate::mod_config::import_choices(root, profile.mods.last().unwrap(), values)?;
        }
        folders.push(folder);
    }
    let mut next = library.clone();
    next.profiles.push(profile);
    next.active = next.profiles.len() - 1;
    progress.installing()?;
    deadlock::save(root, &next)?;
    for folder in folders {
        let _ = folder.keep();
    }
    *library = next;
    Ok(())
}

const SHARE_LIMIT: u64 = 64 * 1024 * 1024;
const ENDPOINT: &str = "https://lacrima.crygup.com/deadlock-profiles/";

pub fn normalize_code(input: &str) -> Option<String> {
    static PATTERN: std::sync::LazyLock<regex_lite::Regex> = std::sync::LazyLock::new(|| {
        regex_lite::Regex::new(r"\A[2-9A-HJ-NP-Z]{4}(-[2-9A-HJ-NP-Z]{4}){3}\z").unwrap()
    });
    let code = input.trim().to_ascii_uppercase();
    PATTERN.is_match(&code).then(|| code.replace('-', ""))
}

fn transfer() -> std::process::Command {
    let mut cmd = crate::online::system_tool("curl.exe");
    cmd.args([
        "--disable",
        "--globoff",
        "--proto",
        "=https",
        "--silent",
        "--show-error",
        "--fail",
        "--connect-timeout",
        "8",
        "--max-time",
        "180",
    ]);
    cmd
}

pub fn share(root: &Path, profile: &Profile, local: bool) -> Result<String> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("profile.zip");
    export_archive(root, profile, &path, Some(local))?;
    if path.metadata()?.len() > SHARE_LIMIT {
        return Err("Profile exceeds the 64 MiB sharing limit.".into());
    }
    let out = transfer()
        .args([
            "--max-filesize",
            "64",
            "--data-binary",
            "@-",
            "--header",
            "Content-Type: application/zip",
            "--",
            ENDPOINT,
        ])
        .stdin(File::open(path)?)
        .output()?;
    if !out.status.success() {
        return Err(format!(
            "Profile upload failed. {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )
        .into());
    }
    let raw = std::str::from_utf8(&out.stdout)?.trim();
    if raw.len() != 16 || !raw.is_ascii() {
        return Err("Invalid response from the sharing service.".into());
    }
    let formatted = format!(
        "{}-{}-{}-{}",
        &raw[..4],
        &raw[4..8],
        &raw[8..12],
        &raw[12..]
    );
    normalize_code(&formatted).ok_or("Invalid response from the sharing service.")?;
    Ok(formatted)
}

pub fn receive(code: &str) -> Result<Incoming> {
    let code = normalize_code(code).ok_or("Invalid profile code.")?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("profile.zip");
    let out = transfer()
        .args([
            "--max-filesize",
            &SHARE_LIMIT.to_string(),
            "--write-out",
            "%{http_code}",
            "--output",
        ])
        .arg(&path)
        .args(["--", &format!("{ENDPOINT}{code}")])
        .output()?;
    if out.stdout == b"404" || out.stdout == b"410" {
        return Err("Profile code not found. It may have expired.".into());
    }
    if !out.status.success() || out.stdout != b"200" {
        return Err(format!(
            "Could not download the profile. {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )
        .into());
    }
    Incoming::open(path, Some(dir))
}
