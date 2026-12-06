use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};
use tiny_http::{Header, Method, Request, Response, Server};

const LIMIT: u64 = 64 * 1024 * 1024;
const QUOTA: u64 = 4 * 1024 * 1024 * 1024;
const TTL: Duration = Duration::from_secs(86400);
const ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

fn valid_code(code: &str) -> bool {
    code.len() == 16 && code.bytes().all(|b| ALPHABET.contains(&b))
}

fn active(meta: &fs::Metadata) -> bool {
    meta.modified()
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < TTL)
}

fn sweep(dir: &Path) -> io::Result<(u64, usize)> {
    let mut bytes = 0;
    let mut count = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if !meta.is_file() {
            continue;
        }
        if !active(&meta) {
            fs::remove_file(entry.path())?;
        } else {
            bytes += meta.len();
            count += 1;
        }
    }
    Ok((bytes, count))
}

fn check_archive(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut zip = zip::ZipArchive::new(File::open(path)?)?;
    if zip.len() > 512 {
        return Err("Too many entries".into());
    }
    let manifest: serde_json::Value = {
        let entry = zip.by_name("deadlock-local-profile.json")?;
        if entry.size() > 1024 * 1024 || entry.compression() != zip::CompressionMethod::Stored {
            return Err("Invalid manifest".into());
        }
        serde_json::from_reader(entry.take(1024 * 1024 + 1))?
    };
    if manifest["version"] != 2 || manifest["name"].as_str().is_none_or(|s| s.len() > 256) {
        return Err("Invalid profile".into());
    }
    let mods = manifest["mods"].as_array().ok_or("Missing mods")?;
    if mods.len() > 128 {
        return Err("Too many mods".into());
    }
    let mut seen = std::collections::HashSet::new();
    for (i, m) in mods.iter().enumerate() {
        let parts = m["parts"].as_array().ok_or("Missing parts")?;
        if parts.is_empty() && !m["origin"].is_object() {
            return Err("Missing source".into());
        }
        for (j, s) in parts.iter().enumerate() {
            let s = s.as_str().ok_or("Invalid part")?;
            if !(j == 0 && s == "_dir.vpk"
                || j > 0
                    && s.strip_prefix('_')
                        .and_then(|s| s.strip_suffix(".vpk"))
                        .is_some_and(|n| {
                            (3..=5).contains(&n.len()) && n.bytes().all(|v| v.is_ascii_digit())
                        }))
            {
                return Err("Invalid part".into());
            }
            let name = format!("mods/{i}/pak{s}");
            if !seen.insert(name.clone()) {
                return Err("Duplicate".into());
            }
            let mut entry = zip.by_name(&name)?;
            if entry.compression() != zip::CompressionMethod::Stored
                || entry.size() != entry.compressed_size()
                || entry.size() > LIMIT
            {
                return Err("Invalid member".into());
            }
            if j == 0 {
                let mut magic = [0; 4];
                entry.read_exact(&mut magic)?;
                if magic != [0x34, 0x12, 0xaa, 0x55] {
                    return Err("Invalid VPK".into());
                }
            }
        }
    }
    if zip.len() != seen.len() + 1 {
        return Err("Unexpected entry".into());
    }
    Ok(())
}

fn upload(req: &mut Request, dir: &Path) -> Result<String, u16> {
    let length = req.body_length().ok_or(411u16)? as u64;
    if length == 0 || length > LIMIT {
        return Err(413);
    }
    let (used, count) = sweep(dir).map_err(|_| 503u16)?;
    if used + length > QUOTA || count >= 4096 {
        return Err(507);
    }
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| 503u16)?;
    if io::copy(&mut req.as_reader().take(length + 1), &mut file).map_err(|_| 400u16)? != length {
        return Err(400);
    }
    check_archive(file.path()).map_err(|_| 422u16)?;
    let mut bytes = [0; 16];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| 503u16)?;
    let code: String = bytes
        .iter()
        .map(|&v| ALPHABET[(v & 31) as usize] as char)
        .collect();
    file.persist_noclobber(dir.join(&code))
        .map_err(|_| 503u16)?;
    Ok(code)
}

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let dir = PathBuf::from("/data");
    sweep(&dir)?;
    let server = Server::http("0.0.0.0:8080")?;
    let mut cleanup = std::time::Instant::now();
    loop {
        if cleanup.elapsed() >= Duration::from_secs(30) {
            sweep(&dir)?;
            cleanup = std::time::Instant::now();
        }
        let Some(mut req) = server.recv_timeout(Duration::from_secs(30))? else {
            continue;
        };
        let path = req.url();
        if req.method() == &Method::Get && path.strip_prefix('/').is_some_and(valid_code) {
            let file = File::open(dir.join(&path[1..]));
            if let Ok(f) = file
                && f.metadata().is_ok_and(|m| active(&m))
            {
                let response = Response::from_file(f)
                    .with_header(Header::from_bytes("Content-Type", "application/zip").unwrap())
                    .with_header(
                        Header::from_bytes(
                            "Content-Disposition",
                            "attachment; filename=profile.zip",
                        )
                        .unwrap(),
                    );
                let _ = req.respond(response);
                continue;
            }
        }
        let result = if req.method() == &Method::Post && path == "/" {
            upload(&mut req, &dir)
        } else {
            Err(404)
        };
        let response = match result {
            Ok(code) => Response::from_string(code).with_status_code(201),
            Err(status) => Response::from_string("").with_status_code(status),
        };
        let _ = req.respond(response);
    }
}
