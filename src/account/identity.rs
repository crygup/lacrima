use super::*;
use crate::{online, online_images::decode};
pub struct Identity {
    pub name: String,
    pub image: Option<egui::TextureHandle>,
}
fn persona(vdf: &str, id: &str) -> Option<String> {
    let mut lines = vdf
        .lines()
        .skip_while(|line| line.trim().trim_matches('"') != id);
    lines.next()?;
    lines.take_while(|s| s.trim() != "}").find_map(|line| {
        let value = line
            .trim()
            .strip_prefix("\"PersonaName\"")?
            .trim()
            .strip_prefix('"')?
            .strip_suffix('"')?;
        Some(value.replace("\\\"", "\"").replace("\\\\", "\\"))
    })
}
fn field<'a>(xml: &'a str, key: &str) -> Option<&'a str> {
    let value = xml
        .split_once(&format!("<{key}>"))?
        .1
        .split_once(&format!("</{key}>"))?
        .0
        .trim();
    Some(
        value
            .strip_prefix("<![CDATA[")
            .and_then(|s| s.strip_suffix("]]>"))
            .unwrap_or(value),
    )
}
fn get(url: &str) -> Option<Vec<u8>> {
    let out = online::curl(url, 512 * 1024, 10, &[]).output().ok()?;
    out.status.success().then_some(out.stdout)
}
fn cached_avatar(steam: &Path, id: &str) -> Option<egui::ColorImage> {
    use std::io::Read;
    let file = std::fs::File::open(steam.join(format!("config/avatarcache/{id}.png"))).ok()?;
    let mut bytes = Vec::new();
    file.take(512 * 1024 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= 512 * 1024)
        .then(|| decode(&bytes, 128))
        .flatten()
}

fn cdn_avatar(url: &str) -> Option<egui::ColorImage> {
    // Only use the image hash from the source. The request always goes to Steam.
    let file = url.rsplit('/').next()?.strip_suffix(".jpg")?;
    let hash = file
        .strip_suffix("_full")
        .or_else(|| file.strip_suffix("_medium"))
        .unwrap_or(file);
    if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    get(&format!("https://avatars.steamstatic.com/{hash}_full.jpg")).and_then(|b| decode(&b, 128))
}

fn public_profile(id: &str) -> Option<String> {
    let xml = String::from_utf8(get(&format!(
        "https://steamcommunity.com/profiles/{id}/?xml=1"
    ))?)
    .ok()?;
    (field(&xml, "steamID64") == Some(id)).then_some(xml)
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
}

pub(crate) fn deadlock_hours(steam_id: u64) -> Option<f64> {
    let xml = public_profile(&steam_id.to_string())?;
    xml.split("<mostPlayedGame>").skip(1).find_map(|s| {
        let game = s.split_once("</mostPlayedGame>")?.0;
        let url = field(game, "gameLink")?;
        if url.trim_end_matches('/').rsplit('/').next()? != "1422450" {
            return None;
        }
        field(game, "hoursOnRecord")?.replace(',', "").parse::<f64>().ok()
            .filter(|n| n.is_finite() && *n >= 0.)
    })
}

pub(crate) fn lookup_name(steam_id: u64) -> Option<String> {
    let xml = public_profile(&steam_id.to_string())?;
    field(&xml, "steamID")
        .filter(|name| valid_name(name))
        .map(str::to_owned)
}

pub(crate) fn lookup_avatar(steam_id: u64, url: Option<&str>) -> Option<egui::ColorImage> {
    let id = steam_id.to_string();
    deadlock::steam_root()
        .and_then(|steam| cached_avatar(&steam, &id))
        .or_else(|| url.and_then(cdn_avatar))
        .or_else(|| cdn_avatar(field(&public_profile(&id)?, "avatarFull")?))
}

impl Identity {
    pub fn load(ctx: &Context, steam: Option<&Path>, id: &str) -> Self {
        let mut name = None;
        let mut image = None;
        if id.len() == 17 && id.bytes().all(|b| b.is_ascii_digit()) {
            if let Some(steam) = steam {
                name = std::fs::read_to_string(steam.join("config/loginusers.vdf"))
                    .ok()
                    .and_then(|vdf| persona(&vdf, id));
                image = cached_avatar(steam, id);
            }
            if (name.is_none() || image.is_none())
                && let Some(xml) = public_profile(id)
            {
                name = field(&xml, "steamID").map(String::from).or(name);
                if image.is_none() {
                    image = field(&xml, "avatarFull").and_then(cdn_avatar);
                }
            }
        }
        let name = name
            .filter(|s| valid_name(s))
            .unwrap_or_else(|| "Steam account".into());
        Self {
            name,
            image: image
                .map(|img| ctx.load_texture("Steam avatar", img, egui::TextureOptions::LINEAR)),
        }
    }
}
