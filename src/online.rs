use crate::{
    deadlock::Mod,
    vpk::{self, Result},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{self, Read},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

#[path = "shared/catalog.rs"]
mod catalog;
mod preview_zip;
pub(crate) mod preview_index;

const CRYGUP_URL: &str = "https://lacrima.crygup.com/assets/mods/";
pub const BUILD_TOOLS_FILE: &str = "crygup's build tools.vpk";

pub(crate) fn installed_hash(root: &Path, item: &Mod) -> Option<String> {
    use sha2::{Digest, Sha256};
    let file = File::open(crate::deadlock::mod_folder(root, item).ok()?.join("pak_dir.vpk")).ok()?;
    let size = file.metadata().ok()?.len();
    if size > catalog::MAX_PACKAGE {
        return None;
    }
    let mut hash = Sha256::new();
    let read = io::copy(&mut file.take(size + 1), &mut hash).ok()?;
    (read == size).then(|| format!("{:x}", hash.finalize()))
}

// Early local installs have no origin. Only exact published copies qualify for an update.
pub fn local_build_tools(root: &Path, item: &Mod) -> Option<Origin> {
    if item.origin.is_some() || item.filename != BUILD_TOOLS_FILE {
        return None;
    }
    let installed = match installed_hash(root, item)?.as_str() {
        "4565da49855dd4fde50530e9aad728c3f31ffb6402185bc0b3962c952fe883d4" => 1796422110,
        "1f546520c6cc15df9221849904af4787727d6f238493471133459abe8e81dadb" => 1796508204,
        _ => return None,
    };
    Some(Origin {
        site: Site::Crygup,
        id: "build_tools".into(),
        gamebanana: None,
        installed_at: Some(installed),
        package: Some(item.filename.clone()),
    })
}

use catalog::{Entry, Release};
use std::sync::{Arc, LazyLock, RwLock};

impl Entry {
    fn listing(&self) -> Listing {
        Listing {
            safe_for_browse: true,
            origin: Origin {
                site: Site::Crygup,
                id: self.id.clone(),
                gamebanana: None,
                installed_at: None,
                package: None,
            },
            name: self.name.clone(),
            detail: self.category.clone(),
            author: Some("crygup".into()),
            thumbnail: None,
            page: None,
            downloadable: true,
            updated: None,
            downloads: 0,
        }
    }
}

pub struct CrygupCatalog {
    pub rows: Vec<Listing>,
    releases: std::collections::HashMap<String, Release>,
    fetched: Option<Instant>,
}

impl CrygupCatalog {
    fn new(mut entries: Vec<Release>) -> Self {
        entries.retain(|r| r.info.id != UNAVAILABLE_RELEASE);
        Self {
            rows: entries.iter().map(|r| r.info.listing()).collect(),
            releases: entries
                .into_iter()
                .map(|r| (r.info.id.clone(), r))
                .collect(),
            fetched: None,
        }
    }
    fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() as u64 > catalog::MAX_BYTES {
            return Err("Catalog too large.".into());
        }
        let rows: Vec<Release> = serde_json::from_slice(bytes)?;
        if rows.is_empty()
            || rows.len() > catalog::MAX_ROWS
            || rows.iter().any(|r| {
                !r.info.valid()
                    || r.updated <= 0
                    || chrono::DateTime::from_timestamp(r.updated, 0).is_none()
                    || r.sha256.len() != 64
                    || !r
                        .sha256
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
        {
            return Err("Invalid crygup catalog.".into());
        }
        let result = Self::new(rows);
        if result.releases.len() != result.rows.len() {
            return Err("Duplicate catalog ID.".into());
        }
        Ok(result)
    }
    pub fn description(&self, id: &str) -> Option<&str> {
        self.releases.get(id).map(|r| r.info.description.as_str())
    }
}

const UNAVAILABLE_RELEASE: &str = "stat_tracker";
const CACHE_FILE: &str = "crygup-catalog-v2.json";
static OWN: LazyLock<RwLock<Arc<CrygupCatalog>>> = LazyLock::new(|| {
    let cached = crate::invite_launch::data_dir()
        .ok()
        .and_then(|dir| fs::read(dir.join(CACHE_FILE)).ok())
        .and_then(|data| CrygupCatalog::parse(&data).ok());
    RwLock::new(Arc::new(cached.unwrap_or_else(|| {
        let seed: Vec<Entry> =
            serde_json::from_slice(include_bytes!("shared/catalog.json")).unwrap();
        CrygupCatalog::new(
            seed.into_iter()
                .map(|info| Release {
                    bytes: None,
                    info,
                    updated: 0,
                    sha256: String::new(),
                })
                .collect(),
        )
    })))
});

pub fn crygup_catalog() -> Arc<CrygupCatalog> {
    OWN.read().unwrap().clone()
}

// Only workers wait on the network. The UI reads the last complete snapshot.
pub fn refresh_crygup(force: bool) -> Result<Arc<CrygupCatalog>> {
    static FETCH: Mutex<()> = Mutex::new(());
    let _lock = FETCH.lock().map_err(|_| "Could not refresh the catalog.")?;
    let current = crygup_catalog();
    if !force
        && current
            .fetched
            .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
    {
        return Ok(current);
    }
    let data = curl(
        &format!("{CRYGUP_URL}catalog-v2.json"),
        catalog::MAX_BYTES,
        20,
        &[],
    )
    .output()?;
    if !data.status.success() {
        return Err("Could not reach the crygup catalog.".into());
    }
    let mut next = CrygupCatalog::parse(&data.stdout)?;
    if let Ok(dir) = crate::invite_launch::data_dir() {
        let path = dir.join(CACHE_FILE);
        if fs::read(&path).ok().as_deref() != Some(&data.stdout) {
            let save = || -> Result<()> {
                use std::io::Write;
                let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
                temp.write_all(&data.stdout)?;
                temp.persist(&path)?;
                Ok(())
            };
            if let Err(e) = save() {
                crate::invite_launch::log_error(&dir, &e);
            }
        }
    }
    next.fetched = Some(Instant::now());
    let next = Arc::new(next);
    *OWN.write().unwrap() = next.clone();
    Ok(next)
}

fn crygup_release(id: &str) -> Result<Release> {
    refresh_crygup(false)?
        .releases
        .get(id)
        .cloned()
        .ok_or_else(|| "No release for this mod.".into())
}

impl Listing {
    pub fn mod_page(&self) -> Option<String> {
        if let Some(url) = self.page.as_ref().filter(|url| is_https(url)) {
            return Some(url.clone());
        }
        let id = checked_id(&self.origin).ok()?;
        match self.origin.site {
            Site::Crygup => Some(format!(
                "https://github.com/crygup/deadlock-mods/tree/main/crygups_{id}"
            )),
            Site::Deadlocker => Some(format!("https://deadlocker.net/mod/{id}")),
            Site::DeadlockMods if id.starts_with("sound_") => {
                let sound = id.strip_prefix("sound_")?.parse::<u64>().ok()?;
                Some(format!("https://gamebanana.com/sounds/{sound}"))
            }
            // Old Deadlock Mods bookmarks can have a numeric ID for either a mod or a sound.
            Site::DeadlockMods if self.origin.gamebanana.is_none() => None,
            Site::GameBanana | Site::DeadlockMods => {
                let id = self.origin.gamebanana.or_else(|| id.parse::<u64>().ok())?;
                Some(format!("https://gamebanana.com/mods/{id}"))
            }
        }
    }

    pub fn from_origin(name: String, origin: Origin) -> Self {
        Self {
            name,
            origin,
            safe_for_browse: false,
            detail: String::new(),
            author: None,
            thumbnail: None,
            page: None,
            downloadable: true,
            updated: None,
            downloads: 0,
        }
    }
    pub fn installed_as(&self, item: &Mod) -> bool {
        item.origin
            .as_ref()
            .is_some_and(|o| o.matches(&self.origin))
            || self.origin.site == Site::Crygup
                && item.origin.is_none()
                && item
                    .filename
                    .strip_prefix("crygup's ")
                    .and_then(|s| s.strip_suffix(".vpk"))
                    .is_some_and(|s| {
                        s.bytes().eq(self
                            .origin
                            .id
                            .bytes()
                            .map(|b| if b == b'_' { b' ' } else { b }))
                    })
    }
}

const LIMIT: u64 = 1024 * 1024 * 1024;
const CREATE_NO_WINDOW: u32 = 0x08000000;
const PAGE_SIZE: usize = 15;

pub use crate::cloud::Site;

impl Site {
    pub const ALL: [Self; 3] = [Self::Deadlocker, Self::DeadlockMods, Self::GameBanana];

    pub fn label(self) -> &'static str {
        match self {
            Self::Crygup => "crygup",
            Self::Deadlocker => "Deadlocker",
            Self::DeadlockMods => "Deadlock Mods",
            Self::GameBanana => "GameBanana",
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Origin {
    pub site: Site,
    pub id: String,
    #[serde(default)]
    pub gamebanana: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
}

impl Origin {
    pub(crate) fn available(&self) -> bool {
        self.site != Site::Crygup || self.id != UNAVAILABLE_RELEASE
    }

    pub fn matches(&self, other: &Self) -> bool {
        (self.site == other.site && self.id == other.id)
            || self
                .gamebanana
                .is_some_and(|id| other.gamebanana == Some(id))
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Listing {
    #[serde(default)]
    pub safe_for_browse: bool,
    pub origin: Origin,
    pub name: String,
    pub detail: String,
    pub author: Option<String>,
    pub thumbnail: Option<String>,
    pub page: Option<String>,
    pub downloadable: bool,
    pub updated: Option<chrono::DateTime<chrono::Utc>>,
    pub(crate) downloads: u64,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub enum Sort {
    #[default]
    Recommended,
    Downloads,
    Updated,
}

impl Sort {
    pub const ALL: [Self; 3] = [Self::Recommended, Self::Downloads, Self::Updated];

    pub fn label(self) -> &'static str {
        match self {
            Self::Recommended => "Recommended",
            Self::Downloads => "Most downloaded",
            Self::Updated => "Recently updated",
        }
    }
}

fn timestamp(value: Option<&str>) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(value?)
        .ok()
        .map(|value| value.to_utc())
}

pub struct Details {
    pub author: Option<String>,
    pub description: String,
    pub images: Vec<String>,
    pub page: Option<String>,
}

#[derive(Clone)]
pub struct Results {
    pub rows: Vec<Listing>,
    pub more: bool,
    pub errors: Vec<String>,
    pub heroes: Vec<Hero>,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Category {
    pub label: &'static str,
    name: &'static str,
}

pub const CATEGORIES: &[Category] = &[
    Category {
        label: "Skins",
        name: "Skins",
    },
    Category {
        label: "HUD",
        name: "HUD",
    },
    Category {
        label: "Quality of Life",
        name: "Quality of Life/Fixes",
    },
    Category {
        label: "Model Replacement",
        name: "Model Replacement",
    },
    Category {
        label: "Gameplay",
        name: "Gameplay Modifications",
    },
    Category {
        label: "Maps",
        name: "Maps",
    },
    Category {
        label: "Animations",
        name: "Animations",
    },
    Category {
        label: "Ability Sounds",
        name: "Abilities",
    },
    Category {
        label: "Voice Lines",
        name: "VOs",
    },
    Category {
        label: "Music",
        name: "In-Game Music",
    },
    Category {
        label: "Other",
        name: "Other/Misc",
    },
];

#[derive(Clone, Deserialize, PartialEq)]
pub struct Hero {
    id: String,
    pub name: String,
}

impl Hero {
    pub fn named(name: &str) -> Self {
        Self {
            id: name.to_lowercase(),
            name: name.to_owned(),
        }
    }
}

#[derive(Clone, Default)]
pub struct Filters {
    pub hide_nsfw: bool,
    pub categories: Vec<Category>,
    pub heroes: Vec<Hero>,
}

impl Filters {
    fn matches(&self, category: Option<&str>, hero: Option<&str>) -> bool {
        (self.categories.is_empty()
            || category.is_some_and(|name| {
                self.categories.iter().any(|c| {
                    name.eq_ignore_ascii_case(c.name) || name.eq_ignore_ascii_case(c.label)
                })
            }))
            && (self.heroes.is_empty()
                || hero.is_some_and(|value| {
                    self.heroes.iter().any(|h| {
                        value.eq_ignore_ascii_case(&h.id)
                            || value.eq_ignore_ascii_case(&h.name)
                            || value.eq_ignore_ascii_case(
                                h.name.strip_prefix("The ").unwrap_or(&h.name),
                            )
                    })
                }))
    }

    // Deadlocker accepts one value per field. Split small sets into disjoint
    // queries, then match any remaining selections on the returned metadata.
    fn deadlocker_queries(&self) -> Vec<Self> {
        let mut queries = vec![self.clone()];
        if (2..=4).contains(&self.heroes.len()) {
            queries = self
                .heroes
                .iter()
                .map(|hero| Self {
                    heroes: vec![hero.clone()],
                    ..self.clone()
                })
                .collect();
        }
        if self.categories.len() > 1 && queries.len() * self.categories.len() <= 4 {
            queries = queries
                .into_iter()
                .flat_map(|query| {
                    self.categories.iter().map(move |category| Self {
                        categories: vec![*category],
                        ..query.clone()
                    })
                })
                .collect();
        }
        queries
    }
}

pub(crate) fn system_tool(name: &str) -> Command {
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let mut command = Command::new(PathBuf::from(system).join("System32").join(name));
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

pub(crate) fn curl_options(url: &str, max_size: u64, seconds: u32) -> Command {
    let mut command = system_tool("curl.exe");
    command.args([
        "--disable",
        "--globoff",
        "--silent",
        "--show-error",
        "--fail",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-redirs",
        if url.starts_with("https://lacrima.crygup.com/")
            || url.starts_with("https://api.github.com/repos/crygup/lacrima/")
        {
            "0"
        } else {
            "5"
        },
        "--connect-timeout",
        "8",
        "--max-time",
        &seconds.to_string(),
        "--max-filesize",
        &max_size.to_string(),
        "--user-agent",
        "lacrima",
        "--get",
    ]);
    command
}

pub(crate) fn curl(url: &str, max_size: u64, seconds: u32, params: &[(&str, &str)]) -> Command {
    let mut command = curl_options(url, max_size, seconds);
    for (key, value) in params {
        command
            .arg("--data-urlencode")
            .arg(format!("{key}={value}"));
    }
    command.arg("--").arg(url);
    command
}

pub(crate) fn json<T: DeserializeOwned>(url: &str, params: &[(&str, &str)]) -> Result<T> {
    let output = curl(url, 32 * 1024 * 1024, 25, params).output()?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let code = output.status.code();
        if matches!(code, Some(6 | 7 | 18 | 28 | 52 | 55 | 56))
            || (code == Some(22)
                && matches!(error.split_whitespace().last(), Some("500" | "502" | "503" | "504")))
        {
            return Err(io::Error::new(io::ErrorKind::ConnectionAborted, error).into());
        }
        return Err(error.into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

#[derive(Deserialize)]
struct DeadlockerPage {
    mods: Vec<DeadlockerMod>,
    total: usize,
}

#[derive(Deserialize)]
struct DeadlockerMod {
    is_nsfw: Option<bool>,
    id: String,
    title: String,
    gb_category: Option<String>,
    character_id: Option<String>,
    gamebanana_id: Option<u64>,
    description: Option<String>,
    author: Option<String>,
    main_image: Option<String>,
    gb_downloads: Option<u64>,
    downloads: Option<u64>,
    gb_updated_at: Option<String>,
    updated_at: Option<String>,
    created_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DmmMod {
    #[serde(rename = "isNSFW")]
    is_nsfw: Option<bool>,
    remote_id: String,
    name: String,
    author: Option<String>,
    hero: Option<String>,
    category: Option<String>,
    downloadable: bool,
    thumbnail_url: Option<String>,
    #[serde(default, rename = "images", deserialize_with = "first_image")]
    cover: Option<String>,
    remote_url: Option<String>,
    download_count: Option<u64>,
    remote_updated_at: Option<String>,
    remote_added_at: Option<String>,
}

// GameBanana assigns Mod and Sound IDs separately. Only Mod IDs can be
// shared with other catalogs in the existing bookmark and account format.
fn banana_link(url: &str) -> Option<(&'static str, u64)> {
    let (kind, id) = url.strip_prefix("https://gamebanana.com/")?.split_once('/')?;
    let model = match kind {
        "mods" => "Mod",
        "sounds" => "Sound",
        _ => return None,
    };
    let id = id.trim_end_matches('/').parse::<u64>().ok()?;
    (id > 0).then_some((model, id))
}

fn linked_listing(input: &str, hide_nsfw: bool) -> Result<Listing> {
    let link = input.trim().split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    if let Some(row) = crygup_catalog().rows.iter().find(|r| r.mod_page().as_deref() == Some(link)) {
        return Ok(row.clone());
    }
    if let Some(id) = link.strip_prefix("https://deadlocker.net/mod/") {
        let mut origin = Origin { site: Site::Deadlocker, id: id.into(), gamebanana: None, installed_at: None, package: None };
        let id = checked_id(&origin)?;
        let data: serde_json::Value = json(&format!("https://deadlocker.net/api/v1/mods/{id}"), &[])?;
        let item = &data["mod"];
        if item["id"] != id || !item["deleted_at"].is_null() { return Err("This Deadlocker mod is unavailable.".into()); }
        origin.gamebanana = item["gamebanana_id"].as_u64();
        let mut row = Listing::from_origin(item["title"].as_str().ok_or("Missing mod title.")?.into(), origin);
        row.safe_for_browse = item["is_nsfw"] == false;
        row.thumbnail = item["main_image"].as_str().map(small_image);
        row.author = item["author"].as_str().map(str::to_owned);
        row.detail = item["gb_category"].as_str().unwrap_or_default().into();
        return Ok(row)
    }
    let source = banana_link(link).or_else(|| {
        ["https://deadlockmods.com/mod/", "https://deadlockmods.app/mod/"].iter()
            .find_map(|prefix| link.strip_prefix(prefix)).and_then(|s| s.parse::<u64>().ok()).map(|id| ("Mod", id))
    }).ok_or("Paste a GameBanana, Deadlocker, Deadlock Mods, or crygup mod page link.")?;
    let (model,id) = source;
    let data = banana_profile(model,id)?;
    let mut row = Listing::from_origin(data["_sName"].as_str().ok_or("Missing mod title.")?.into(), index_origin(Site::GameBanana,model,id));
    row.safe_for_browse = data["_bHasContentRatings"] == false && data["_sInitialVisibility"].as_str()==Some("show");
    if hide_nsfw && data["_bHasContentRatings"].is_null() && data["_sInitialVisibility"] == "show" {
        // GameBanana puts the content rating on its search record for some listings.
        let records: BananaPage = json("https://gamebanana.com/apiv11/Util/Search/Results", &[
            ("_sModelName", model), ("_idGameRow", "20948"), ("_sSearchString", &row.name),
        ])?;
        row.safe_for_browse = records.rows.iter().any(|item| item.id == id && item.model == model
            && item.rated == Some(false) && item.visibility.as_deref() == Some("show"));
    }
    row.detail = data["_aRootCategory"]["_sName"].as_str().unwrap_or_default().into();
    let details = banana_details(data)?;
    row.author = details.author;
    row.thumbnail = details.images.first().cloned();
    row.page = details.page;
    Ok(row)
}

fn index_origin(site: Site, model: &str, id: u64) -> Origin {
    let sound = model == "Sound";
    Origin {
        site: if sound { Site::DeadlockMods } else { site },
        id: if sound { format!("sound_{id}") } else { id.to_string() },
        gamebanana: (!sound).then_some(id),
        installed_at: None,
        package: None,
    }
}

fn use_index(filters: &Filters, sort: Sort) -> bool {
    !filters.categories.is_empty() || !filters.heroes.is_empty() || sort != Sort::Recommended
}

// Details fetch the full gallery separately. Keep just the cover in the search index.
fn first_image<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> std::result::Result<Option<String>, D::Error> {
    Ok(Vec::<String>::deserialize(de)?.into_iter().next())
}

#[derive(Deserialize)]
struct BananaPage {
    #[serde(rename = "_aRecords", default)]
    rows: Vec<BananaMod>,
    #[serde(rename = "_aMetadata")]
    meta: BananaMeta,
}

#[derive(Deserialize)]
struct BananaMeta {
    #[serde(rename = "_bIsComplete")]
    complete: bool,
}

#[derive(Deserialize)]
struct BananaMod {
    #[serde(rename = "_bHasContentRatings")]
    rated: Option<bool>,
    #[serde(rename = "_sInitialVisibility")]
    visibility: Option<String>,
    #[serde(rename = "_idRow")]
    id: u64,
    #[serde(rename = "_sName")]
    name: String,
    #[serde(rename = "_sModelName")]
    model: String,
    #[serde(rename = "_bHasFiles", default)]
    downloadable: bool,
    #[serde(rename = "_aSubmitter")]
    author: Option<BananaAuthor>,
    #[serde(rename = "_aPreviewMedia")]
    media: Option<BananaMedia>,
    #[serde(rename = "_sProfileUrl")]
    page: Option<String>,
    #[serde(rename = "_aRootCategory")]
    category: Option<BananaAuthor>,
    #[serde(rename = "_tsDateUpdated")]
    updated: Option<i64>,
    #[serde(rename = "_tsDateModified")]
    modified: Option<i64>,
    #[serde(rename = "_tsDateAdded")]
    added: Option<i64>,
}

#[derive(Deserialize)]
struct BananaAuthor {
    #[serde(rename = "_sName")]
    name: String,
}

#[derive(Deserialize)]
struct BananaMedia {
    #[serde(rename = "_aImages", default)]
    images: Vec<BananaImage>,
}

#[derive(Deserialize)]
struct BananaImage {
    #[serde(rename = "_sBaseUrl")]
    base: Option<String>,
    #[serde(rename = "_sFile")]
    file: Option<String>,
    #[serde(rename = "_sFile100")]
    thumb: Option<String>,
    #[serde(rename = "_sFile530")]
    preview: Option<String>,
}

impl BananaImage {
    fn url(&self, small: bool) -> Option<String> {
        let base = self.base.as_deref()?;
        let file = if small {
            self.thumb.as_ref()
        } else {
            self.preview.as_ref()
        }
        .filter(|file| !file.is_empty())
        .or(self.file.as_ref())?;
        Some(format!("{base}/{file}"))
    }
}

fn deadlocker_author(
    author: Option<String>,
    title: &str,
    description: Option<&str>,
) -> Option<String> {
    author.filter(|name| !name.trim().is_empty()).or_else(|| {
        description?
            .strip_prefix(title)?
            .strip_prefix(" by ")
            .filter(|name| !name.trim().is_empty())
            .map(str::to_owned)
    })
}

fn small_image(url: &str) -> String {
    if let Some(file) = url.strip_prefix("https://images.gamebanana.com/img/ss/mods/")
        && !file.contains(['/', '?', '#'])
        && !["100-90_", "220-90_", "530-90_"]
            .iter()
            .any(|prefix| file.starts_with(prefix))
    {
        return format!("https://images.gamebanana.com/img/ss/mods/100-90_{file}");
    }
    url.to_owned()
}

static DMM_CACHE: Mutex<Option<(Instant, Vec<DmmMod>)>> = Mutex::new(None);

#[derive(Deserialize)]
struct HeroCatalog {
    #[serde(alias = "characters")]
    heroes: Vec<Hero>,
}

fn heroes() -> Vec<Hero> {
    static CACHE: Mutex<Option<Vec<Hero>>> = Mutex::new(None);
    let Ok(mut cache) = CACHE.lock() else {
        return Vec::new();
    };
    if let Some(heroes) = &*cache {
        return heroes.clone();
    }
    let response: Result<HeroCatalog> = json("https://deadlocker.net/api/v1/characters", &[])
        .or_else(|_| {
            let mut fallback: HeroCatalog = json("https://deadlockmods.app/v1/taxonomy.json", &[])?;
            for hero in &mut fallback.heroes {
                hero.id = if hero.id == "doorman" {
                    "the doorman".into()
                } else {
                    hero.name.to_lowercase()
                };
            }
            Ok(fallback)
        });
    let Ok(mut response) = response else {
        return Vec::new();
    };
    response.heroes.sort_by_key(|hero| hero.name.to_lowercase());
    *cache = Some(response.heroes.clone());
    response.heroes
}

fn list(
    site: Site,
    query: &str,
    page: usize,
    filters: &Filters,
    sort: Sort,
) -> Result<(Vec<Listing>, bool)> {
    let page_text = page.to_string();
    let local_filter =
        site == Site::Deadlocker && (filters.categories.len() > 1 || filters.heroes.len() > 1);
    let limit = if sort == Sort::Updated || local_filter {
        100
    } else {
        PAGE_SIZE
    };
    let limit_text = limit.to_string();
    let mut args = vec![("page", page_text.as_str()), ("limit", limit_text.as_str())];
    match site {
        Site::Deadlocker => {
            if !query.is_empty() {
                args.push(("search", query));
            }
            if let [category] = filters.categories.as_slice() {
                args.push(("category", category.name));
            }
            if let [hero] = filters.heroes.as_slice() {
                args.push(("character_id", &hero.id));
            }
            match sort {
                Sort::Downloads => args.push(("sort", "downloads")),
                Sort::Updated => args.extend([("sort", "newest"), ("recently_updated", "true")]),
                Sort::Recommended => {}
            }
            let result: DeadlockerPage = json("https://deadlocker.net/api/v1/mods", &args)?;
            let rows = result
                .mods
                .into_iter()
                .filter(|m| !filters.hide_nsfw || m.is_nsfw == Some(false))
                .filter(|m| filters.matches(m.gb_category.as_deref(), m.character_id.as_deref()))
                .map(|item| Listing {
                    safe_for_browse: item.is_nsfw == Some(false),
                    author: deadlocker_author(
                        item.author,
                        &item.title,
                        item.description.as_deref(),
                    ),
                    thumbnail: item.main_image.as_deref().map(small_image),
                    page: Some(format!("https://deadlocker.net/mod/{}", item.id)),
                    origin: Origin {
                        site,
                        id: item.id,
                        gamebanana: item.gamebanana_id,
                        installed_at: None,
                        package: None,
                    },
                    name: item.title,
                    detail: item.gb_category.unwrap_or_default(),
                    downloadable: true,
                    downloads: item
                        .gb_downloads
                        .filter(|&count| count > 0)
                        .or(item.downloads)
                        .unwrap_or_default(),
                    updated: timestamp(item.gb_updated_at.as_deref())
                        .or_else(|| timestamp(item.updated_at.as_deref()))
                        .or_else(|| timestamp(item.created_at.as_deref())),
                })
                .collect();
            // shortcut: rank one recent-result batch until Deadlocker offers an update-date sort.
            Ok((
                rows,
                (local_filter || sort != Sort::Updated) && page * limit < result.total,
            ))
        }
        // The index also includes GameBanana's category and hero metadata.
        Site::DeadlockMods | Site::GameBanana
            if site == Site::DeadlockMods || use_index(filters, sort) =>
        {
            let mut cache = DMM_CACHE
                .lock()
                .map_err(|_| "Could not read the mod catalog cache.")?;
            if cache
                .as_ref()
                .is_none_or(|(loaded, _)| loaded.elapsed() >= Duration::from_secs(600))
            {
                *cache = Some((
                    Instant::now(),
                    json("https://api.deadlockmods.app/api/v2/mods", &[])?,
                ));
            }
            let query = query.to_lowercase();
            let (_, items) = cache.as_ref().unwrap();
            let mut rows: Vec<_> = items
                .iter()
                .filter(|item| {
                    (!filters.hide_nsfw || item.is_nsfw == Some(false))
                        && filters.matches(item.category.as_deref(), item.hero.as_deref())
                        && (item.name.to_lowercase().contains(&query)
                            || item
                                .author
                                .as_ref()
                                .is_some_and(|author| author.to_lowercase().contains(&query)))
                })
                .filter_map(|item| {
                    let (model, id) = banana_link(item.remote_url.as_deref()?)?;
                    (item.remote_id.parse::<u64>().ok()? == id).then_some((item, model, id))
                })
                .collect();
            match sort {
                Sort::Downloads => rows.sort_by_key(|(item, _, _)| std::cmp::Reverse(item.download_count)),
                Sort::Updated => {
                    rows.sort_by_cached_key(|(item, _, _)| std::cmp::Reverse(dmm_update(item)))
                }
                Sort::Recommended => {}
            }
            let more = page * PAGE_SIZE < rows.len();
            let visible = rows
                .into_iter()
                .skip((page - 1) * PAGE_SIZE)
                .take(PAGE_SIZE)
                .map(|(item, model, id)| Listing {
                    safe_for_browse: item.is_nsfw == Some(false),
                    origin: index_origin(site, model, id),
                    name: item.name.clone(),
                    detail: item.category.clone().unwrap_or_default(),
                    author: item.author.clone(),
                    thumbnail: item
                        .thumbnail_url
                        .as_ref()
                        .filter(|url| !url.is_empty())
                        .cloned()
                        .or_else(|| item.cover.as_deref().map(small_image)),
                    page: item.remote_url.clone(),
                    downloadable: item.downloadable,
                    downloads: item.download_count.unwrap_or_default(),
                    updated: dmm_update(item),
                })
                .collect();
            Ok((visible, more))
        }
        Site::GameBanana => {
            let mut args = vec![("_nPage", page_text.as_str())];
            let url = if query.is_empty() {
                "https://gamebanana.com/apiv11/Game/20948/Subfeed"
            } else {
                args.extend([("_idGameRow", "20948"), ("_sSearchString", query)]);
                "https://gamebanana.com/apiv11/Util/Search/Results"
            };
            let result: BananaPage = json(url, &args)?;
            let rows = result
                .rows
                .into_iter()
                .filter(|item| {
                    matches!(item.model.as_str(), "Mod" | "Sound")
                        && (!filters.hide_nsfw
                            || (item.rated == Some(false)
                                && item.visibility.as_deref() == Some("show")))
                })
                .map(|item| Listing {
                    safe_for_browse: item.rated == Some(false)
                        && item.visibility.as_deref() == Some("show"),
                    origin: index_origin(site, &item.model, item.id),
                    name: item.name,
                    detail: item.category.map(|c| c.name).unwrap_or_default(),
                    author: item.author.map(|a| a.name),
                    thumbnail: item
                        .media
                        .and_then(|media| media.images.iter().find_map(|image| image.url(true))),
                    page: item
                        .page
                        .or_else(|| Some(format!("https://gamebanana.com/{}/{}", if item.model == "Sound" { "sounds" } else { "mods" }, item.id))),
                    downloadable: item.downloadable,
                    downloads: 0,
                    updated: item
                        .updated
                        .into_iter()
                        .chain(item.modified)
                        .chain(item.added)
                        .filter(|&seconds| seconds > 0)
                        .max()
                        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0)),
                })
                .collect();
            Ok((rows, !result.meta.complete))
        }
        Site::Crygup => return Err("Use the crygup catalog.".into()),
        Site::DeadlockMods => unreachable!("Deadlock Mods uses the catalog index"),
    }
}

fn dmm_update(item: &DmmMod) -> Option<chrono::DateTime<chrono::Utc>> {
    timestamp(item.remote_updated_at.as_deref())
        .or_else(|| timestamp(item.remote_added_at.as_deref()))
}

#[derive(Clone)]
struct Feed {
    site: Site,
    filters: Filters,
    next: usize,
    more: bool,
    rows: VecDeque<Listing>,
}

#[derive(Clone)]
pub struct Search {
    pub cancel: Arc<std::sync::atomic::AtomicBool>,
    hide_nsfw: bool,
    feeds: Vec<Feed>,
    query: String,
    sort: Sort,
}

impl Search {
    pub fn new(sites: &[Site], query: String, filters: Filters, sort: Sort) -> Self {
        let mut feeds = Vec::new();
        for site in Site::ALL {
            if !sites.is_empty() && !sites.contains(&site) {
                continue;
            }
            if site == Site::GameBanana && use_index(&filters, sort)
                && (sites.is_empty() || sites.contains(&Site::DeadlockMods))
            {
                continue; // Both feeds would return the same index.
            }
            let queries = if site == Site::Deadlocker {
                filters.deadlocker_queries()
            } else {
                vec![filters.clone()]
            };
            feeds.extend(queries.into_iter().map(|filters| Feed {
                site,
                filters,
                next: 1,
                more: true,
                rows: VecDeque::new(),
            }));
        }
        Self {
            feeds,
            hide_nsfw: filters.hide_nsfw,
            query,
            sort,
            cancel: Default::default(),
        }
    }

    fn refill(&mut self, errors: &mut Vec<String>, first: &mut Option<&dyn Fn(&[Listing])>) {
        let (query, sort) = (&self.query, self.sort);
        std::thread::scope(|scope| {
            let jobs: Vec<_> = self
                .feeds
                .iter_mut()
                .filter(|feed| feed.more && feed.rows.is_empty())
                .map(|feed| {
                    let (site, page, filters) = (feed.site, feed.next, feed.filters.clone());
                    (
                        feed,
                        scope.spawn(move || list(site, query, page, &filters, sort)),
                    )
                })
                .collect();
            for (feed, job) in jobs {
                feed.more = false;
                match job.join() {
                    Ok(Ok((mut rows, more))) => {
                        match sort {
                            Sort::Downloads => {
                                rows.sort_by_key(|row| std::cmp::Reverse(row.downloads))
                            }
                            Sort::Updated => rows.sort_by_key(|row| std::cmp::Reverse(row.updated)),
                            Sort::Recommended => {}
                        }
                        if !rows.is_empty() && let Some(preview) = first.take() {
                            preview(&rows[..rows.len().min(PAGE_SIZE)]);
                        }
                        feed.next += 1;
                        feed.more = more;
                        feed.rows = rows.into();
                    }
                    Ok(Err(error)) => errors.push(format!("{}: {error}", feed.site.label())),
                    Err(_) => errors.push(format!("{} did not respond.", feed.site.label())),
                }
            }
        });
    }

    pub fn load_page(&mut self, mut first: Option<&dyn Fn(&[Listing])>) -> Results {
        if self.query.contains("://") {
            let result = linked_listing(&self.query, self.hide_nsfw);
            let (rows, errors) = match result {
                Ok(row) if !self.hide_nsfw || row.safe_for_browse => (vec![row], vec![]),
                Ok(_) => (vec![], vec!["This listing is hidden by your content filter.".into()]),
                Err(e) => (vec![], vec![e.to_string()]),
            };
            return Results { rows, errors, more: false, heroes: vec![] };
        }
        std::thread::scope(|scope| {
            let hero_job = scope.spawn(heroes);
            let mut rows = Vec::new();
            let mut errors = Vec::new();
            if self.sort == Sort::Recommended {
                while !self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    self.refill(&mut errors, &mut first);
                    for feed in &mut self.feeds {
                        let count = feed.rows.len().min(PAGE_SIZE);
                        rows.extend(feed.rows.drain(..count));
                    }
                    if !rows.is_empty() || !self.feeds.iter().any(|feed| feed.more) {
                        break;
                    }
                }
            } else {
                while rows.len() < PAGE_SIZE
                    && !self.cancel.load(std::sync::atomic::Ordering::Relaxed)
                {
                    self.refill(&mut errors, &mut None);
                    let sort = self.sort;
                    let head = self
                        .feeds
                        .iter_mut()
                        .filter(|feed| !feed.rows.is_empty())
                        .max_by(|left, right| {
                            let left = &left.rows[0];
                            let right = &right.rows[0];
                            if sort == Sort::Downloads {
                                left.downloads.cmp(&right.downloads)
                            } else {
                                left.updated.cmp(&right.updated)
                            }
                        });
                    if let Some(head) = head {
                        rows.push(head.rows.pop_front().unwrap());
                    } else if !self.feeds.iter().any(|feed| feed.more) {
                        break;
                    }
                }
            }
            Results {
                rows,
                more: self
                    .feeds
                    .iter()
                    .any(|feed| feed.more || !feed.rows.is_empty()),
                errors,
                heroes: hero_job.join().unwrap_or_default(),
            }
        })
    }
}

#[derive(Deserialize)]
struct LockerDetailsResponse {
    #[serde(rename = "mod")]
    item: LockerDetails,
}

#[derive(Deserialize)]
struct LockerDetails {
    author: Option<String>,
    description: Option<String>,
    gamebanana_id: Option<u64>,
    mod_link: Option<String>,
    main_image: Option<String>,
    #[serde(default)]
    additional_images: Vec<String>,
}

#[derive(Deserialize)]
struct BananaDetails {
    #[serde(rename = "_aSubmitter")]
    author: Option<BananaAuthor>,
    #[serde(rename = "_sText")]
    text: Option<String>,
    #[serde(rename = "_sDescription")]
    description: Option<String>,
    #[serde(rename = "_sProfileUrl")]
    page: Option<String>,
    #[serde(rename = "_aPreviewMedia")]
    media: Option<BananaMedia>,
}

fn banana_details(data: serde_json::Value) -> Result<Details> {
    let item: BananaDetails = serde_json::from_value(data)?;
    Ok(Details {
        author: item.author.map(|author| author.name),
        description: item
            .text
            .filter(|text| !text.trim().is_empty())
            .or(item.description)
            .unwrap_or_default(),
        page: item.page,
        images: item
            .media
            .into_iter()
            .flat_map(|media| media.images)
            .filter_map(|image| image.url(false))
            .collect(),
    })
}

fn checked_id(origin: &Origin) -> Result<&str> {
    let id = &origin.id;
    if !origin.available() { return Err("This mod is unavailable in this version of Lacrima.".into()); }
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err("The catalog returned an invalid mod ID.".into());
    }
    Ok(id)
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Required {
    pub id: u64,
    pub name: String,
}

impl Required {
    pub fn listing(&self) -> Listing {
        Listing::from_origin(
            self.name.clone(),
            Origin {
                site: Site::GameBanana,
                id: self.id.to_string(),
                gamebanana: Some(self.id),
                package: None,
                installed_at: None,
            },
        )
    }
}

fn requirements(data: &serde_json::Value) -> Vec<Required> {
    let mut found = Vec::<Required>::new();
    for r in data["_aRequirements"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(data["dependencies"].as_array().into_iter().flatten())
    {
        let (level, url, name) = if r.is_array() {
            (&r[4], &r[1], &r[0])
        } else {
            (&r["level"], &r["url"], &r["label"])
        };
        if !level
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("required"))
        {
            continue;
        }
        let Some(id) = url
            .as_str()
            .and_then(|s| s.strip_prefix("https://gamebanana.com/mods/"))
            .and_then(|s| s.trim_end_matches('/').parse::<u64>().ok())
            .filter(|&id| id > 0)
        else {
            continue;
        };
        if found.iter().any(|r| r.id == id) {
            continue;
        }
        let name = name.as_str().unwrap_or("").trim();
        found.push(Required {
            id,
            name: if name.is_empty() {
                format!("GameBanana mod {id}")
            } else {
                name.chars().take(160).collect()
            },
        });
    }
    found
}

#[derive(Default)]
pub struct ReleaseInfo {
    pub updated: Option<i64>,
    pub required: Option<Vec<Required>>,
    pub sha256: Option<String>,
}

pub fn release_info(origin: &Origin) -> Result<ReleaseInfo> {
    if origin.site == Site::Crygup {
        let release = crygup_release(checked_id(origin)?)?;
        return Ok(ReleaseInfo {
            updated: Some(release.updated),
            required: Some(vec![]),
            sha256: Some(release.sha256),
        });
    }
    let record = community_record(&mut origin.clone(), None)?;
    Ok(ReleaseInfo {
        updated: record.updated,
        required: Some(requirements(&record.data)),
        sha256: None,
    })
}

pub fn details(listing: &Listing) -> Result<Details> {
    let id = checked_id(&listing.origin)?;
    let mut details = match listing.origin.site {
        Site::Crygup => Details {
            description: crygup_catalog()
                .description(id)
                .ok_or("Unknown mod.")?
                .into(),
            author: Some("crygup".into()),
            images: vec![],
            page: None,
        },
        Site::DeadlockMods | Site::GameBanana => {
            let record = community_record(&mut listing.origin.clone(), listing.page.as_deref())?;
            banana_details(record.data)?
        }
        Site::Deadlocker => {
            let response: LockerDetailsResponse =
                json(&format!("https://deadlocker.net/api/v1/mods/{id}"), &[])?;
            let item = response.item;
            let mut images: Vec<_> = item
                .main_image
                .into_iter()
                .chain(item.additional_images)
                .collect();
            let mut author =
                deadlocker_author(item.author, &listing.name, item.description.as_deref());
            let mut description = item.description.unwrap_or_default();
            let source = locker_source(item.gamebanana_id, item.mod_link.as_deref())?;
            let mut page = listing.page.clone().or(item.mod_link);
            if let Some((model, id)) = source
                && let Ok(original) = banana_profile(model, id).and_then(banana_details)
            {
                author = original.author.or(author);
                if !original.description.is_empty() {
                    description = original.description;
                }
                if images.is_empty() {
                    images = original.images;
                }
                page = page.or(original.page);
            }
            Details {
                author,
                description,
                page,
                images,
            }
        }
    };
    details.author = details
        .author
        .filter(|author| !author.trim().is_empty())
        .or_else(|| listing.author.clone());
    details.page = details
        .page
        .filter(|url| is_https(url))
        .or_else(|| listing.page.clone().filter(|url| is_https(url)));
    // Use each source's preview order and skip exact duplicate URLs.
    let mut seen = std::collections::HashSet::new();
    details
        .images
        .retain(|url| is_https(url) && seen.insert(url.clone()));
    details.description = description_text(&details.description);
    Ok(details)
}

fn description_text(html: &str) -> String {
    let html: String = html.chars().take(24_000).collect();
    html2text::from_read_with_decorator(
        html.as_bytes(),
        1000,
        html2text::render::TrivialDecorator::new(),
    )
    .unwrap_or_default()
    .trim()
    .to_owned()
}

pub fn is_https(url: &str) -> bool {
    url.strip_prefix("https://")
        .is_some_and(|rest| !rest.is_empty())
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub fn image_bytes(url: &str) -> Result<Vec<u8>> {
    if !is_https(url) {
        return Err("The preview does not use HTTPS.".into());
    }
    let output = curl(url, 12 * 1024 * 1024, 15, &[]).output()?;
    if !output.status.success() {
        return Err("Could not download the preview.".into());
    }
    Ok(output.stdout)
}

fn supported(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [".vpk", ".zip", ".7z", ".rar"]
        .iter()
        .any(|ext| name.ends_with(ext))
}

fn locker_source(id: Option<u64>, link: Option<&str>) -> Result<Option<(&'static str, u64)>> {
    let source = link.and_then(banana_link);
    if let (Some(id), Some((_, linked))) = (id, source)
        && id != linked
    {
        return Err("Deadlocker returned conflicting GameBanana IDs.".into());
    }
    Ok(source.or_else(|| id.map(|id| ("Mod", id))))
}

fn banana_profile(model: &str, id: u64) -> Result<serde_json::Value> {
    let data: serde_json::Value =
        json(&format!("https://gamebanana.com/apiv11/{model}/{id}/ProfilePage"), &[])?;
    if id == 0 || data["_idRow"] != id || data["_aGame"]["_idRow"] != 20948
        || data["_sProfileUrl"].as_str().and_then(banana_link) != Some((model, id))
        || data["_bIsTrashed"] == true || data["_bIsWithheld"] == true
    {
        return Err("GameBanana could not verify this Deadlock listing.".into());
    }
    Ok(data)
}

struct CommunityRecord {
    data: serde_json::Value,
    updated: Option<i64>,
    preferred: Option<String>,
}

fn community_record(origin: &mut Origin, page: Option<&str>) -> Result<CommunityRecord> {
    let id = checked_id(origin)?;
    let mut preferred = None;
    let (model, gb) = match origin.site {
        Site::Crygup => return Err("Use the crygup catalog.".into()),
        Site::Deadlocker => {
            let data: serde_json::Value = match json(&format!("https://deadlocker.net/api/v1/mods/{id}"), &[]) {
                Ok(data) => data,
                Err(e) => {
                    if let Some(gb) = origin.gamebanana
                        && e.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::ConnectionAborted)
                    {
                        let record = community_record(&mut index_origin(Site::GameBanana, "Mod", gb), None)?;
                        if active_files(&record.data).take(2).count() == 1 {
                            return Ok(record);
                        }
                    }
                    return Err(e);
                }
            };
            let item = &data["mod"];
            if item["id"] != id || !item["deleted_at"].is_null() {
                return Err("Deadlocker could not verify this listing.".into());
            }
            preferred = item["download_url"].as_str().map(str::to_owned);
            match locker_source(item["gamebanana_id"].as_u64(), item["mod_link"].as_str())? {
                Some(source) => source,
                None if origin.gamebanana.is_none() => return Ok(CommunityRecord {
                    updated: timestamp(item["source_info"]["updated_at"].as_str())
                        .or_else(|| timestamp(item["updated_at"].as_str())).map(|t| t.timestamp()),
                    data,
                    preferred,
                }),
                None => return Err("Deadlocker removed the original mod source.".into()),
            }
        }
        Site::DeadlockMods if id.starts_with("sound_") => ("Sound", id[6..].parse()?),
        Site::DeadlockMods | Site::GameBanana => {
            let gb = id.parse::<u64>()?;
            let source = if origin.site == Site::DeadlockMods && page.is_none() {
                // Older saved copies use a numeric ID even for sounds.
                let data: serde_json::Value =
                    json(&format!("https://api.deadlockmods.app/api/v2/mods/{id}"), &[])?;
                data["remoteUrl"].as_str().and_then(banana_link)
                    .ok_or("Deadlock Mods could not verify this listing.")?
            } else {
                page.and_then(banana_link).unwrap_or(("Mod", gb))
            };
            if source.1 != gb {
                return Err("The catalog returned a different mod ID.".into());
            }
            source
        }
    };
    if origin.gamebanana.is_some_and(|known| known != gb) {
        return Err("The original GameBanana source changed.".into());
    }
    let data = banana_profile(model, gb)?;
    if model == "Sound" && origin.site != Site::Deadlocker {
        origin.site = Site::DeadlockMods;
        origin.id = format!("sound_{gb}");
    }
    origin.gamebanana = (model == "Mod").then_some(gb);
    // Authors can replace a file without posting a separate update.
    let updated = selected_file(&data, preferred.as_deref())
        .and_then(|file| file["_tsDateAdded"].as_i64())
        .into_iter()
        .chain(data["_tsDateUpdated"].as_i64())
        .chain(data["_tsDateAdded"].as_i64())
        .filter(|t| *t > 0)
        .max();
    Ok(CommunityRecord { data, updated, preferred })
}

fn active_files(data: &serde_json::Value) -> impl Iterator<Item = &serde_json::Value> {
    data["_aFiles"].as_array().into_iter().flatten().filter(|file| {
        file["_bIsArchived"] != true && file["_sFile"].as_str().is_some_and(supported)
    })
}

fn selected_file<'a>(data: &'a serde_json::Value, preferred: Option<&str>) -> Option<&'a serde_json::Value> {
    let mut files = active_files(data);
    // Use the mirror's choice only while it still appears in the live file list.
    let first = files.next()?;
    Some(preferred.and_then(|url| files.find(|f| f["_sDownloadUrl"] == url)).unwrap_or(first))
}

struct DownloadTarget {
    zip: bool,
    url: String,
    size: Option<u64>,
    sha256: Option<String>,
}

fn file_size(value: &serde_json::Value) -> Result<u64> {
    value.as_u64().filter(|n| (1..=LIMIT).contains(n))
        .ok_or_else(|| "The file size is missing or exceeds the 1 GiB download limit.".into())
}

fn skin_target(info: &serde_json::Value) -> Result<DownloadTarget> {
    const INVALID: &str = "Could not verify the Deadlock Skins file or variant.";
    let path = info["page_url"].as_str()
        .and_then(|s| s.strip_prefix("https://skinsdeadlock.net/skins/"))
        .ok_or(INVALID)?.trim_end_matches('/');
    let (skin, variant) = path.split_once('/').unwrap_or((path, ""));
    let version = info["version"].as_str().ok_or(INVALID)?;
    let [file] = info["files"].as_array().ok_or(INVALID)?.as_slice() else {
        return Err(INVALID.into());
    };
    let name = file["name"].as_str().filter(|s| supported(s)).ok_or(INVALID)?;
    let hash = file["sha256"].as_str().filter(|s| s.len() == 64
        && s.bytes().all(|c| c.is_ascii_hexdigit())).ok_or(INVALID)?.to_ascii_lowercase();
    let size = file_size(&file["size"])?;
    if skin.is_empty() || version.is_empty() || [skin, variant, version, name].iter().any(|part|
        matches!(*part, "." | "..") || !part.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    ) {
        return Err(INVALID.into());
    }
    let api = format!("https://skinsdeadlock.net/api/dmm/download/{skin}/{version}/{variant}");
    let resolved: serde_json::Value = json(api.trim_end_matches('/'), &[])?;
    let url = format!("https://files.skinsdeadlock.net/{skin}/{}/{name}", &hash[..16]);
    if resolved["url"] != url {
        return Err(INVALID.into());
    }
    Ok(DownloadTarget { zip: false, url, size: Some(size), sha256: Some(hash) })
}

fn hosted_target(item: &serde_json::Value) -> Result<DownloadTarget> {
    let source = &item["source_info"];
    if source["site"] == "skinsdeadlock.net" && source["page_url"] == item["mod_link"] {
        return skin_target(source);
    }
    let links = [item["download_url"].as_str(), item["mod_link"].as_str()];
    let valid = |url: &str| is_https(url) && (url.starts_with("https://deadlocker.net/")
        || url.starts_with("https://models.deadlocker.net/downloads/"))
        && supported(url.split('?').next().unwrap_or_default());
    let mut size = None;
    let url = if let Some(files) = item["hosted_files"].as_array().filter(|f| !f.is_empty()) {
        let chosen = links.into_iter().flatten()
            .find_map(|link| files.iter().find(|f| f["url"] == link))
            .or_else(|| files.iter().find(|f| f["name"].as_str().is_some_and(supported)))
            .ok_or("Deadlocker has no supported file for this mod.")?;
        size = chosen.get("size").map(file_size).transpose()?;
        chosen["url"].as_str().filter(|url| valid(url))
    } else {
        links.into_iter().flatten().find(|url| valid(url))
    };
    let url = url.ok_or("Deadlocker has no verified download link. Check the mod's source page.")?;
    Ok(DownloadTarget { zip: url.split('?').next().is_some_and(|p| p.to_ascii_lowercase().ends_with(".zip")), url: url.to_owned(), size, sha256: None })
}

impl CommunityRecord {
    fn target(self) -> Result<DownloadTarget> {
        if let Some(item) = self.data.get("mod") {
            return hosted_target(item);
        }
        let file = selected_file(&self.data, self.preferred.as_deref())
            .ok_or("No supported VPK, ZIP, 7z, or RAR download is available.")?;
        let size = file_size(&file["_nFilesize"])?;
        let id = file["_idRow"].as_u64().filter(|n| *n > 0).ok_or("Missing download ID.")?;
        let url = format!("https://gamebanana.com/dl/{id}");
        if file["_sDownloadUrl"] != url {
            return Err("GameBanana returned an invalid download link.".into());
        }
        Ok(DownloadTarget { zip: file["_sFile"].as_str().is_some_and(|f| f.to_ascii_lowercase().ends_with(".zip")), url, size: Some(size), sha256: None })
    }
}

pub(super) fn package_bytes(listing: &Listing) -> Result<u64> {
    let (url, limit) = if listing.origin.site == Site::Crygup {
        let id = checked_id(&listing.origin)?;
        let release = crygup_release(id)?;
        if let Some(bytes) = release.bytes.filter(|n| (1..=catalog::MAX_PACKAGE).contains(n)) {
            return Ok(bytes);
        }
        (format!("{CRYGUP_URL}{id}-{}.vpk", release.sha256), catalog::MAX_PACKAGE)
    } else {
        let record = community_record(&mut listing.origin.clone(), listing.page.as_deref())?;
        let target = record.target()?;
        if let Some(bytes) = target.size { return Ok(bytes); }
        (target.url, LIMIT)
    };
    let response = curl_options(&url, limit, 12).args(["--head", "--", &url]).output()?;
    if response.status.success() {
        let headers = String::from_utf8_lossy(&response.stdout);
        if let Some(bytes) = headers.trim_end().rsplit("\r\n\r\n").next()
            .and_then(|block| block.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length").then(|| value.trim().parse::<u64>().ok()).flatten()
            })).filter(|n| (1..=limit).contains(n)) {
            return Ok(bytes);
        }
    }
    Err("Download size unavailable.".into())
}

fn download_target(listing: &mut Listing) -> Result<DownloadTarget> {
    let record = community_record(&mut listing.origin, listing.page.as_deref())?;
    listing.updated = record.updated
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .or(listing.updated);
    record.target()
}

// Each open mod detail owns one archive. Workers share its files on disk, but each
// preview keeps its own list of VPK variants and extracts into its own directory.
#[derive(Clone, Default)]
pub(crate) struct PreviewArchive(Arc<Mutex<Option<Download>>>);

impl PreviewArchive {
    pub(crate) fn fetch(&self, row: Listing, progress: &crate::transfer::Progress) -> Result<Download> {
        let mut saved = self.0.lock().map_err(|_| "Could not open the preview archive.")?;
        if progress.cancelled() { return Err(crate::transfer::CANCELLED.into()); }
        if let Some(download) = saved.as_ref() {
            return Ok(download.clone());
        }
        let download = Download::fetch(row, &[], progress)?;
        *saved = Some(download.clone());
        Ok(download)
    }
}

#[derive(Clone)]
pub struct Download {
    pub listing: Listing,
    work: Arc<tempfile::TempDir>,
    pub packages: Vec<String>,
    shards: Vec<String>,
    format: Format,
}

#[derive(Clone)]
enum Format {
    PreviewZip(Arc<preview_zip::RemoteZip>),
    Vpk,
    Zip,
    Other,
}

impl Download {
    pub(crate) fn fits_preview_cache(&self) -> bool {
        matches!(self.format, Format::PreviewZip(_)) || self.work.path().join("download").metadata()
            .is_ok_and(|file| file.len() <= 64 * 1024 * 1024)
    }
    fn verified(mut listing: Listing, release: &Release, work: tempfile::TempDir) -> Result<Self> {
        use sha2::{Digest, Sha256};
        let bytes = fs::read(work.path().join("download"))?;
        if bytes.len() as u64 > catalog::MAX_PACKAGE
            || !bytes.starts_with(&[0x34, 0x12, 0xaa, 0x55])
            || format!("{:x}", Sha256::digest(&bytes)) != release.sha256
        {
            return Err("The mod download failed verification.".into());
        }
        // Keep known obsolete catalog releases from downgrading bundled mods.
        if listing.origin.id == "discord_status" && release.sha256 == crate::deadlock::LEGACY_STATUS_SHA256 {
            fs::write(work.path().join("download"), include_bytes!("../assets/discord-status.vpk"))?;
        } else if listing.origin.id == "config_editor" && crate::deadlock::LEGACY_EDITOR_HASHES.contains(&release.sha256.as_str()) {
            fs::write(work.path().join("download"), include_bytes!("../assets/lacrima-settings.vpk"))?;
        }
        listing.updated = chrono::DateTime::from_timestamp(release.updated, 0);
        // Package names must remain stable across display name edits and profile imports.
        Ok(Self {
            packages: vec![format!(
                "crygup's {}.vpk",
                listing.origin.id.replace('_', " ")
            )],
            listing,
            work: work.into(),
            shards: vec![],
            format: Format::Vpk,
        })
    }
    pub fn fetch(listing: Listing, installed: &[Mod], progress: &crate::transfer::Progress) -> Result<Self> {
        Self::fetch_inner(listing, installed, progress, false)
    }
    pub(crate) fn fetch_preview(listing: Listing, progress: &crate::transfer::Progress, models: &[String]) -> Result<Self> {
        let download = Self::fetch_inner(listing, &[], progress, true)?;
        // An optimized preview already contains a single reconstructed VPK.
        if matches!(download.format, Format::Vpk) { Ok(download) } else { download.for_packages(models) }
    }
    pub(crate) fn for_packages(mut self, names: &[String]) -> Result<Self> {
        self.packages.retain(|name| names.contains(name));
        if self.packages.is_empty() { return Err("The mod files changed. Reopen the mod details.".into()); }
        Ok(self)
    }
    fn fetch_inner(mut listing: Listing, installed: &[Mod], progress: &crate::transfer::Progress, preview: bool) -> Result<Self> {
        progress.finding(&listing.name)?;
        if listing.origin.site == Site::Crygup {
            let release = crygup_release(&listing.origin.id)?;
            let package = listing.origin.package.take();
            listing = release.info.listing();
            listing.origin.package = package;
            if installed.iter().any(|item| listing.installed_as(item)) {
                return Err("This mod is already installed in the active profile.".into());
            }
            let url = format!("{CRYGUP_URL}{}-{}.vpk", listing.origin.id, release.sha256);
            let work = tempfile::tempdir()?;
            progress.download(&url, None, catalog::MAX_PACKAGE, work.path())?;
            return Self::verified(listing, &release, work);
        }
        let target = match download_target(&mut listing) {
            Err(e) if e.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::ConnectionAborted) => {
                std::thread::sleep(Duration::from_millis(800));
                progress.finding(&listing.name)?;
                download_target(&mut listing)?
            }
            result => result?,
        };
        if installed.iter().any(|item| {
            item.origin
                .as_ref()
                .is_some_and(|origin| origin.matches(&listing.origin))
        }) {
            return Err("This mod is already installed in the active profile.".into());
        }
        let work = tempfile::tempdir()?;
        if preview && let Some(size) = target.size
            && crate::skin_preview::ranges::fetch(&target.url, size, work.path(), progress).unwrap_or(false) {
            return Self::inspect(listing, work);
        }
        if progress.cancelled() { return Err(crate::transfer::CANCELLED.into()); }
        if preview && target.zip && target.sha256.is_none() && let Some(size) = target.size.filter(|s| *s >= 16 << 20)
            && let Ok(Some((remote,packages))) = preview_zip::RemoteZip::open(&target.url,size,work.path(),progress) {
            return Ok(Self { listing, work: work.into(), packages, shards: vec![], format: Format::PreviewZip(Arc::new(remote)) });
        }
        if progress.cancelled() { return Err(crate::transfer::CANCELLED.into()); }
        progress.download(&target.url, target.size, LIMIT, work.path())?;
        if let Some(expected) = target.sha256 {
            use sha2::{Digest, Sha256};
            let mut hash = Sha256::new();
            io::copy(&mut File::open(work.path().join("download"))?, &mut hash)?;
            if !expected.eq_ignore_ascii_case(&format!("{:x}", hash.finalize())) {
                return Err("The mod download failed verification. Refresh the listing and try again.".into());
            }
        }
        Self::inspect(listing, work)
    }

    fn inspect(listing: Listing, work: tempfile::TempDir) -> Result<Self> {
        let archive = work.path().join("download");
        let mut header = [0; 4];
        File::open(&archive)?.read_exact(&mut header)?;
        if header == [0x34, 0x12, 0xaa, 0x55] {
            return Ok(Self {
                listing,
                work: work.into(),
                packages: vec!["download.vpk".into()],
                shards: Vec::new(),
                format: Format::Vpk,
            });
        }
        if header == *b"PK\x03\x04" {
            let zip = zip::ZipArchive::new(File::open(&archive)?)?;
            let mut names = String::new();
            for member in zip.file_names() {
                let name = member?;
                if names.len() + name.len() >= 4 * 1024 * 1024 {
                    return Err("The archive has too many file names.".into());
                }
                if !name.chars().any(char::is_control) {
                    names.push_str(&name);
                    names.push('\n');
                }
            }
            let (packages, shards) = package_members(names.lines(), true)?;
            return Ok(Self { listing, work: work.into(), packages, shards, format: Format::Zip });
        }
        if header.starts_with(b"<") {
            return Err("The mod host sent a web page. Check the mod page for an available download.".into());
        }
        // Windows tar converts full paths to the active code page. Keep its arguments relative.
        let mut command = system_tool("tar.exe");
        command.current_dir(work.path()).args(["-tf", "download"]);
        let mut listing_bytes = Vec::new();
        copy_output(command, &mut listing_bytes, 4 * 1024 * 1024)?;
        let (packages, shards) = package_members(std::str::from_utf8(&listing_bytes)?.lines(), false)?;
        Ok(Self {
            listing,
            work: work.into(),
            packages,
            shards,
            format: Format::Other,
        })
    }

    pub fn unpack(&self, index: usize, progress: &crate::transfer::Progress) -> Result<PathBuf> {
        self.unpack_to(index, progress, self.work.path())
    }

    pub(crate) fn unpack_to(&self, index: usize, progress: &crate::transfer::Progress, destination: &Path) -> Result<PathBuf> {
        progress.unpacking(&self.listing.name)?;
        let entry = self
            .packages
            .get(index)
            .ok_or("Choose a VPK from the download.")?;
        let archive = self.work.path().join("download");
        let output = destination.join("pak_dir.vpk");
        if let Format::PreviewZip(remote) = &self.format {
            match remote.unpack(entry, &output, progress) {
                Ok(()) => return Ok(output),
                Err(_) if progress.cancelled() => return Err(crate::transfer::CANCELLED.into()),
                Err(_) => {
                    let full = Self::fetch(self.listing.clone(), &[], progress)?;
                    let index = full.packages.iter().position(|p| p == entry).ok_or("The selected variant changed.")?;
                    return full.unpack_to(index, progress, destination);
                }
            }
        }
        let mut zip = if matches!(self.format, Format::Zip) {
            Some(zip::ZipArchive::new(File::open(&archive)?)?)
        } else {
            None
        };
        let mut copy = |member: &str, dest: &mut dyn io::Write, limit: u64| -> Result<u64> {
            if progress.cancelled() { return Err(crate::transfer::CANCELLED.into()); }
            if let Some(zip) = &mut zip {
                match zip.by_name(member) {
                    Ok(file) => {
                        if file.size() > limit { return Err("The uncompressed download exceeds the size limit.".into()); }
                        let expected = file.size();
                        let count = io::copy(&mut file.take(expected + 1), dest)?;
                        if count != expected { return Err("The downloaded archive is incomplete.".into()); }
                        return Ok(count);
                    }
                    // Some older ZIP compression formats need the system extractor.
                    Err(zip::result::ZipError::UnsupportedArchive(_)) if !member.contains(['[', ']']) => (),
                    Err(e) => return Err(e.into()),
                }
            }
            let mut command = system_tool("tar.exe");
            command.current_dir(self.work.path()).args(["-xOf", "download", "--", member]);
            copy_output(command, dest, limit)
        };
        if matches!(self.format, Format::Vpk) {
            if destination == self.work.path() {
                fs::rename(archive, &output)?;
            } else {
                fs::copy(archive, &output)?;
            }
        } else if self.shards.first().is_some_and(|s| s.to_ascii_lowercase().ends_with(".bmp")) {
            let dir = entry.strip_suffix("cursors.vpk").ok_or("Invalid cursor pack.")?;
            let mut images = std::collections::BTreeMap::new();
            for member in &self.shards {
                let Some(file) = member.strip_prefix(dir) else { continue };
                let file = file.to_ascii_lowercase();
                if !cursor_image(&file) { continue; }
                let mut data = Vec::new();
                copy(member, &mut data, 2 * 1024 * 1024)?;
                validate_cursor(&data)?;
                images.insert(file, data);
            }
            if images.is_empty() { return Err("No cursor images in this variant.".into()); }
            fs::write(&output, vpk::cursor_package(&images))?;
        } else {
            let mut remaining = LIMIT;
            let mut extract = |member: &str, target: &Path| -> Result<()> {
                remaining -= copy(member, &mut File::create_new(target)?, remaining)?;
                Ok(())
            };
            extract(entry, &output)?;
            if let Some(base) = entry.to_ascii_lowercase().strip_suffix("_dir.vpk") {
                for shard in &self.shards {
                    let lower = shard.to_ascii_lowercase();
                    let Some(suffix) = lower.strip_prefix(base) else {
                        continue;
                    };
                    if shard_suffix(suffix) {
                        extract(shard, &destination.join(format!("pak{suffix}")))?;
                    }
                }
            }
        }
        vpk::files(&output)?;
        Ok(output)
    }
}

fn shard_suffix(value: &str) -> bool {
    let stem = value.strip_suffix(".vpk").unwrap_or("");
    let digits = stem.strip_prefix('_').unwrap_or("");
    (3..=5).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit())
}

pub(crate) fn cursor_image(file: &str) -> bool {
    matches!(file, "cursor.bmp" | "cursor_commend.bmp" | "cursor_ping.bmp" | "cursor_shop.bmp")
}

pub(crate) fn validate_cursor(b: &[u8]) -> Result<()> {
    let invalid = "Expected a 24-bit or 32-bit cursor bitmap up to 512 by 512 pixels.";
    if b.len() < 54 || !b.starts_with(b"BM") { return Err(invalid.into()); }
    let u = |i: usize| u32::from_le_bytes(b[i..i+4].try_into().unwrap());
    let (start, dib, w, h, bits) = (u(10), u(14), u(18), (u(22) as i32).unsigned_abs(), u(26) >> 16);
    if !matches!(dib, 40 | 52 | 56 | 108 | 124) || start < 14 + dib
        || !(1..=512).contains(&w) || !(1..=512).contains(&h)
        || u(26) as u16 != 1 || !matches!(bits, 24 | 32) || !matches!(u(30), 0 | 3)
        || (u(30) == 3 && (bits != 32 || start < 66))
        || u64::from(start) + u64::from((w * bits).div_ceil(32) * 4 * h) > b.len() as u64
    { return Err(invalid.into()); }
    Ok(())
}

fn package_members<'a>(list: impl Iterator<Item = &'a str>, literal: bool) -> Result<(Vec<String>, Vec<String>)> {
    let mut names = std::collections::BTreeMap::new();
    let mut cursors = std::collections::BTreeMap::new();
    let mut packages = Vec::new();
    let mut shards = Vec::new();
    for entry in list {
        let lower = entry.to_ascii_lowercase();
        if lower.starts_with('/')
            || lower.starts_with("__macosx/")
            || entry
                .chars()
                .any(|c| c.is_control() || matches!(c, '*' | '?' | '\\' | ':'))
            || (!literal && entry.contains(['[', ']']))
            || entry.split('/').any(|part| part == "..")
        {
            continue;
        }
        if cursor_image(lower.rsplit('/').next().unwrap()) {
            if cursors.insert(lower, entry.to_owned()).is_some() {
                return Err("Duplicate cursor bitmap.".into());
            }
            continue;
        }
        if !lower.ends_with(".vpk") { continue; }
        if names.insert(lower, entry.to_owned()).is_some() {
            return Err("The archive contains duplicate VPK paths.".into());
        }
    }
    if names.len() > 128 {
        return Err("The archive contains too many VPK files.".into());
    }
    for (lower, entry) in &names {
        if lower.rfind('_').is_some_and(|index| {
            shard_suffix(&lower[index..])
                && names.contains_key(&format!("{}_dir.vpk", &lower[..index]))
        }) {
            shards.push(entry.clone());
        } else {
            packages.push(entry.clone());
        }
    }
    if packages.is_empty() {
        if cursors.is_empty() { return Err("No supported VPK or cursor images found.".into()); }
        if cursors.len() > 128 { return Err("Too many cursor images.".into()); }
        for path in cursors.into_values() {
            let dir = &path[..path.rfind('/').map_or(0, |n| n + 1)];
            packages.push(format!("{dir}cursors.vpk"));
            shards.push(path);
        }
        packages.sort();
        packages.dedup();
    }
    Ok((packages, shards))
}

fn copy_output(mut command: Command, destination: &mut dyn io::Write, limit: u64) -> Result<u64> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let count = io::copy(
        &mut child.stdout.take().unwrap().take(limit + 1),
        destination,
    );
    if !matches!(count, Ok(size) if size <= limit) {
        let _ = child.kill();
        let _ = child.wait();
        count?;
        return Err("The uncompressed download exceeds the size limit.".into());
    }
    if !child.wait()?.success() {
        return Err("Windows could not read the download archive.".into());
    }
    Ok(count?)
}
