use super::wire::{self, Game};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
};

const LIMIT: usize = 4 * 1024 * 1024;
const ZSTD: &[u8] = b"\x28\xb5\x2f\xfd";

pub(super) fn sources(cache: &Path, replays: &[PathBuf]) -> Vec<PathBuf> {
    let mut paths = vec![];
    if let Ok(dirs) = fs::read_dir(cache) {
        for entry in dirs.flatten() {
            let name = entry.file_name();
            if !name
                .to_str()
                .is_some_and(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                || !entry.file_type().is_ok_and(|t| t.is_dir())
            {
                continue;
            }
            if let Ok(files) = fs::read_dir(entry.path()) {
                paths.extend(
                    files
                        .flatten()
                        .filter(|f| f.file_type().is_ok_and(|t| t.is_file()))
                        .map(|f| f.path()),
                );
            }
        }
    }
    // The runtime replay junction and Steam normally point to the same files.
    let mut visited = std::collections::HashSet::new();
    for dir in replays {
        if !visited.insert(dir.canonicalize().unwrap_or_else(|_| dir.clone())) {
            continue;
        }
        let Ok(files) = fs::read_dir(dir) else { continue };
        paths.extend(
            files
                .flatten()
                .filter(|f| f.file_type().is_ok_and(|t| t.is_file()))
                .map(|f| f.path())
                .filter(|p| {
                    p.extension()
                        .is_some_and(|e| e == "dem" || p.to_string_lossy().ends_with(".meta.bz2"))
                }),
        );
    }
    paths
}

pub(super) fn scoreboard(
    path: &Path,
    skip: impl Fn(u64) -> bool,
) -> Option<(Game, Option<String>)> {
    if path.extension().is_some_and(|e| e == "dem") {
        let id = path.file_stem()?.to_str()?.parse().ok()?;
        return (!skip(id))
            .then(|| super::replay::scoreboard(path, id))
            .flatten()
            .map(|game| (game, None));
    }
    let raw = path.file_name()?.to_str()?.strip_suffix(".meta.bz2");
    let f = File::open(path).ok()?;
    if f.metadata().ok()?.len() > LIMIT as u64 {
        return None;
    }
    let mut reader = BufReader::with_capacity(512, f);
    let id = if let Some(stem) = raw {
        stem.split('_').next()?.parse().ok()?
    } else {
        let header = String::from_utf8_lossy(reader.fill_buf().ok()?);
        let (_, tail) = header.split_once("/1422450/")?;
        let (name, _) = tail.split_once(".meta.bz2")?;
        let (id, salt) = name.split_once('_')?;
        salt.parse::<u64>().ok()?;
        id.parse().ok()?
    };
    if skip(id) {
        return None;
    }
    let mut bytes = vec![];
    reader.take(LIMIT as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > LIMIT {
        return None;
    }
    let pos = if raw.is_some() {
        0
    } else {
        bytes
            .windows(4)
            .take(16384)
            .position(|w| w == ZSTD || w.starts_with(b"BZh"))?
    };
    decode_scoreboard(&bytes[pos..], id)
}

pub(super) fn decode_scoreboard(payload: &[u8], id: u64) -> Option<(Game, Option<String>)> {
    if payload.len() > LIMIT {
        return None;
    }
    let mut decoded = vec![];
    let stream: Box<dyn Read + '_> = if payload.starts_with(ZSTD) {
        Box::new(ruzstd::decoding::StreamingDecoder::new(payload).ok()?)
    } else if payload.starts_with(b"BZh") {
        Box::new(bzip2::read::BzDecoder::new(payload))
    } else {
        return None;
    };
    stream
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut decoded)
        .ok()?;
    if decoded.len() > LIMIT {
        return None;
    }
    use sha2::{Digest, Sha256};
    let game = wire::decode_envelope(&decoded, id)?;
    Some((game, Some(format!("{:x}", Sha256::digest(&decoded)))))
}
