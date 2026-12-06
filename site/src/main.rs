mod catalog;
mod presets;

use catalog::{Entry, MAX_BYTES, MAX_PACKAGE, MAX_ROWS, Release};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, time::UNIX_EPOCH};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temp, bytes)?;
    fs::rename(temp, path)?;
    Ok(())
}

fn publish(assets: &Path) -> Result<()> {
    let entries: Vec<Entry> = serde_json::from_slice(&fs::read("catalog.json")?)?;
    if entries.is_empty() || entries.len() > MAX_ROWS {
        return Err(format!("Expected 1 to {MAX_ROWS} mods.").into());
    }
    fs::create_dir_all(assets)?;
    let legacy = assets.join("releases.json");
    let prior: serde_json::Value = if legacy.exists() {
        serde_json::from_slice(&fs::read(&legacy)?)?
    } else {
        serde_json::Value::Null
    };
    let mut releases = serde_json::Map::new();
    let mut catalog = Vec::new();
    for info in entries {
        let id = &info.id;
        if !info.valid() || releases.contains_key(id) {
            return Err(format!("Invalid or duplicate catalog entry: {id}").into());
        }
        let path = format!("packages/{id}.vpk");
        let meta = fs::metadata(&path).map_err(|e| format!("{path}: {e}"))?;
        if meta.len() > MAX_PACKAGE {
            return Err(format!("{path} exceeds 4 MiB").into());
        }
        let data = fs::read(&path)?;
        if data.len() < 12 || !data.starts_with(&[0x34, 0x12, 0xaa, 0x55]) {
            return Err(format!("Invalid mod package {id}").into());
        }
        let sha256 = format!("{:x}", Sha256::digest(&data));
        let prev = &prior[id];
        let last = prev["updated"].as_i64().unwrap_or(0);
        let updated = if prev["sha256"].as_str() == Some(&sha256) && last > 0 {
            last
        } else {
            i64::try_from(meta.modified()?.duration_since(UNIX_EPOCH)?.as_secs())?.max(last + 1)
        };
        let output = assets.join(format!("{id}-{sha256}.vpk"));
        if !output.exists() || fs::read(&output)? != data {
            replace(&output, &data)?;
        }
        releases.insert(
            id.clone(),
            serde_json::json!({"sha256":sha256, "updated":updated}),
        );
        catalog.push(Release {
            info,
            sha256,
            updated,
        });
    }
    let json = serde_json::to_vec(&catalog)?;
    if json.len() as u64 > MAX_BYTES {
        return Err("Catalog too large.".into());
    }
    // Publish complete indexes only after every package is available.
    replace(&legacy, &serde_json::to_vec(&releases)?)?;
    replace(&assets.join("catalog.json"), &json)?;
    println!("Published {} mods to {}", catalog.len(), assets.display());
    Ok(())
}

fn publish_presets(assets: &Path) -> Result<()> {
    let entries = presets::parse(&fs::read("presets.json")?)?;
    let json = serde_json::to_vec(&entries)?;
    fs::create_dir_all(assets)?;
    replace(&assets.join("catalog.json"), &json)?;
    println!("Published {} performance presets.", entries.len());
    Ok(())
}

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("--presets") => publish_presets(Path::new("/var/www/deadlock-crygup/assets/presets")),
        Some("--live") => publish(Path::new("/var/www/deadlock-crygup/assets/mods")),
        None => {
            publish(Path::new("public/assets/mods"))?;
            publish_presets(Path::new("public/assets/presets"))?;
            fs::copy("emblem.png", "public/assets/emblem.png")?;
            fs::write("public/index.html", include_str!("index.html"))?;
            Ok(())
        }
        _ => Err("Run without arguments for a preview, --live for mods, or --presets for performance presets.".into()),
    }
}
