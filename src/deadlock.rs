use crate::{
    online::Origin,
    vpk::{self, Result},
};
use serde::{Deserialize, Serialize};
use eframe::egui::ThemePreference;
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    },
};

const APP_ID: &str = "1422450";
const GAME_EXE: &str = "game/bin/win64/deadlock.exe";
const GAME_INFO: &str = "game/citadel/gameinfo.gi";
pub(crate) const FIRST_MOD: usize = 4;

#[derive(Clone, Deserialize, Serialize)]
pub struct Mod {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modpacks: Vec<String>,
    pub folder: String,
    pub name: String,
    pub filename: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
}

impl Mod {
    pub fn available(&self) -> bool {
        available_package(self.origin.as_ref(), &self.filename)
    }
}

pub(crate) fn available_package(origin: Option<&Origin>, filename: &str) -> bool {
    origin.is_none_or(Origin::available)
        && !filename.eq_ignore_ascii_case("crygup's stat tracker.vpk")
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Profile {
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub pack_revisions: std::collections::BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub saved_modpacks: std::collections::BTreeMap<String, crate::modpacks::Pack>,
    #[serde(default, skip_serializing_if = "crate::performance::Graphics::is_default")]
    pub graphics: crate::performance::Graphics,
    #[serde(default, skip_serializing_if = "Autoexec::is_default")]
    pub autoexec: Autoexec,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub sounds: crate::sound::Edits,
    pub name: String,
    pub mods: Vec<Mod>,
}

pub use crate::cloud::Autoexec;

impl Autoexec {
    pub fn is_default(&self) -> bool {
        !self.enabled && !self.vanilla && self.commands.is_empty()
    }

    pub fn command_count(&self) -> usize {
        self.commands.lines().map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with("//")).count()
    }

    pub fn enabled_for_vanilla(&self) -> bool {
        self.enabled && self.vanilla && self.command_count() != 0
    }

    // Deadlock reads autoexec.cfg itself. An extra +exec would run it twice.
    fn stage(&self, runtime: &Path) -> Result<()> {
        if !self.enabled || self.command_count() == 0 {
            return Ok(());
        }
        let dir = runtime.join("game/citadel/cfg");
        fs::create_dir_all(&dir)?;
        if dir.canonicalize()? != runtime.canonicalize()?.join("game").join("citadel").join("cfg") {
            return Err("The config folder points outside the launch folder.".into());
        }
        let path = dir.join("autoexec.cfg");
        // Replace a directory entry instead of writing through a possible file link.
        let mut next = tempfile::NamedTempFile::new_in(dir)?;
        if path.try_exists()? {
            io::copy(&mut File::open(&path)?, &mut next)?;
            writeln!(next)?;
        }
        writeln!(next, "{}", self.commands)?;
        next.persist(path)?;
        Ok(())
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Library {
    #[serde(default,skip_serializing_if="crate::cloud::Rules::empty")]
    pub rules: crate::cloud::Rules,
    #[serde(default)]
    bundled_installed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bookmarks: Vec<crate::online::Listing>,
    #[serde(default, skip_serializing_if = "crate::cloud::BookmarkFolders::empty")]
    pub bookmark_folders: crate::cloud::BookmarkFolders,
    #[serde(default, skip_serializing_if = "crate::cloud::FolderStyles::is_empty")]
    pub folder_styles: crate::cloud::FolderStyles,
    #[serde(default)]
    pub hide_nsfw: bool,
    #[serde(default)]
    pub hide_crygup_tab: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_update_app: bool,
    #[serde(default = "default_theme", alias = "light_mode", deserialize_with = "read_theme")]
    pub theme: ThemePreference,
    pub install: Option<PathBuf>,
    pub profiles: Vec<Profile>,
    pub active: usize,
}

fn default_theme() -> ThemePreference {
    ThemePreference::System
}

fn read_theme<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<ThemePreference, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        LightMode(bool),
        Theme(ThemePreference),
    }
    Ok(match Saved::deserialize(d)? {
        Saved::LightMode(true) => ThemePreference::Light,
        Saved::LightMode(false) => ThemePreference::Dark,
        Saved::Theme(theme) => theme,
    })
}

impl Default for Library {
    fn default() -> Self {
        Self {
            rules:Default::default(),
            hide_nsfw: false,
            hide_crygup_tab: false,
            auto_update_app: false,
            bundled_installed: false,
            theme: default_theme(),
            bookmarks: Vec::new(),
            bookmark_folders: Default::default(),
            folder_styles: Default::default(),
            install: None,
            profiles: vec![Profile {
                pack_revisions: Default::default(),
                saved_modpacks: Default::default(),
                graphics: Default::default(),
                autoexec: Default::default(),
                sounds: Default::default(),
                name: "Default".into(),
                mods: Vec::new(),
            }],
            active: 0,
        }
    }
}

impl Library {
    pub fn profile(&self) -> &Profile {
        &self.profiles[self.active]
    }

    pub fn mods_mut(&mut self) -> &mut Vec<Mod> {
        &mut self.profiles[self.active].mods
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredLibrary {
    Current(Library),
    Previous {
        install: Option<PathBuf>,
        mods: Vec<Mod>,
    },
}

pub(crate) fn read_library(file: File) -> Result<Library> {
    match serde_json::from_reader(file)? {
        StoredLibrary::Current(library) if library.active < library.profiles.len() => Ok(library),
        StoredLibrary::Current(_) => Err("The saved profile index is invalid.".into()),
        StoredLibrary::Previous { install, mods } => Ok(Library {
            rules:Default::default(),
            hide_nsfw: false,
            hide_crygup_tab: false,
            auto_update_app: false,
            bundled_installed: false,
            theme: default_theme(),
            bookmarks: Vec::new(),
            bookmark_folders: Default::default(),
            folder_styles: Default::default(),
            install,
            profiles: vec![Profile {
                pack_revisions: Default::default(),
                saved_modpacks: Default::default(),
                graphics: Default::default(),
                autoexec: Default::default(),
                sounds: Default::default(),
                name: "Default".into(),
                mods,
            }],
            active: 0,
        }),
    }
}

pub fn open_library(root: &Path) -> Result<(File, Library)> {
    fs::create_dir_all(root)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("app.lock"))?;
    lock.try_lock()
        .map_err(|_| "lacrima is already open, or the library is locked.")?;
    let mut library = match File::open(root.join("library.json")) {
        Ok(file) => read_library(file)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Library::default(),
        Err(error) => return Err(error.into()),
    };
    if !library.bundled_installed {
        let mut folders = Vec::new();
        for profile in &mut library.profiles {
            folders.extend(add_bundles(root, profile)?);
        }
        library.bundled_installed = true;
        save(root, &library)?;
        for folder in folders {
            let _ = folder.keep();
        }
    }
    for item in library
        .profiles
        .iter()
        .flat_map(|p| &p.mods)
        .filter(|m| bundled(m, STATUS) || bundled(m, EDITOR))
    {
        let folder = mod_folder(root, item)?;
        let path = folder.join("pak_dir.vpk");
        let editor = bundled(item, EDITOR);
        let legacy_sizes: &[u64] = if editor { &[373_007, 395_690] } else { &[45_301] };
        if item.origin.is_some() && !fs::metadata(&path).is_ok_and(|m| legacy_sizes.contains(&m.len())) {
            continue;
        }
        // Preserve customized packages. Upgrade only an exact previous bundled release.
        let (previous_crcs, package): (&[u32], &[u8]) = if editor {
            (
                &[0xbbcc24d9, 0x11efbdb6, 0xa35f263c, 0x72a13f99],
                include_bytes!("../assets/lacrima-settings.vpk"),
            )
        } else {
            (
                &[0x86f89a34, 0xf3793260, 0x4c5b1f5f, 0x8e2496bf, 0xe83ac36d],
                include_bytes!("../assets/discord-status.vpk"),
            )
        };
        if fs::read(&path).is_ok_and(|bytes| {
            use sha2::{Digest, Sha256};
            bytes != package
                && ((item.origin.is_none() && previous_crcs.contains(&crc32fast::hash(&bytes)))
                    || {
                        let hash = format!("{:x}", Sha256::digest(&bytes));
                        if editor { LEGACY_EDITOR_HASHES.contains(&hash.as_str()) } else { hash == LEGACY_STATUS_SHA256 }
                    })
        }) {
            let mut update = tempfile::NamedTempFile::new_in(&folder)?;
            update.write_all(package)?;
            update.persist(path)?;
            let _ = fs::remove_file(folder.join("panorama-baseline.json"));
            let _ = fs::remove_dir_all(folder.join("repair-baseline"));
        }
    }
    Ok((lock, library))
}

pub const EDITOR: &str = "crygup's config editor";
pub const LEGACY_EDITOR_HASHES: &[&str] = &[
    "fc45a7fd7541a2042e817c189603710b4471d08330ab7c238022a11e4aaeedab",
    "7fc1f11af89ea99a52f9a4da5c4f5a9d6abbe4178543814d8a8355cdb0d40c79",
];
pub const STATUS: &str = "crygup's discord status";
pub const LEGACY_STATUS_SHA256: &str = "ce744012ce3925dc2169a5d4bc67b49e64b3ea049060119c9997d83602de7212";
const BUNDLES: [(&str, &[u8], bool); 2] = [
    (
        EDITOR,
        include_bytes!("../assets/lacrima-settings.vpk"),
        true,
    ),
    (
        STATUS,
        include_bytes!("../assets/discord-status.vpk"),
        false,
    ),
];
pub fn bundled(item: &Mod, name: &str) -> bool {
    item.origin.as_ref().is_none_or(|o| o.site == crate::online::Site::Crygup)
        && item.filename.strip_suffix(".vpk") == Some(name)
}
pub fn missing_bundle(profile: &Profile) -> bool {
    BUNDLES
        .iter()
        .any(|(name, _, _)| !profile.mods.iter().any(|m| bundled(m, name)))
}
fn add_bundles(root: &Path, profile: &mut Profile) -> Result<Vec<tempfile::TempDir>> {
    let mut folders = Vec::new();
    for (name, bytes, enabled) in BUNDLES {
        if profile.mods.iter().any(|m| bundled(m, name)) {
            continue;
        }
        let folder = tempfile::Builder::new().prefix("mod-").tempdir_in(root)?;
        fs::write(folder.path().join("pak_dir.vpk"), bytes)?;
        if name == STATUS {
            fs::write(folder.path().join("profile-settings.json"), b"{}")?;
        }
        profile.mods.push(Mod {
            modpacks: Vec::new(),
            folder: folder
                .path()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            filename: format!("{name}.vpk"),
            name: name.into(),
            enabled,
            origin: Some(Origin {
                site: crate::online::Site::Crygup,
                id: if name == STATUS { "discord_status" } else { "config_editor" }.into(),
                package: Some(format!("{name}.vpk")),
                gamebanana: None,
                installed_at: None,
            }),
        });
        folders.push(folder);
    }
    Ok(folders)
}
pub fn install_bundles(root: &Path, library: &mut Library) -> Result<()> {
    let mut next = library.clone();
    let i = next.active;
    let folders = add_bundles(root, &mut next.profiles[i])?;
    save(root, &next)?;
    for folder in folders {
        let _ = folder.keep();
    }
    *library = next;
    Ok(())
}

pub fn save(root: &Path, library: &Library) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer_pretty(&mut file, library)?;
    file.flush()?;
    file.persist(root.join("library.json"))?;
    crate::account::changed();
    Ok(())
}

pub fn import(root: &Path, library: &mut Library, path: &Path) -> Result<()> {
    import_package(root, library, path, None, None)
}

pub fn import_online(
    root: &Path,
    library: &mut Library,
    path: &Path,
    listing: &crate::online::Listing,
    package: &str,
) -> Result<()> {
    if library.profile().mods.iter().any(|item| listing.installed_as(item)) {
        return Err("This mod is already installed in the active profile.".into());
    }
    import_package(root, library, path, Some((listing, package)), None)
}

pub fn update_online(
    root: &Path,
    library: &mut Library,
    folder: &str,
    listing: &crate::online::Listing,
    progress: &crate::transfer::Progress,
) -> Result<()> {
    let index = library
        .profile()
        .mods
        .iter()
        .position(|item| item.folder == folder)
        .ok_or("The installed mod changed.")?;
    let item = &library.profile().mods[index];
    let local = crate::online::local_build_tools(root, item)
        .filter(|o| o.installed_at == listing.origin.installed_at);
    let origin = item
        .origin
        .as_ref()
        .or(local.as_ref())
        .filter(|origin| origin.matches(&listing.origin))
        .ok_or("The installed mod source changed.")?;
    let download = crate::online::Download::fetch(listing.clone(), &[], progress)?;
    let selected = if let Some(package) = &origin.package {
        download.packages.iter().position(|path| path == package)
    } else {
        let mut matches = download
            .packages
            .iter()
            .enumerate()
            .filter(|(_, path)| path.rsplit('/').next() == Some(item.filename.as_str()));
        matches
            .next()
            .map(|(index, _)| index)
            .filter(|_| matches.next().is_none())
    }
    .ok_or(
        "The author changed the package names. Choose the new package before replacing this mod.",
    )?;
    let path = download.unpack(selected, progress)?;
    progress.installing()?;
    import_package(
        root,
        library,
        &path,
        Some((&download.listing, &download.packages[selected])),
        Some(index),
    )
}

pub fn reinstall(root: &Path, library: &mut Library, i: usize, local: Option<&Path>, progress: &crate::transfer::Progress) -> Result<()> {
    let item = library.profile().mods[i].clone();
    if vpk::files(&mod_folder(root, &item)?.join("pak_dir.vpk")).is_ok() {
        return Err("This package is readable again. Check the profile again.".into());
    }
    if let Some(origin) = &item.origin {
        let row = crate::online::Listing::from_origin(item.name.clone(), origin.clone());
        return update_online(root, library, &item.folder, &row, progress);
    }
    if let Some(path) = local {
        return import_package(root, library, path, None, Some(i));
    }
    if let Some((_, bytes, _)) = BUNDLES.iter().find(|(name, _, _)| bundled(&item, name)) {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(&item.filename);
        fs::write(&path, bytes)?;
        return import_package(root, library, &path, None, Some(i));
    }
    let catalog = crate::online::crygup_catalog();
    let row = catalog
        .rows
        .iter()
        .find(|r| r.installed_as(&item))
        .ok_or("Choose the original VPK file.")?;
    let d = crate::online::Download::fetch(row.clone(), &[], progress)?;
    let path = d.unpack(0, progress)?;
    progress.installing()?;
    import_package(
        root,
        library,
        &path,
        Some((&d.listing, &d.packages[0])),
        Some(i),
    )
}

pub(crate) fn stage_package(
    root: &Path,
    path: &Path,
    online: Option<(&crate::online::Listing, &str)>,
) -> Result<(tempfile::TempDir, Mod)> {
    let parts = vpk::files(path)?;
    let folder = tempfile::Builder::new().prefix("mod-").tempdir_in(root)?;
    for (source, suffix) in parts {
        fs::copy(source, folder.path().join(format!("pak{suffix}")))?;
    }
    let filename = path
        .file_name()
        .ok_or("Select a VPK file.")?
        .to_string_lossy()
        .into_owned();
    let name = path
        .file_stem()
        .ok_or("Select a VPK file.")?
        .to_string_lossy();
    let name = name.strip_suffix("_dir").unwrap_or(&name).replace('_', " ");
    let (name, filename, origin) = match online {
        Some((listing, package)) => {
            let file = package.rsplit('/').next().unwrap_or(package);
            let mut origin = listing.origin.clone();
            origin.package = Some(package.to_owned());
            origin.installed_at = Some(
                listing
                    .updated
                    .map(|time| time.timestamp())
                    .unwrap_or_else(|| {
                        chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
                            .timestamp()
                    }),
            );
            (listing.name.clone(), file.into(), Some(origin))
        }
        None => (name, filename, None),
    };
    let entry = Mod {
        modpacks: Vec::new(),
        folder: folder
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        enabled: !origin.as_ref().is_some_and(|o| o.site == crate::online::Site::Crygup && o.id == "discord_status"),
        name,
        filename,
        origin,
    };
    if !entry.available() {
        return Err("This package is unavailable in this version of Lacrima.".into());
    }
    Ok((folder, entry))
}

fn import_package(
    root: &Path,
    library: &mut Library,
    path: &Path,
    online: Option<(&crate::online::Listing, &str)>,
    replace: Option<usize>,
) -> Result<()> {
    let (folder, entry) = stage_package(root, path, online)?;
    let mut next = library.clone();
    let old = if let Some(index) = replace {
        let old = &next.profile().mods[index];
        let old_folder = mod_folder(root, old)?;
        if vpk::files(&old_folder.join("pak_dir.vpk")).is_ok()
            && let Some(values) = crate::mod_config::export_choices(root, old)?
        {
            crate::mod_config::import_choices(root, &entry, &values)?;
        }
        let config = folder.path().join("profile-settings.json");
        if !config.is_file() && old_folder.join("profile-settings.json").is_file() {
            fs::copy(old_folder.join("profile-settings.json"), config)?;
        }
        next.mods_mut()[index] = Mod {
            modpacks: old.modpacks.clone(),
            enabled: old.enabled,
            ..entry
        };
        Some(old_folder)
    } else {
        if vpk::config_sources(path)?.0.is_some() {
            fs::write(folder.path().join("profile-settings.json"), b"{}")?;
        }
        next.mods_mut().push(entry);
        None
    };
    save(root, &next)?;
    let _ = folder.keep();
    *library = next;
    if let Some(old) = old {
        let _ = fs::remove_dir_all(old);
    }
    Ok(())
}

pub(crate) fn mod_folder(root: &Path, item: &Mod) -> Result<PathBuf> {
    if !item.folder.starts_with("mod-")
        || !item
            .folder
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err("Invalid folder name in library.json.".into());
    }
    Ok(root.join(&item.folder))
}

pub fn delete_profile(root: &Path, library: &mut Library, index: usize) -> Result<()> {
    if library.profiles.len() <= 1 || index >= library.profiles.len() {
        return Err("Keep at least one profile.".into());
    }
    let mut next = library.clone();
    let removed = next.profiles.remove(index);
    if next.active > index {
        next.active -= 1;
    }
    next.active = next.active.min(next.profiles.len() - 1);
    let mut folders = std::collections::BTreeSet::new();
    for item in &removed.mods {
        if !next
            .profiles
            .iter()
            .flat_map(|p| &p.mods)
            .any(|m| m.folder.eq_ignore_ascii_case(&item.folder))
        {
            folders.insert(mod_folder(root, item)?);
        }
    }
    save(root, &next)?;
    *library = next;
    for folder in folders {
        if let Err(e) = fs::remove_dir_all(folder)
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(
                format!("Profile deleted. Windows could not remove a stored mod. {e}").into(),
            );
        }
    }
    Ok(())
}

pub fn remove(root: &Path, library: &mut Library, index: usize) -> Result<()> {
    let folder = mod_folder(root, &library.profile().mods[index])?;
    let item = library.mods_mut().remove(index);
    if let Err(error) = save(root, library) {
        library.mods_mut().insert(index, item);
        return Err(error);
    }
    match fs::remove_dir_all(folder) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "Removed from the list. Windows could not delete the stored copy. {error}"
        )
        .into()),
    }
}

pub fn steam_root() -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows_sys::{core::w, Win32::System::Registry::{HKEY_CURRENT_USER, RegGetValueW, RRF_RT_REG_SZ}};
    let mut path = vec![0u16; 32_768];
    let mut bytes = (path.len() * size_of::<u16>()) as u32;
    let result = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Valve\\Steam"), w!("SteamPath"),
            RRF_RT_REG_SZ, std::ptr::null_mut(), path.as_mut_ptr().cast(), &mut bytes)
    };
    (result == 0)
        .then(|| PathBuf::from(OsString::from_wide(path.split(|&c| c == 0).next().unwrap())))
        .filter(|p| p.is_absolute())
        .filter(|path| path.join("steam.exe").is_file())
        .or_else(|| {
            env::var_os("ProgramFiles(x86)")
                .map(PathBuf::from)
                .map(|path| path.join("Steam"))
                .filter(|path| path.join("steam.exe").is_file())
        })
}

fn vdf_path<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let mut fields = line.split('"');
    fields.next()?;
    if fields.next()? != key {
        return None;
    }
    fields.next()?;
    fields.next()
}

pub fn detect(steam: &Path) -> Option<PathBuf> {
    let libraries =
        fs::read_to_string(steam.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
    std::iter::once(steam.to_owned())
        .chain(
            libraries
                .lines()
                .filter_map(|line| vdf_path(line, "path"))
                .map(|path| PathBuf::from(path.replace(r"\\", r"\"))),
        )
        .find_map(|path| {
            let apps = path.join("steamapps");
            let manifest =
                fs::read_to_string(apps.join(format!("appmanifest_{APP_ID}.acf"))).ok()?;
            let folder = manifest
                .lines()
                .find_map(|line| vdf_path(line, "installdir"))?;
            let install = apps.join("common").join(folder);
            valid_install(&install).then_some(install)
        })
}

pub fn valid_install(install: &Path) -> bool {
    install.join(GAME_EXE).is_file() && install.join(GAME_INFO).is_file()
}

pub struct Processes {
    pub game: Option<u32>,
    pub steam: Option<u32>,
}

pub fn processes() -> io::Result<Processes> {
    // Tool Help returns a read-only snapshot of process names.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut result = Processes {
            game: None,
            steam: None,
        };
        if Process32FirstW(snapshot, &mut entry) == 0 {
            let error = io::Error::last_os_error();
            CloseHandle(snapshot);
            return Err(error);
        }
        loop {
            let end = entry
                .szExeFile
                .iter()
                .position(|&wide| wide == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            if name.eq_ignore_ascii_case("deadlock.exe") {
                result.game = Some(entry.th32ProcessID);
            } else if name.eq_ignore_ascii_case("steam.exe") {
                result.steam = Some(entry.th32ProcessID);
            }
            if Process32NextW(snapshot, &mut entry) == 0 {
                break;
            }
        }
        CloseHandle(snapshot);
        Ok(result)
    }
}

pub(crate) fn check_import_launch(install: &Path) -> Result<()> {
    modded_gameinfo(&fs::read_to_string(install.join(GAME_INFO))?).map(|_| ())
}

fn modded_gameinfo(original: &str) -> Result<String> {
    let mut matches = 0;
    let mut result = String::new();
    let mut in_search_paths = false;
    for line in original.split_inclusive('\n') {
        let value = line.split("//").next().unwrap_or_default().trim();
        if !in_search_paths {
            in_search_paths = value
                .trim_end_matches('{')
                .trim()
                .trim_matches('"')
                .eq_ignore_ascii_case("SearchPaths");
        } else if value == "}" {
            in_search_paths = false;
        } else {
            let mut tokens = value.split_whitespace().map(|word| word.trim_matches('"'));
            if let (Some(key), Some(path), None) = (tokens.next(), tokens.next(), tokens.next())
                && key.eq_ignore_ascii_case("Game")
            {
                let path = path.replace('\\', "/");
                let path = path.trim_end_matches('/');
                let lower = path.to_ascii_lowercase();
                let folder = lower.strip_prefix("citadel/").unwrap_or("").split('/').next().unwrap_or("");
                if folder == "grimoire" || folder.strip_prefix("addons")
                    .is_some_and(|n| n.bytes().all(|c| c.is_ascii_digit())) {
                    return Err("Steam's gameinfo.gi already loads addons. Restore the stock file before launching modded.".into());
                }
                if path.eq_ignore_ascii_case("citadel") {
                    let newline = if line.ends_with("\r\n") { "\r\n" } else { "\n" };
                    for entry in ["Game citadel/addons", "Mod citadel", "Write citadel"] {
                        result.push_str("\t\t\t");
                        result.push_str(entry);
                        result.push_str(newline);
                    }
                    matches += 1;
                }
            }
        }
        result.push_str(line);
    }
    if matches != 1 {
        return Err("Could not find the stock Deadlock content path in gameinfo.gi.".into());
    }
    Ok(result)
}

pub(crate) fn runtime_path(root: &Path, install: &Path) -> Result<PathBuf> {
    let root_volume = root
        .canonicalize()?
        .components()
        .next()
        .map(|part| part.as_os_str().to_owned());
    let install_volume = install
        .canonicalize()?
        .components()
        .next()
        .map(|part| part.as_os_str().to_owned());
    if root_volume == install_volume {
        return Ok(root.join("runtime"));
    }
    // Hard links keep the stock VPKs on their original volume without duplicating their data.
    let common = install
        .parent()
        .ok_or("Could not find the Steam library folder.")?;
    let legacy = common.join("Deadlock Local Runtime");
    Ok(if legacy.try_exists()? { legacy } else { common.join("lacrima Runtime") })
}

// No profile means a vanilla session with the stock gameinfo and no addons.
pub(crate) fn prepare(root: &Path, install: &Path, profile: Option<&Profile>) -> Result<(PathBuf, bool)> {
    let original_game = install.join("game");
    let original_citadel = original_game.join("citadel");
    let runtime = runtime_path(root, install)?;
    let marker = runtime.join(".deadlock-local-runtime");
    if runtime.exists() {
        let attributes = fs::symlink_metadata(&runtime)?;
        use std::os::windows::fs::MetadataExt;
        if attributes.file_attributes() & 0x400 != 0
            || fs::read_to_string(&marker).as_deref().ok() != Some("Deadlock Local\n")
        {
            return Err(format!(
                "The launch folder already exists and belongs to another app. {}",
                runtime.display()
            )
            .into());
        }
        fs::remove_dir_all(&runtime)?;
    }
    fs::create_dir(&runtime)?;
    fs::write(marker, "Deadlock Local\n")?;
    let game = runtime.join("game");
    let citadel = game.join("citadel");
    fs::create_dir_all(&citadel)?;

    for entry in fs::read_dir(&original_game)? {
        let entry = entry?;
        if entry.file_name() != "citadel" && entry.file_type()?.is_dir() {
            junction::create(entry.path(), game.join(entry.file_name()))?;
        }
    }
    for entry in fs::read_dir(&original_citadel)? {
        let entry = entry?;
        let name = entry.file_name();
        let target = citadel.join(&name);
        if entry
            .path()
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("vpk"))
        {
            fs::hard_link(entry.path(), &target).map_err(|error| {
                format!(
                    "Could not link a stock VPK at {}. {error}",
                    target.display()
                )
            })?;
        } else if ["bin", "maps", "panorama", "resource"]
            .iter()
            .any(|part| name == *part)
            && entry.file_type()?.is_dir()
        {
            junction::create(entry.path(), &target)?;
        } else if name == "gameinfo_branchspecific.gi" || name == "steam.inf" {
            fs::copy(entry.path(), target)?;
        }
    }
    // Deadlock may download via the first Game search path and decompress via
    // the normal citadel path. Both must survive a runtime rebuild.
    let replays = original_citadel.join("replays");
    fs::create_dir_all(&replays)?;
    junction::create(&replays, citadel.join("replays"))?;

    let stock_cfg = original_citadel.join("cfg");
    if stock_cfg.is_dir() {
        copy_config(&stock_cfg, &citadel.join("cfg"))?;
    }
    let Some(profile) = profile else {
        fs::copy(install.join(GAME_INFO), runtime.join(GAME_INFO))?;
        return Ok((runtime, false));
    };
    let mut config = modded_gameinfo(&fs::read_to_string(install.join(GAME_INFO))?)?;
    profile.graphics.apply(&mut config)?;
    let addons = citadel.join("addons");
    fs::create_dir(&addons)?;
    junction::create(&replays, addons.join("replays"))?;
    let enabled: Vec<_> = profile.mods.iter().filter(|m| m.enabled && m.available()).cloned().collect();

    let repaired = crate::repairs::launch_files(root, install, &enabled)?;
    let mut resources = vpk::LaunchResources::default();
    for (index, item) in enabled.iter().enumerate() {
        let folder = mod_folder(root, item)?;
        let input = repaired
            .get(&item.folder)
            .cloned()
            .unwrap_or_else(|| folder.join("pak_dir.vpk"));
        let parts = resources.files(&input).map_err(|error| format!("{}: {error}", item.name))?;
        for (source, suffix) in parts {
            let target = addons.join(format!("pak{:02}{suffix}", index + FIRST_MOD));
            if fs::hard_link(&source, &target).is_err() {
                fs::copy(source, target)?;
            }
        }
    }
    // SDL opens a disk path, not a VPK resource. Never write through the
    // citadel/resource junction, which points into the Steam installation.
    if !resources.cursors.is_empty() {
        let dir = addons.join("resource/cursors");
        fs::create_dir_all(&dir)?;
        for (name, data) in &resources.cursors {
            fs::write(dir.join(name), data)?;
        }
    }
    fs::write(runtime.join(GAME_INFO), config)?;
    let tracker = crate::tracking::launch_endpoint(root);
    if tracker.is_some() && !resources.friends_layout {
        crate::tracking::stage_friends_layout(install, &addons, enabled.len() + FIRST_MOD)?;
    }
    resources.stage(&addons)?;
    let chat = crate::mod_config::stage(root, &addons, &enabled, tracker.as_deref(), &profile.autoexec)?;
    crate::sound::stage(install, &addons, &profile.sounds, chat.muted)?;
    Ok((runtime, chat.quick_chat))
}

fn copy_config(source: &Path, target: &Path) -> io::Result<()> {
    fs::create_dir(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let destination = target.join(entry.file_name());
        if kind.is_dir() {
            copy_config(&entry.path(), &destination)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), destination)?;
        }
    }
    Ok(())
}

pub(crate) fn uses_status(root: &Path, mods: &[Mod]) -> bool {
    mods.iter()
        .filter(|m| m.enabled && bundled(m, STATUS))
        .any(|m| {
            crate::mod_config::manifest(root, m)
                .ok()
                .flatten()
                .is_some_and(|manifest| manifest.id == "crygup_discord_status")
        })
}

pub(crate) fn launch_lock(root: &Path) -> Result<File> {
    let guard = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("launch.lock"))?;
    guard
        .try_lock()
        .map_err(|_| "Another launch is already in progress.")?;
    Ok(guard)
}

pub fn launch(root: &Path, steam: &Path, install: &Path, profile: &Profile, modded: bool) -> Result<()> {
    let _guard = launch_lock(root)?;
    if let Some((pid, log)) = start_game_locked(root, steam, install, profile, modded)? {
        Command::new(env::current_exe()?)
            .args(["--discord-status", &pid.to_string()])
            .arg(log)
            .spawn()?;
    }
    Ok(())
}

// Returns the game PID and log when the session needs a Discord helper.
pub(crate) fn start_game_locked(
    root: &Path,
    steam: &Path,
    install: &Path,
    profile: &Profile,
    modded: bool,
) -> Result<Option<(u32, PathBuf)>> {
    if !valid_install(install) {
        return Err("Select the Deadlock installation folder in Settings.".into());
    }
    let running = processes()?;
    if running.game.is_some() {
        return Err("Close Deadlock before you start another session.".into());
    }
    if modded || profile.autoexec.enabled_for_vanilla() {
        if running.steam.is_none() {
            return Err("Open Steam before you start this session.".into());
        }
        let (runtime, quick_chat) = prepare(root, install, modded.then_some(profile))?;
        profile.autoexec.stage(&runtime)?;
        if processes()?.game.is_some() {
            return Err("Deadlock started while the session was being prepared. Close it and try again.".into());
        }
        let exe = runtime.join(GAME_EXE);
        // Only modded preparation consumes pending game settings from GAME_LOG.
        let log = if modded { root.join(crate::mod_config::GAME_LOG) }
            else { runtime.join("vanilla-console.log") };
        File::create(&log)?;
        let use_status = modded && uses_status(root, &profile.mods);
        let child = Command::new(&exe)
            .current_dir(exe.parent().unwrap())
            .env("SteamAppId", APP_ID)
            .env("SteamGameId", APP_ID)
            .args(["-steam", "-condebug", "-con_logfile"])
            .arg(&log)
            .spawn()?;
        if quick_chat {
            Command::new(env::current_exe()?)
                .args(["--quick-chat", &child.id().to_string()])
                .arg(&log)
                .spawn()?;
        }
        if use_status {
            return Ok(Some((child.id(), log)));
        }
    } else {
        Command::new(steam.join("steam.exe"))
            .args(["-applaunch", APP_ID])
            .spawn()?;
    }
    Ok(None)
}
