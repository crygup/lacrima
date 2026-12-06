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

#[path = "../site/src/catalog.rs"]
mod catalog;

const CRYGUP_URL: &str = "https://lacrima.crygup.com/assets/mods/";
pub const BUILD_TOOLS_FILE: &str = "crygup's build tools.vpk";

// Early local installs have no origin. Only exact published copies qualify for an update.
pub fn local_build_tools(root: &Path, item: &Mod) -> Option<Origin> {
    use sha2::{Digest, Sha256};
    if item.origin.is_some() || item.filename != BUILD_TOOLS_FILE {
        return None;
    }
    let file = File::open(crate::deadlock::mod_folder(root, item).ok()?.join("pak_dir.vpk")).ok()?;
    if file.metadata().ok()?.len() > catalog::MAX_PACKAGE {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(catalog::MAX_PACKAGE + 1).read_to_end(&mut bytes).ok()?;
    let installed = match format!("{:x}", Sha256::digest(&bytes)).as_str() {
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
    fn new(entries: Vec<Release>) -> Self {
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

const CACHE_FILE: &str = "crygup-catalog.json";
static OWN: LazyLock<RwLock<Arc<CrygupCatalog>>> = LazyLock::new(|| {
    let cached = crate::invite_launch::data_dir()
        .ok()
        .and_then(|dir| fs::read(dir.join(CACHE_FILE)).ok())
        .and_then(|data| CrygupCatalog::parse(&data).ok());
    RwLock::new(Arc::new(cached.unwrap_or_else(|| {
        let seed: Vec<Entry> =
            serde_json::from_slice(include_bytes!("../site/catalog.json")).unwrap();
        CrygupCatalog::new(
            seed.into_iter()
                .map(|info| Release {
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
        &format!("{CRYGUP_URL}catalog.json"),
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

pub(crate) fn curl(url: &str, max_size: u64, seconds: u32, params: &[(&str, &str)]) -> Command {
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
    for (key, value) in params {
        command
            .arg("--data-urlencode")
            .arg(format!("{key}={value}"));
    }
    command.arg("--").arg(url);
    command
}

fn json<T: DeserializeOwned>(url: &str, params: &[(&str, &str)]) -> Result<T> {
    let output = curl(url, 32 * 1024 * 1024, 25, params).output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr)
            .trim()
            .to_owned()
            .into());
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
            if site == Site::DeadlockMods
                || !filters.categories.is_empty()
                || !filters.heroes.is_empty()
                || sort != Sort::Recommended =>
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
                .filter(|item| site == Site::DeadlockMods || item.remote_id.parse::<u64>().is_ok())
                .collect();
            match sort {
                Sort::Downloads => rows.sort_by_key(|item| std::cmp::Reverse(item.download_count)),
                Sort::Updated => {
                    rows.sort_by_cached_key(|item| std::cmp::Reverse(dmm_update(item)))
                }
                Sort::Recommended => {}
            }
            let more = page * PAGE_SIZE < rows.len();
            let visible = rows
                .into_iter()
                .skip((page - 1) * PAGE_SIZE)
                .take(PAGE_SIZE)
                .map(|item| Listing {
                    safe_for_browse: item.is_nsfw == Some(false),
                    origin: Origin {
                        site,
                        id: item.remote_id.clone(),
                        gamebanana: item.remote_id.parse().ok(),
                        installed_at: None,
                        package: None,
                    },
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
            let mut args = vec![("_nPage", page_text.as_str()), ("_sModelName", "Mod")];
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
                    item.model == "Mod"
                        && (!filters.hide_nsfw
                            || (item.rated == Some(false)
                                && item.visibility.as_deref() == Some("show")))
                })
                .map(|item| Listing {
                    safe_for_browse: item.rated == Some(false)
                        && item.visibility.as_deref() == Some("show"),
                    origin: Origin {
                        site,
                        id: item.id.to_string(),
                        gamebanana: Some(item.id),
                        installed_at: None,
                        package: None,
                    },
                    name: item.name,
                    detail: item.category.map(|c| c.name).unwrap_or_default(),
                    author: item.author.map(|a| a.name),
                    thumbnail: item
                        .media
                        .and_then(|media| media.images.iter().find_map(|image| image.url(true))),
                    page: item
                        .page
                        .or_else(|| Some(format!("https://gamebanana.com/mods/{}", item.id))),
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
#[serde(rename_all = "camelCase")]
struct DmmDetails {
    author: Option<String>,
    description: Option<String>,
    remote_url: Option<String>,
    #[serde(default)]
    images: Vec<String>,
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

fn banana_details(id: u64) -> Result<Details> {
    let item: BananaDetails = json(
        &format!("https://gamebanana.com/apiv11/Mod/{id}/ProfilePage"),
        &[],
    )?;
    Ok(Details {
        author: item.author.map(|author| author.name),
        description: item
            .text
            .filter(|text| !text.trim().is_empty())
            .or(item.description)
            .unwrap_or_default(),
        page: item
            .page
            .or_else(|| Some(format!("https://gamebanana.com/mods/{id}"))),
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
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err("The catalog returned an invalid mod ID.".into());
    }
    Ok(id)
}

pub fn release_time(origin: &Origin) -> Result<Option<i64>> {
    release_info(origin, false).map(|(time, _)| time)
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

pub fn release_info(
    origin: &Origin,
    check_requirements: bool,
) -> Result<(Option<i64>, Option<Vec<Required>>)> {
    let id = checked_id(origin)?;
    let url = match origin.site {
        Site::Crygup => return Ok((Some(crygup_release(id)?.updated), Some(vec![]))),
        Site::Deadlocker => format!("https://deadlocker.net/api/v1/mods/{id}"),
        Site::DeadlockMods => format!("https://api.deadlockmods.app/api/v2/mods/{id}"),
        Site::GameBanana => format!("https://gamebanana.com/apiv11/Mod/{id}/ProfilePage"),
    };
    let data: serde_json::Value = json(&url, &[])?;
    let required = if !check_requirements {
        None
    } else if origin.site == Site::Deadlocker {
        if let Some(gb) = origin
            .gamebanana
            .or_else(|| data["mod"]["gamebanana_id"].as_u64())
        {
            json::<serde_json::Value>(
                &format!("https://gamebanana.com/apiv11/Mod/{gb}/ProfilePage"),
                &[],
            )
            .ok()
            .filter(|v| v["_aGame"]["_idRow"] == 20948)
            .map(|v| requirements(&v))
        } else {
            Some(vec![])
        }
    } else if (origin.site == Site::GameBanana && data["_aGame"]["_idRow"] == 20948)
        || (origin.site == Site::DeadlockMods && data.get("dependencies").is_some())
    {
        Some(requirements(&data))
    } else {
        None
    };
    let date = match origin.site {
        Site::Crygup => unreachable!(),
        Site::Deadlocker => {
            let item = &data["mod"];
            timestamp(item["gb_updated_at"].as_str())
                .or_else(|| timestamp(item["updated_at"].as_str()))
        }
        Site::DeadlockMods => timestamp(data["remoteUpdatedAt"].as_str()),
        Site::GameBanana => {
            return Ok((
                data["_tsDateUpdated"]
                    .as_i64()
                    .filter(|t| *t > 0)
                    .or_else(|| data["_tsDateAdded"].as_i64()),
                required,
            ));
        }
    };
    Ok((date.map(|date| date.timestamp()), required))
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
        Site::DeadlockMods => {
            let item: DmmDetails = json(
                &format!("https://api.deadlockmods.app/api/v2/mods/{id}"),
                &[],
            )?;
            Details {
                author: item.author,
                description: item.description.unwrap_or_default(),
                page: item.remote_url,
                images: item.images,
            }
        }
        Site::GameBanana => banana_details(id.parse()?)?,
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
            let mut page = listing.page.clone().or(item.mod_link);
            if let Some(id) = item.gamebanana_id
                && let Ok(original) = banana_details(id)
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

#[derive(Deserialize)]
struct DeadlockerDetail {
    #[serde(rename = "mod")]
    item: DeadlockerDownload,
}

#[derive(Deserialize)]
struct DeadlockerDownload {
    gamebanana_id: Option<u64>,
    download_url: Option<String>,
}

#[derive(Deserialize)]
struct RemoteFile {
    #[serde(alias = "_sDownloadUrl")]
    url: String,
    #[serde(alias = "_sFile")]
    name: String,
    #[serde(alias = "_nFilesize")]
    size: u64,
    #[serde(rename = "_bIsArchived", default)]
    archived: bool,
}

#[derive(Deserialize)]
struct BananaFiles {
    #[serde(rename = "_aGame", default)]
    game: serde_json::Value,
    #[serde(rename = "_aFiles", default)]
    files: Vec<RemoteFile>,
}

fn supported(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [".vpk", ".zip", ".7z", ".rar"]
        .iter()
        .any(|ext| name.ends_with(ext))
}

fn download_url(origin: &mut Origin) -> Result<String> {
    let id = checked_id(origin)?;
    let files = match origin.site {
        Site::Crygup => return Err("Use the crygup catalog.".into()),
        Site::Deadlocker => {
            let response: DeadlockerDetail =
                json(&format!("https://deadlocker.net/api/v1/mods/{id}"), &[])?;
            origin.gamebanana = response.item.gamebanana_id;
            return response
                .item
                .download_url
                .ok_or_else(|| "This mod has no download link.".into());
        }
        Site::DeadlockMods => json(
            &format!("https://api.deadlockmods.app/api/v2/mods/{id}/download"),
            &[],
        )?,
        Site::GameBanana => {
            let item = json::<BananaFiles>(
                &format!("https://gamebanana.com/apiv11/Mod/{id}/ProfilePage"),
                &[],
            )?;
            if item.game["_idRow"] != 20948 {
                return Err("GameBanana could not verify that this mod is for Deadlock.".into());
            }
            item.files
        }
    };
    files
        .into_iter()
        .find(|file| !file.archived && file.size <= LIMIT && supported(&file.name))
        .map(|file| file.url)
        .ok_or_else(|| "No supported VPK, ZIP, 7z, or RAR download is available.".into())
}

pub struct Download {
    pub listing: Listing,
    work: tempfile::TempDir,
    pub packages: Vec<String>,
    shards: Vec<String>,
    direct: bool,
}

impl Download {
    fn verified(mut listing: Listing, release: &Release, bytes: &[u8]) -> Result<Self> {
        use sha2::{Digest, Sha256};
        if bytes.len() as u64 > catalog::MAX_PACKAGE
            || !bytes.starts_with(&[0x34, 0x12, 0xaa, 0x55])
            || format!("{:x}", Sha256::digest(bytes)) != release.sha256
        {
            return Err("The mod download failed verification.".into());
        }
        listing.updated = chrono::DateTime::from_timestamp(release.updated, 0);
        let work = tempfile::tempdir()?;
        fs::write(work.path().join("download"), bytes)?;
        // Package names must remain stable across display name edits and profile imports.
        Ok(Self {
            packages: vec![format!(
                "crygup's {}.vpk",
                listing.origin.id.replace('_', " ")
            )],
            listing,
            work,
            shards: vec![],
            direct: true,
        })
    }
    pub fn fetch(mut listing: Listing, installed: &[Mod]) -> Result<Self> {
        if listing.origin.site == Site::Crygup {
            let release = crygup_release(&listing.origin.id)?;
            let package = listing.origin.package.take();
            listing = release.info.listing();
            listing.origin.package = package;
            if installed.iter().any(|item| listing.installed_as(item)) {
                return Err("This mod is already installed in the active profile.".into());
            }
            let url = format!("{CRYGUP_URL}{}-{}.vpk", listing.origin.id, release.sha256);
            let data = curl(&url, catalog::MAX_PACKAGE, 60, &[]).output()?;
            if !data.status.success() {
                return Err("Could not download the mod.".into());
            }
            return Self::verified(listing, &release, &data.stdout);
        }
        let url = download_url(&mut listing.origin)?;
        if installed.iter().any(|item| {
            item.origin
                .as_ref()
                .is_some_and(|origin| origin.matches(&listing.origin))
        }) {
            return Err("This mod is already installed in the active profile.".into());
        }
        if !url.starts_with("https://") {
            return Err("The catalog did not provide an HTTPS download.".into());
        }
        listing.updated = release_time(&listing.origin)
            .ok()
            .flatten()
            .and_then(|time| chrono::DateTime::from_timestamp(time, 0))
            .or(listing.updated);
        let work = tempfile::tempdir()?;
        let archive = work.path().join("download");
        let file = File::create(&archive)?;
        let output = curl(&url, LIMIT, 300, &[]).stdout(file).output()?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr)
                .trim()
                .to_owned()
                .into());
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
                work,
                packages: vec!["download.vpk".into()],
                shards: Vec::new(),
                direct: true,
            });
        }
        let mut command = system_tool("tar.exe");
        command.arg("-tf").arg(&archive);
        let mut listing_bytes = Vec::new();
        copy_output(command, &mut listing_bytes, 4 * 1024 * 1024)?;
        let (packages, shards) = package_members(std::str::from_utf8(&listing_bytes)?)?;
        Ok(Self {
            listing,
            work,
            packages,
            shards,
            direct: false,
        })
    }

    pub fn unpack(&self, index: usize) -> Result<PathBuf> {
        let entry = self
            .packages
            .get(index)
            .ok_or("Choose a VPK from the download.")?;
        let archive = self.work.path().join("download");
        let output = self.work.path().join("pak_dir.vpk");
        if self.direct {
            fs::rename(archive, &output)?;
        } else if self.shards.first().is_some_and(|s| s.to_ascii_lowercase().ends_with(".bmp")) {
            let dir = entry.strip_suffix("cursors.vpk").ok_or("Invalid cursor pack.")?;
            let mut images = std::collections::BTreeMap::new();
            for member in &self.shards {
                let Some(file) = member.strip_prefix(dir) else { continue };
                let file = file.to_ascii_lowercase();
                if !cursor_image(&file) { continue; }
                let mut command = system_tool("tar.exe");
                command.arg("-xOf").arg(&archive).arg("--").arg(member);
                let mut data = Vec::new();
                copy_output(command, &mut data, 2 * 1024 * 1024)?;
                validate_cursor(&data)?;
                images.insert(file, data);
            }
            if images.is_empty() { return Err("No cursor images in this variant.".into()); }
            fs::write(&output, vpk::cursor_package(&images))?;
        } else {
            let mut remaining = LIMIT;
            let mut extract = |member: &str, target: &Path| -> Result<()> {
                let mut command = system_tool("tar.exe");
                command.arg("-xOf").arg(&archive).arg("--").arg(member);
                remaining -= copy_output(command, &mut File::create_new(target)?, remaining)?;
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
                        extract(shard, &self.work.path().join(format!("pak{suffix}")))?;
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

fn package_members(list: &str) -> Result<(Vec<String>, Vec<String>)> {
    let mut names = std::collections::BTreeMap::new();
    let mut cursors = std::collections::BTreeMap::new();
    let mut packages = Vec::new();
    let mut shards = Vec::new();
    for entry in list.lines() {
        let lower = entry.to_ascii_lowercase();
        if lower.starts_with('/')
            || lower.starts_with("__macosx/")
            || entry
                .chars()
                .any(|c| c.is_control() || matches!(c, '[' | ']' | '*' | '?' | '\\' | ':'))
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

fn copy_output(mut command: Command, destination: &mut impl io::Write, limit: u64) -> Result<u64> {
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
