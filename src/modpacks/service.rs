use super::{Entry, Pack, Reply, STANDARD, valid_key};
use crate::account::pack_request;
use base64::Engine;
use serde::Deserialize;
use serde_json::{Value, json};

const URL: &str = "https://lacrima.crygup.com/api/modpacks";
#[derive(Deserialize)]
struct Remote {
    id: String,
    owner: String,
    #[serde(default)]
    author: String,
    revision: u64,
    updated: i64,
    title: String,
    description: String,
    mods: Vec<Entry>,
    cover: bool,
}
impl Remote {
    fn pack(self) -> Result<Pack, String> {
        if !valid_key(&self.id)
            || self.owner.len() != 17
            || !self.owner.bytes().all(|b| b.is_ascii_digit())
            || self.revision == 0
        {
            return Err("Invalid modpack response.".into());
        }
        let cover = if self.cover {
            format!("{URL}/{}/cover?v={}", self.id, self.revision)
        } else {
            String::new()
        };
        let p = Pack {
            key: self.id.clone(),
            remote_id: self.id,
            author: if self.author.trim().is_empty() {
                "Steam player".to_owned()
            } else {
                self.author
            },
            owner: self.owner,
            revision: self.revision,
            updated: self.updated,
            title: self.title,
            description: self.description,
            mods: self.mods,
            cover,
            ..Pack::default()
        };
        p.validate()?;
        Ok(p)
    }
}
fn remote(v: Value) -> Result<Pack, String> {
    serde_json::from_value::<Remote>(v)
        .map_err(|e| e.to_string())?
        .pack()
}
#[derive(Deserialize)]
struct Page {
    packs: Vec<Remote>,
    total: usize,
}
fn page(path: &str, signed: bool) -> Result<(Vec<Pack>, usize), String> {
    let result: Page = serde_json::from_value(pack_request("GET", path, signed, None)?)
        .map_err(|e| e.to_string())?;
    Ok((
        result
            .packs
            .into_iter()
            .map(Remote::pack)
            .collect::<Result<_, _>>()?,
        result.total,
    ))
}
pub(super) fn browse(
    q: &str,
    source: Option<crate::online::Site>,
    offset: usize,
) -> Result<(Vec<Pack>, usize), String> {
    let mut encoded = String::new();
    use std::fmt::Write;
    for b in q.trim().chars().take(100).collect::<String>().bytes() {
        write!(encoded, "%{b:02X}").unwrap();
    }
    let site = source.map(|s| format!("&site={s:?}")).unwrap_or_default();
    page(
        &format!("?offset={offset}&limit=40&q={encoded}{site}"),
        false,
    )
}
pub(super) fn mine() -> Result<Vec<Pack>, String> {
    let (packs, _) = page("?mine=1&limit=100", true)?;
    Ok(packs)
}
fn body(p: &Pack) -> Result<Value, String> {
    p.validate()?;
    let mut v = json!({"title":p.title,"description":p.description,"mods":p.mods});
    if !p.image.is_empty() {
        v["cover_png"] = STANDARD.encode(&p.image).into();
    }
    Ok(v)
}
fn path(p: &Pack) -> Result<String, String> {
    if valid_key(&p.remote_id) {
        Ok(format!("/{}", p.remote_id))
    } else {
        Err("Invalid published modpack ID.".into())
    }
}
pub(super) fn published_copy(p: &Pack) -> Result<Pack, String> {
    remote(pack_request("GET", &path(p)?, false, None)?)
}
pub(super) fn publish(p: Pack) -> Result<Reply, String> {
    let mut v = body(&p)?;
    let (method, url) = if p.published() {
        v["revision"] = p.revision.into();
        ("PUT", path(&p)?)
    } else {
        v["create_key"] = p.key.clone().into();
        ("POST", String::new())
    };
    let mut saved = match pack_request(method, &url, true, Some(v.to_string())) {
        Ok(r) if r["pack"].is_object() => {
            let mut current = remote(r["pack"].clone())?;
            current.key = p.key.clone();
            return Ok(Reply::Conflict(p, current));
        }
        Ok(r) => remote(r)?,
        Err(e) if p.published() && e == "The modpack changed. Refresh before editing it." => {
            let mut current = remote(pack_request("GET", &url, false, None)?)?;
            current.key = p.key.clone();
            return Ok(Reply::Conflict(p, current));
        }
        Err(e) => return Err(e),
    };
    saved.key = p.key;
    Ok(Reply::Published(saved))
}
pub(super) fn delete(p: &Pack) -> Result<(), String> {
    pack_request(
        "DELETE",
        &format!("{}?revision={}", path(p)?, p.revision),
        true,
        None,
    )?;
    Ok(())
}
pub(super) fn moderate(p: &Pack, block: bool) -> Result<(), String> {
    pack_request(
        "DELETE",
        &format!(
            "{}/moderation?revision={}&block={}",
            path(p)?,
            p.revision,
            u8::from(block)
        ),
        true,
        None,
    )?;
    Ok(())
}
pub(super) fn share(p: &Pack) -> Result<String, String> {
    if !p.published() || p.dirty {
        return offline_code(p);
    }
    let mut data = body(p)?;
    if p.image.is_empty() && !p.cover.is_empty() && p.published() {
        let url = format!("{URL}{}/cover?v={}", path(p)?, p.revision);
        let out = crate::online::system_tool("curl.exe")
            .args([
                "-q",
                "-fsS",
                "--proto",
                "=https",
                "--max-filesize",
                "1200000",
                "--max-time",
                "20",
                "--",
                &url,
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err("Could not load the modpack cover for sharing.".into());
        }
        data["cover_png"] = STANDARD.encode(out.stdout).into();
    }
    let response = pack_request("POST", "/share", false, Some(data.to_string()))?;
    response["code"]
        .as_str()
        .filter(|s| valid_code(s))
        .map(str::to_owned)
        .ok_or_else(|| "Invalid share code.".into())
}
fn valid_code(code: &str) -> bool {
    code.len() == 16 && code.bytes().all(|b| b.is_ascii_alphanumeric())
}
const CODE_PREFIX: &str = "LMP1-";
const MAX_CODE: usize = 96 * 1024;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shared {
    title: String,
    description: String,
    mods: Vec<Entry>,
    cover_png: Option<String>,
}
fn offline_code(p: &Pack) -> Result<String, String> {
    use std::io::Write;
    p.validate()?;
    let mut out = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let doc = json!({"title":p.title,"description":p.description,"mods":p.mods});
    serde_json::to_writer(&mut out, &doc).map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())?;
    let code = format!(
        "{CODE_PREFIX}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(out.finish().map_err(|e| e.to_string())?)
    );
    if code.len() > MAX_CODE {
        return Err("This pack is too large for an offline share code.".into());
    }
    Ok(code)
}
pub(super) fn import(code: &str) -> Result<Pack, String> {
    use std::io::Read;
    let code = code.trim();
    if code.len() > MAX_CODE {
        return Err("This share code is too long.".into());
    }
    let s: Shared = if let Some(payload) = code.strip_prefix(CODE_PREFIX) {
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(payload)
            .map_err(|_| "Invalid offline share code.")?;
        let mut raw = Vec::new();
        flate2::read::ZlibDecoder::new(&bytes[..])
            .take(512 * 1024 + 1)
            .read_to_end(&mut raw)
            .map_err(|_| "Invalid offline share code.")?;
        if raw.len() > 512 * 1024 {
            return Err("This modpack is too large.".into());
        }
        serde_json::from_slice(&raw).map_err(|_| "Invalid modpack in share code.")?
    } else {
        if !valid_code(code) {
            return Err("Enter a modpack share code.".into());
        }
        let v = pack_request(
            "GET",
            &format!("/share/{}", code.to_ascii_uppercase()),
            false,
            None,
        )?;
        serde_json::from_value(v).map_err(|e| e.to_string())?
    };
    let image = s
        .cover_png
        .map(|b| STANDARD.decode(b))
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let p = Pack {
        title: s.title,
        description: s.description,
        mods: s.mods,
        image,
        ..Default::default()
    };
    p.validate()?;
    Ok(p)
}
