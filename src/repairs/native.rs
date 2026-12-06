use crate::vpk::{Archive, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::Read, ops::Range, path::Path};

const FILE_LIMIT: usize = 8 * 1024 * 1024;
const TOTAL_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Stock(Option<Archive>);

#[derive(Serialize, Deserialize)]
struct Base {
    crc: u32,
    mod_crc: u32,
    snapshot: Option<u32>,
}

fn bounded(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut data)?;
    if data.len() > limit {
        return Err("File too large for automatic repair.".into());
    }
    Ok(data)
}

fn localization(path: &str) -> bool {
    path.strip_prefix("resource/localization/")
        .and_then(|s| s.strip_suffix(".txt"))
        .is_some_and(|s| {
            s.split('/').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            })
        })
}

fn style(path: &str) -> bool {
    path.starts_with("panorama/styles/") && path.ends_with(".vcss_c")
}

fn plain(path: &str) -> bool {
    (path.starts_with("scripts/") || path.starts_with("panorama/"))
        && matches!(
            path.rsplit('.').next(),
            Some("txt" | "css" | "js" | "xml" | "kv3")
        )
}

fn text(data: &[u8]) -> Option<&str> {
    if data.contains(&0) {
        return None;
    }
    std::str::from_utf8(data).ok()
}

// Restrict edits to one contiguous span of whole lines per side. Ambiguous,
// overlapping, and interleaved edits must go back to the mod author.
fn merge_text(base: &[u8], custom: &[u8], now: &[u8]) -> Option<Vec<u8>> {
    fn edit<'a>(base: &str, side: &'a str) -> (Range<usize>, &'a str) {
        let lines = |(a, b): (&str, &str)| (a == b).then_some(a.len());
        let start: usize = base
            .split_inclusive('\n')
            .zip(side.split_inclusive('\n'))
            .map_while(lines)
            .sum();
        let tail: usize = base[start..]
            .split_inclusive('\n')
            .rev()
            .zip(side[start..].split_inclusive('\n').rev())
            .map_while(lines)
            .sum();
        (start..base.len() - tail, &side[start..side.len() - tail])
    }
    let base = text(base)?;
    let mut edits = [edit(base, text(custom)?), edit(base, text(now)?)];
    edits.sort_by_key(|(range, _)| range.start);
    let [(a, one), (b, two)] = edits;
    if a.end > b.start || (a.end == b.start && (a.is_empty() || b.is_empty())) {
        return None;
    }
    Some(
        [
            &base[..a.start],
            one,
            &base[a.end..b.start],
            two,
            &base[b.end..],
        ]
        .concat()
        .into_bytes(),
    )
}

struct Tokens<'a> {
    language: &'a str,
    // Original spelling, quoted value, and its offset in the source.
    entries: BTreeMap<String, (&'a str, &'a str, usize)>,
    end: usize,
}

fn trim(mut input: &str) -> &str {
    loop {
        input = input.trim_start();
        if !input.starts_with("//") {
            return input;
        }
        input = input.split_once('\n').map_or("", |(_, rest)| rest);
    }
}

fn quoted<'a>(input: &mut &'a str) -> Option<&'a str> {
    let src = trim(input);
    let mut bytes = src.bytes().enumerate();
    if bytes.next()?.1 != b'"' {
        return None;
    }
    while let Some((i, b)) = bytes.next() {
        if b == b'\\' {
            bytes.next()?;
        } else if b == b'"' {
            *input = &src[i + 1..];
            return Some(&src[..=i]);
        }
    }
    None
}

fn tokens(data: &[u8]) -> Option<Tokens<'_>> {
    let mut input = text(data)?.trim_start_matches('\u{feff}');
    if !quoted(&mut input)?.eq_ignore_ascii_case("\"lang\"") {
        return None;
    }
    input = trim(input).strip_prefix('{')?;
    if !quoted(&mut input)?.eq_ignore_ascii_case("\"Language\"") {
        return None;
    }
    let language = quoted(&mut input)?;
    let mut next = quoted(&mut input)?;
    // Item names include search aliases in the same language as the display names.
    if next.eq_ignore_ascii_case("\"Language_search\"") {
        if !quoted(&mut input)?.eq_ignore_ascii_case(language) {
            return None;
        }
        next = quoted(&mut input)?;
    }
    if !next.eq_ignore_ascii_case("\"Tokens\"") {
        return None;
    }
    input = trim(input).strip_prefix('{')?;
    let mut entries = BTreeMap::new();
    while !trim(input).starts_with('}') {
        let key = quoted(&mut input)?;
        let val = quoted(&mut input)?;
        let pos = data.len() - input.len() - val.len();
        if entries.len() >= 100_000
            || key.len() <= 2
            || key.contains('\\')
            || entries
                .insert(key.to_ascii_lowercase(), (key, val, pos))
                .is_some()
        {
            return None;
        }
    }
    let end = data.len() - input.len();
    input = trim(input).strip_prefix('}')?;
    input = trim(input).strip_prefix('}')?;
    trim(input).is_empty().then_some(Tokens {
        language,
        entries,
        end,
    })
}

fn merge_tokens(old: Option<&[u8]>, custom: &[u8], now: &[u8]) -> Option<Vec<u8>> {
    let base = if let Some(data) = old {
        Some(tokens(data)?)
    } else {
        None
    };
    let ours = tokens(custom)?;
    let game = tokens(now)?;
    if !game.language.eq_ignore_ascii_case(ours.language)
        || base
            .as_ref()
            .is_some_and(|b| !game.language.eq_ignore_ascii_case(b.language))
        || !ours.entries.keys().any(|k| game.entries.contains_key(k))
    {
        return None;
    }
    let mut edits = BTreeMap::new();
    let mut extra = String::new();
    for (id, (key, val, _)) in &game.entries {
        if let Some((_, mine, pos)) = ours.entries.get(id) {
            if let Some(base) = &base
                && val != mine
            {
                let previous = base.entries.get(id).map(|t| t.1);
                if previous == Some(mine) {
                    edits.insert(*pos, (mine.len(), *val));
                } else if previous != Some(val) {
                    return None;
                }
            }
        } else {
            extra.push_str(&format!("\n\t\t{key}\t{val}"));
        }
    }
    if !extra.is_empty() {
        extra.push('\n');
        edits.insert(ours.end, (0, &extra));
    }
    let mut result = Vec::new();
    let mut start = 0;
    for (pos, (len, val)) in edits {
        result.extend_from_slice(&custom[start..pos]);
        result.extend_from_slice(val.as_bytes());
        start = pos + len;
    }
    result.extend_from_slice(&custom[start..]);
    Some(result)
}

struct Style<'a> {
    metadata: Vec<(&'a [u8], &'a [u8])>,
    refs: &'a [u8],
    css: &'a str,
}

fn parse_style(raw: &[u8]) -> Option<Style<'_>> {
    let n = |i| Some(u32::from_le_bytes(raw.get(i..i + 4)?.try_into().ok()?) as usize);
    if n(0)? != raw.len() || raw.get(4..8)? != [12, 0, 3, 0] || n(8)? != 8 {
        return None;
    }
    let count = n(12)?;
    if count > 4 {
        return None;
    }
    let mut end = 16 + 12 * count;
    let mut metadata = Vec::new();
    let mut data = None;
    for i in (16..end).step_by(12) {
        let tag = raw.get(i..i + 4)?;
        let start = i + 4 + n(i + 4)?;
        if start < end {
            return None;
        }
        end = start + n(i + 8)?;
        let block = raw.get(start..end)?;
        match tag {
            b"DATA" if data.is_none() => data = Some(block),
            b"SrMa" => {} // The old source map no longer corresponds to the merged sheet.
            b"RERL" | b"RED2" if !metadata.iter().any(|(k, _)| *k == tag) => {
                metadata.push((tag, block))
            }
            _ => return None,
        }
    }
    let data = data?;
    let count = u16::from_le_bytes(data.get(4..6)?.try_into().ok()?);
    let mut pos = 6;
    for _ in 0..count {
        pos += data.get(pos..)?.iter().position(|&c| c == 0)? + 9;
    }
    Some(Style {
        metadata,
        refs: data.get(4..pos)?,
        css: text(data.get(pos..)?)?,
    })
}

// Many HUD mods append their own rules to a shipped stylesheet. Reapply only
// that suffix to the new sheet with the new game's dependency records.
fn merge_style(base: &[u8], custom: &[u8], now: &[u8]) -> Option<Vec<u8>> {
    let old = parse_style(base)?;
    let ours = parse_style(custom)?;
    let latest = parse_style(now)?;
    if old.metadata != ours.metadata || old.refs != ours.refs || old.css.is_empty() {
        return None;
    }
    let suffix = ours.css.strip_prefix(old.css)?;
    if latest.css.ends_with(suffix) {
        return Some(now.to_vec());
    }
    let css = [latest.css, suffix].concat();
    let mut payload = crc32fast::hash(css.as_bytes()).to_le_bytes().to_vec();
    payload.extend(latest.refs);
    payload.extend(css.as_bytes());
    let count = latest.metadata.len() + 1;
    let mut raw = vec![0; 16 + 12 * count];
    raw[..12].copy_from_slice(&now[..12]);
    raw[12] = count as u8;
    for (j, (tag, block)) in latest
        .metadata
        .into_iter()
        .chain([(b"DATA".as_slice(), payload.as_slice())])
        .enumerate()
    {
        raw.resize(raw.len().next_multiple_of(16), 0);
        let i = 16 + 12 * j;
        let delta = (raw.len() - i - 4) as u32;
        raw[i..i + 4].copy_from_slice(tag);
        raw[i + 4..i + 8].copy_from_slice(&delta.to_le_bytes());
        raw[i + 8..i + 12].copy_from_slice(&(block.len() as u32).to_le_bytes());
        raw.extend(block);
    }
    let length = raw.len() as u32;
    raw[..4].copy_from_slice(&length.to_le_bytes());
    Some(raw)
}

impl Stock {
    pub fn run(
        &mut self,
        folder: &Path,
        game: &Path,
        out: Option<&Path>,
    ) -> Result<(Vec<String>, Vec<String>)> {
        let game = game.join("game/citadel");
        if self.0.is_none() {
            self.0 = Some(Archive::open(&game.join("pak01_dir.vpk"))?);
        }
        let stock = self.0.as_ref().unwrap();
        let package = Archive::open(&folder.join("pak_dir.vpk"))?;
        let base_dir = folder.join("repair-baseline");
        let mut base: BTreeMap<String, Base> = BTreeMap::new();
        let mut legacy: Option<BTreeMap<String, u32>> = None;
        let staging = if base_dir.try_exists()? {
            base = serde_json::from_slice(&bounded(&base_dir.join("index.json"), TOTAL_LIMIT)?)?;
            None
        } else {
            let old = folder.join("panorama-baseline.json");
            if old.try_exists()? {
                legacy = Some(serde_json::from_slice(&bounded(&old, TOTAL_LIMIT)?)?);
            }
            Some(tempfile::tempdir_in(folder)?)
        };
        let (mut snapshot_size, mut snapshot_count) = (0, 0);
        let mut fixes = BTreeMap::new();
        let mut review = Vec::new();
        let mut fixed_size = 0;
        for (path, entry) in &package.entries {
            let loc = localization(path);
            let latest = stock.entries.get(path);
            // Most shipped localization files are loose. Never resolve other VPK
            // paths against the filesystem.
            let mut data = None;
            let mut current = latest.map(|r| r.crc);
            if latest.is_none() && loc {
                let loose = game.join(path);
                if loose.is_file() {
                    let bytes = bounded(&loose, FILE_LIMIT)?;
                    current = Some(crc32fast::hash(&bytes));
                    data = Some(bytes);
                }
            }
            let mut load = || data.take().or_else(|| stock.read(latest?, FILE_LIMIT).ok());
            let mut bytes = None;
            if let Some(stage) = &staging {
                let original = match &legacy {
                    Some(old) if path.starts_with("panorama/") => old.get(path).copied(),
                    _ => current,
                };
                if let Some(crc) = original {
                    let mut snapshot = None;
                    if original == current
                        && crc != entry.crc
                        && (loc || style(path) || plain(path))
                        && snapshot_count < 128
                        && snapshot_size < TOTAL_LIMIT
                    {
                        bytes = load();
                        if let Some(raw) = &bytes
                            && snapshot_size + raw.len() <= TOTAL_LIMIT
                        {
                            snapshot = Some(snapshot_count);
                            fs::write(stage.path().join(snapshot_count.to_string()), raw)?;
                            snapshot_size += raw.len();
                            snapshot_count += 1;
                        }
                    }
                    base.insert(
                        path.clone(),
                        Base {
                            crc,
                            mod_crc: entry.crc,
                            snapshot,
                        },
                    );
                }
            }
            let old = base.get(path);
            let changed = old.map(|s| s.crc) != current;
            if current == Some(entry.crc) || (!changed && (!loc || current.is_none())) {
                continue;
            }
            let attempt = || -> Option<Vec<u8>> {
                let old = old?;
                if changed && old.mod_crc != entry.crc {
                    return None;
                }
                let now = bytes.or_else(load)?;
                let custom = package.read(entry, FILE_LIMIT).ok()?;
                if old.crc == entry.crc {
                    return Some(now);
                }
                let previous = if changed {
                    let b = bounded(&base_dir.join(old.snapshot?.to_string()), FILE_LIMIT).ok()?;
                    if crc32fast::hash(&b) != old.crc {
                        return None;
                    }
                    b
                } else {
                    Vec::new()
                };
                if loc {
                    merge_tokens(changed.then_some(previous.as_slice()), &custom, &now)
                } else if style(path) {
                    merge_style(&previous, &custom, &now)
                } else if plain(path) {
                    merge_text(&previous, &custom, &now)
                } else {
                    None
                }
            };
            match attempt() {
                Some(data) if crc32fast::hash(&data) == entry.crc => {}
                Some(data)
                    if data.len() >= entry.preload as usize
                        && fixed_size + data.len() <= TOTAL_LIMIT =>
                {
                    fixed_size += data.len();
                    fixes.insert(path.clone(), data);
                }
                _ if changed => review.push(path.clone()),
                _ => {}
            }
        }
        // Commit the original game snapshot only once. Undo and later game updates
        // always compare against the same original mod and base, never a repair.
        if let Some(stage) = staging {
            let index = serde_json::to_vec(&base)?;
            if index.len() > TOTAL_LIMIT {
                return Err("Too many files for automatic repair.".into());
            }
            fs::write(stage.path().join("index.json"), index)?;
            fs::rename(stage.path(), base_dir)?;
        }
        if let Some(out) = out
            && !fixes.is_empty()
            && review.is_empty()
        {
            package.patched_copy(out, &fixes)?;
        }
        Ok((fixes.into_keys().collect(), review))
    }
}
