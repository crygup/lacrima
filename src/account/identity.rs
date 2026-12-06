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
impl Identity {
    pub fn load(ctx: &Context, steam: Option<&Path>, id: &str) -> Self {
        let mut name = None;
        let mut image = None;
        if id.len() == 17 && id.bytes().all(|b| b.is_ascii_digit()) {
            if let Some(steam) = steam {
                name = std::fs::read_to_string(steam.join("config/loginusers.vdf"))
                    .ok()
                    .and_then(|vdf| persona(&vdf, id));
                image = std::fs::read(steam.join(format!("config/avatarcache/{id}.png")))
                    .ok()
                    .and_then(|b| decode(&b, 128));
            }
            if (name.is_none() || image.is_none())
                && let Some(bytes) =
                    get(&format!("https://steamcommunity.com/profiles/{id}/?xml=1"))
                && let Ok(xml) = std::str::from_utf8(&bytes)
                && field(xml, "steamID64") == Some(id)
            {
                name = field(xml, "steamID").map(String::from).or(name);
                if image.is_none()
                    && let Some(url) = field(xml, "avatarFull")
                    && let Some(hash) = url
                        .rsplit('/')
                        .next()
                        .and_then(|s| s.strip_suffix("_full.jpg"))
                    && hash.len() == 40
                    && hash.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    image = get(&format!("https://avatars.steamstatic.com/{hash}_full.jpg"))
                        .and_then(|b| decode(&b, 128));
                }
            }
        }
        let name = name
            .filter(|s| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
            .unwrap_or_else(|| "Steam account".into());
        Self {
            name,
            image: image
                .map(|img| ctx.load_texture("Steam avatar", img, egui::TextureOptions::LINEAR)),
        }
    }
}
