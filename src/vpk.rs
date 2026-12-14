use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn take<'a>(data: &mut &'a [u8], length: usize) -> io::Result<&'a [u8]> {
    let (value, rest) = data
        .split_at_checked(length)
        .ok_or_else(|| invalid("Truncated VPK directory."))?;
    *data = rest;
    Ok(value)
}

fn token<'a>(data: &mut &'a [u8]) -> io::Result<Option<&'a [u8]>> {
    let length = data
        .iter()
        .position(|&byte| byte == 0)
        .ok_or_else(|| invalid("Invalid VPK directory string."))?;
    let value = take(data, length + 1)?;
    Ok((length != 0).then_some(&value[..length]))
}

#[derive(Default)]
pub(crate) struct PreviewResources {
    pub sounds: bool,
    pub model: bool,
    pub override_folders: std::collections::BTreeSet<String>,
}

/// Inspect directory entries without reading model or sound data.
pub(crate) fn preview_resources(mut reader: impl Read) -> io::Result<PreviewResources> {
    let mut header = [0; 12];
    reader.read_exact(&mut header)?;
    if header[..4] != 0x55aa1234u32.to_le_bytes() {
        return Err(invalid("Invalid VPK signature."));
    }
    match u32::from_le_bytes(header[4..8].try_into().unwrap()) {
        1 => (),
        2 => reader.read_exact(&mut [0; 16])?,
        _ => return Err(invalid("Unknown VPK version.")),
    }
    let size = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
    if size > 64 << 20 { return Err(invalid("VPK directory too large.")); }
    let mut tree = Vec::new();
    reader.take(size as u64).read_to_end(&mut tree)?;
    if tree.len() != size { return Err(invalid("Incomplete VPK directory.")); }
    let mut data = tree.as_slice();
    let mut found = PreviewResources::default();
    while let Some(ext) = token(&mut data)? {
        while let Some(folder) = token(&mut data)? {
            let mut populated = false;
            while token(&mut data)?.is_some() {
                let entry = take(&mut data, 18)?;
                if entry[16..] != [0xff, 0xff] { return Err(invalid("Invalid VPK entry.")); }
                let preload = u16::from_le_bytes(entry[4..6].try_into().unwrap()) as usize;
                take(&mut data, preload)?;
                populated |= preload != 0 || entry[12..16] != [0; 4];
            }
            if populated {
                found.sounds |= ext.eq_ignore_ascii_case(b"vsnd_c");
                found.model |= ext.eq_ignore_ascii_case(b"vmdl_c");
                if !found.model && [b"vmat_c".as_slice(), b"vtex_c", b"vnmclip_c"]
                    .iter().any(|kind| ext.eq_ignore_ascii_case(kind)) {
                    found.override_folders.insert(String::from_utf8_lossy(folder).to_ascii_lowercase());
                }
            }
        }
    }
    Ok(found)
}

pub fn files(index: &Path) -> Result<Vec<(PathBuf, String)>> {
    Ok(inspect(index, |_, _, _, _| {})?.0)
}

pub fn config_sources(index: &Path) -> Result<(Option<Vec<u8>>, bool)> {
    let mut community = false;
    let mut regular = false;
    let mut data = inspect(index, |folder, name, ext, entry| {
        if folder==b"deadlock_local" && name==b"settings" && ext==b"json" && entry.size>0 {
            regular=true;
        }
        if folder == b"panorama/scripts" && ext == b"vjs_c" && matches!(name,
            b"ql_shared_presets" | b"qollite_map_schema" | b"bettermap_schema" |
            b"qollite_notifications_config" | b"notif_config" | b"umm_core") {
            community = true;
        }
    })?.1;
    if regular {
        let a=Archive::open(index)?;
        data=Some(a.read(&a.entries["deadlock_local/settings.json"],64*1024)?);
    }
    Ok((data, community))
}

type Package = (Vec<(PathBuf, String)>, Option<Vec<u8>>);

pub(crate) fn resource_name(folder: &[u8], name: &[u8], ext: &[u8]) -> String {
    let [folder, name, ext] = [folder, name, ext].map(String::from_utf8_lossy);
    let mut path = if folder == " " {
        format!("{name}.{ext}")
    } else {
        format!("{folder}/{name}.{ext}")
    };
    path.make_ascii_lowercase();
    path
}

pub fn entries(index: &Path) -> Result<BTreeMap<String, u32>> {
    let mut entries = BTreeMap::new();
    inspect(index, |folder, name, ext, data| {
        entries.insert(resource_name(folder, name, ext), data.crc);
    })?;
    Ok(entries)
}

// Check the winning script during the normal launch scan. Never edit an installed package.
#[derive(Default)]
pub struct LaunchResources {
    pub friends_layout: bool,
    pub cursors: BTreeMap<String, Vec<u8>>,
    tools: bool,
    gem_seen: bool,
    gem: Option<(PathBuf, u64, usize)>,
}

impl LaunchResources {
    pub fn files(&mut self, index: &Path) -> Result<Vec<(PathBuf, String)>> {
        let mut cursor = false;
        let (parts, _) = inspect(index, |folder, name, ext, data| {
            self.friends_layout |= folder.eq_ignore_ascii_case(b"panorama/layout") && name.eq_ignore_ascii_case(b"friends_list") && ext.eq_ignore_ascii_case(b"vxml_c");
            cursor |= ext.eq_ignore_ascii_case(b"bmp") && folder.eq_ignore_ascii_case(b"resource/cursors");
            if name == b"crygup_build_tools" && folder == b"panorama/scripts" && ext == b"vts_c" {
                self.tools = true;
            } else if !self.gem_seen && name == b"build_gem" && folder == b"panorama/scripts/build_gem" && ext == b"vjs_c" {
                self.gem_seen = true;
                self.gem = (data.archive == 0x7fff && data.preload == 0)
                    .then(|| (index.to_owned(), data.offset, data.size));
            }
        })?;
        if cursor {
            let archive = Archive::open(index)?;
            let mut count = 0;
            for (path, resource) in &archive.entries {
                if let Some(name) = path.strip_prefix("resource/cursors/")
                    && crate::online::cursor_image(name)
                {
                    count += 1;
                    if self.cursors.contains_key(name) { continue; }
                    let bytes = archive.read(resource, 2 * 1024 * 1024)?;
                    crate::online::validate_cursor(&bytes)?;
                    self.cursors.insert(name.to_owned(), bytes);
                }
            }
            // Packed files win over loose files even in later search paths.
            if count == archive.entries.len() { return Ok(Vec::new()); }
            if count > 0 {
                return Err("Install cursor bitmaps separately from other game files.".into());
            }
        }
        Ok(parts)
    }

    pub fn stage(self, addons: &Path) -> Result<()> {
        use std::io::{Seek, SeekFrom};
        if let Some((path, offset, len)) = self.gem.filter(|(_, _, len)| self.tools && *len <= 2_000_000) {
            let mut file = File::open(path)?;
            file.seek(SeekFrom::Start(offset))?;
            let mut data = vec![0; len];
            file.read_exact(&mut data)?;
            if let Some(resource) = gem_adapter(data) {
                let key = b"vjs_c\0panorama/scripts/build_gem\0build_gem\0";
                fs::write(addons.join("pak01_dir.vpk"), single_resource(key, &resource))?;
            }
        }
        Ok(())
    }
}

pub fn single_resource(key: &[u8], resource: &[u8]) -> Vec<u8> {
    let mut tree = key.to_vec();
    inline_entry(&mut tree, resource, 0);
    inline_package(tree, resource)
}

pub fn cursor_package(images: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let mut tree = b"bmp\0resource/cursors\0".to_vec();
    let mut data = Vec::new();
    for (name, image) in images {
        tree.extend(name.trim_end_matches(".bmp").as_bytes());
        tree.push(0);
        inline_entry(&mut tree, image, data.len() as u32);
        data.extend(image);
    }
    inline_package(tree, &data)
}

fn inline_entry(tree: &mut Vec<u8>, resource: &[u8], offset: u32) {
    tree.extend(crc32fast::hash(resource).to_le_bytes());
    tree.extend([0, 0, 0xff, 0x7f]);
    tree.extend(offset.to_le_bytes());
    tree.extend((resource.len() as u32).to_le_bytes());
    tree.extend([0xff, 0xff]);
}

// Reserve the directory first so even a large set of edits only holds one clip in memory.
pub fn write_sounds<'a>(
    out: &Path,
    paths: impl Iterator<Item = &'a str>,
    render: impl Fn(&str) -> Result<Vec<u8>>,
) -> Result<()> {
    let mut folders = BTreeMap::<&str, Vec<_>>::new();
    for path in paths {
        let (folder, name) = path.strip_suffix(".vsnd_c")
            .and_then(|p| p.rsplit_once('/')).ok_or("Invalid sound name.")?;
        folders.entry(folder).or_default().push((name, path));
    }
    let mut tree = b"vsnd_c\0".to_vec();
    let mut entries = Vec::new();
    for (folder, clips) in folders {
        tree.extend(folder.bytes());
        tree.push(0);
        for (name, path) in clips {
            tree.extend(name.bytes());
            tree.push(0);
            entries.push((path, tree.len()));
            tree.extend([0; 18]);
        }
        tree.push(0);
    }
    if entries.is_empty() { return Ok(()); }
    tree.pop(); // inline_package ends the last folder, extension and directory.
    let mut header = inline_package(tree, &[]);
    let mut file = File::create_new(out)?;
    file.seek(SeekFrom::Start(header.len() as u64))?;
    let mut length = 0u32;
    let mut entry = Vec::with_capacity(18);
    for (path, at) in entries {
        let sound = render(path)?;
        entry.clear();
        inline_entry(&mut entry, &sound, length);
        header[28 + at..28 + at + 18].copy_from_slice(&entry);
        length = length.checked_add(u32::try_from(sound.len())?)
            .ok_or("Sound edits exceed the 4 GB package limit.")?;
        file.write_all(&sound)?;
    }
    header[12..16].copy_from_slice(&length.to_le_bytes());
    file.rewind()?;
    file.write_all(&header)?;
    Ok(())
}

fn inline_package(mut tree: Vec<u8>, resource: &[u8]) -> Vec<u8> {
    let length = resource.len() as u32;
    tree.extend([0, 0, 0]);
    let mut package = [0x55aa1234u32, 2, tree.len() as u32, length, 0, 0, 0]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    package.extend(tree);
    package.extend(resource);

    package
}

fn gem_adapter(mut data: Vec<u8>) -> Option<Vec<u8>> {
    // Only extend the known plain JS layout with a trailing DATA block.
    let n = |pos| Some(u32::from_le_bytes(data.get(pos..pos+4)?.try_into().ok()?) as usize);
    if n(0)? != data.len() || n(8)? != 8 || n(12)? != 2 || data.get(28..32)? != b"DATA" {
        return None;
    }
    let start = 32 + n(32)?;
    if start < 40 || start + n(36)? != data.len() { return None; }
    let js = std::str::from_utf8(&data[start..]).ok()?;
    let row = "rowPanels[build.id] = row;";
    let favorite = "row.SetHasClass(\"GemFavourite\", !!favourites[k]);";
    if js.matches(row).count() != 1 || js.matches(favorite).count() != 1 || js.contains("oncontextmenu") {
        return None;
    }
    let script = js.replace(row, include_str!("../game-mod/build-gem.js"))
        .replace(favorite, &format!("if (row.BHasClass(\"GemFavourite\") !== !!favourites[k]) $.DispatchEvent(\"ClientUI_FireOutput\", \"crygup_build_rows\");\n{favorite}"));
    data.truncate(start);
    data[36..40].copy_from_slice(&(script.len() as u32).to_le_bytes());
    data.extend_from_slice(script.as_bytes());
    let len = data.len() as u32;
    data[..4].copy_from_slice(&len.to_le_bytes());
    Some(data)
}

#[derive(Clone, Copy)]
pub struct Resource {
    pub crc: u32,
    archive: u16,
    pub preload: u16,
    offset: u64,
    pub size: usize,
    entry: u64,
}

pub struct Archive {
    parts: Vec<(PathBuf, String)>,
    pub entries: BTreeMap<String, Resource>,
}

impl Archive {
    // Let catalogs build a compact, filtered index without retaining unrelated entries.
    pub fn scan(
        index: &Path,
        visit: impl FnMut(&[u8], &[u8], &[u8], Resource),
    ) -> Result<Self> {
        let (parts, _) = inspect(index, visit)?;
        Ok(Self { parts, entries: BTreeMap::new() })
    }

    pub fn with_entries(&self, entries: BTreeMap<String, Resource>) -> Self {
        Self { parts: self.parts.clone(), entries }
    }

    pub fn open(index: &Path) -> Result<Self> {
        let mut entries = BTreeMap::new();
        let mut duplicate = false;
        let (parts, _) = inspect(index, |folder, name, ext, data| {
            duplicate |= entries
                .insert(resource_name(folder, name, ext), data)
                .is_some();
        })?;
        if duplicate {
            return Err(invalid("Ambiguous duplicate VPK paths.").into());
        }
        Ok(Self { parts, entries })
    }

    pub fn read(&self, resource: &Resource, limit: usize) -> Result<Vec<u8>> {
        let preload = resource.preload as usize;
        let length = preload + resource.size;
        if length > limit {
            return Err(invalid("Resource too large for automatic repair.").into());
        }
        let mut bytes = vec![0; length];
        if preload > 0 {
            let mut file = File::open(&self.parts[0].0)?;
            file.seek(SeekFrom::Start(resource.entry + 18))?;
            file.read_exact(&mut bytes[..preload])?;
        }
        if resource.size > 0 {
            let part = if resource.archive == 0x7fff {
                &self.parts[0]
            } else {
                let suffix = format!("_{:03}.vpk", resource.archive);
                self.parts
                    .iter()
                    .find(|p| p.1 == suffix)
                    .ok_or("Missing VPK part.")?
            };
            let mut file = File::open(&part.0)?;
            file.seek(SeekFrom::Start(resource.offset))?;
            file.read_exact(&mut bytes[preload..])?;
        }
        if crc32fast::hash(&bytes) != resource.crc {
            return Err(invalid("VPK resource checksum mismatch.").into());
        }
        Ok(bytes)
    }

    // Keep the original directory, preload bytes and split parts intact. Only redirect
    // changed entries to new inline payloads. A modified archive cannot retain a signature.
    pub fn patched_copy(&self, out: &Path, changes: &BTreeMap<String, Vec<u8>>) -> Result<()> {
        let mut total = 0u64;
        for (part, _) in &self.parts {
            total = total.saturating_add(fs::metadata(part)?.len());
            if total > 4 * 1024 * 1024 * 1024 {
                return Err("This mod exceeds the 4 GB repair limit.".into());
            }
        }
        let mut source = File::open(&self.parts[0].0)?;
        let mut header = [0; 12];
        source.read_exact(&mut header)?;
        let v2 = header[4] == 2;
        let start = u32::from_le_bytes(header[8..12].try_into()?) as u64 + if v2 { 28 } else { 12 };
        let mut end = self
            .entries
            .values()
            .filter(|r| r.archive == 0x7fff && r.size > 0)
            .map(|r| r.offset + r.size as u64)
            .max()
            .unwrap_or(start);
        let mut file = File::create_new(out)?;
        source.rewind()?;
        if io::copy(&mut source.take(end), &mut file)? != end {
            return Err(invalid("Truncated VPK payload.").into());
        }
        for (path, bytes) in changes {
            let r = self.entries.get(path).ok_or("Missing repair target.")?;
            let (preload, rest) = bytes
                .split_at_checked(r.preload as usize)
                .ok_or("Invalid preload size.")?;
            file.seek(SeekFrom::Start(r.entry))?;
            file.write_all(&crc32fast::hash(bytes).to_le_bytes())?;
            file.write_all(&r.preload.to_le_bytes())?;
            file.write_all(&0x7fffu16.to_le_bytes())?;
            file.write_all(&u32::try_from(end - start)?.to_le_bytes())?;
            file.write_all(&u32::try_from(rest.len())?.to_le_bytes())?;
            file.write_all(&[0xff, 0xff])?;
            file.write_all(preload)?;
            file.seek(SeekFrom::Start(end))?;
            file.write_all(rest)?;
            end += rest.len() as u64;
        }
        if v2 {
            file.seek(SeekFrom::Start(12))?;
            file.write_all(&u32::try_from(end - start)?.to_le_bytes())?;
            file.write_all(&[0; 12])?;
        }
        drop(file);
        for (src, suffix) in &self.parts[1..] {
            let base = out
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_suffix("_dir.vpk"))
                .ok_or("Invalid output name.")?;
            let mut target = File::create_new(out.with_file_name(format!("{base}{suffix}")))?;
            io::copy(&mut File::open(src)?, &mut target)?;
        }
        let check = Self::open(out)?;
        for (path, bytes) in changes {
            let r = check.entries.get(path).ok_or("Missing repaired file.")?;
            if check.read(r, bytes.len())? != *bytes {
                return Err("Repaired VPK failed verification.".into());
            }
        }
        Ok(())
    }
}

fn inspect(index: &Path, mut visit: impl FnMut(&[u8], &[u8], &[u8], Resource)) -> Result<Package> {
    let mut file = File::open(index)?;
    let mut header = [0; 12];
    file.read_exact(&mut header)?;
    let version = u32::from_le_bytes(header[4..8].try_into()?);
    let tree_length = u32::from_le_bytes(header[8..12].try_into()?) as usize;
    if header[..4] != [0x34, 0x12, 0xaa, 0x55] || !matches!(version, 1 | 2) {
        return Err(invalid("Select a Source VPK file.").into());
    }
    if version == 2 {
        file.read_exact(&mut [0; 16])?;
    }
    if tree_length > 64 * 1024 * 1024 {
        return Err(invalid("The VPK directory is larger than 64 MB.").into());
    }

    let header_len = if version == 2 { 28 } else { 12 };
    let mut directory = vec![0; tree_length];
    file.read_exact(&mut directory)?;
    let mut data = directory.as_slice();
    let mut shards = BTreeMap::new();
    let mut embedded_end = 0;
    let mut entries = 0;
    let mut path_bytes = 0;
    let mut manifest = None;
    while let Some(extension) = token(&mut data)? {
        while let Some(folder) = token(&mut data)? {
            while let Some(name) = token(&mut data)? {
                let length = folder.len() + name.len() + extension.len() + 2;
                path_bytes += length;
                if entries >= 1_000_000 || length > 4096 || path_bytes > 128 * 1024 * 1024 {
                    return Err(invalid("VPK paths exceed the size limit.").into());
                }
                let at = header_len + (tree_length - data.len()) as u64;
                let entry = take(&mut data, 18)?;
                if entry[16..] != [0xff, 0xff] {
                    return Err(invalid("Invalid VPK directory entry.").into());
                }
                let preload = u16::from_le_bytes(entry[4..6].try_into()?);
                let archive = u16::from_le_bytes(entry[6..8].try_into()?);
                let offset = u32::from_le_bytes(entry[8..12].try_into()?) as u64;
                let size = u32::from_le_bytes(entry[12..16].try_into()?) as u64;
                let preloaded = take(&mut data, preload as usize)?;
                let crc = u32::from_le_bytes(entry[..4].try_into()?);
                visit(
                    folder,
                    name,
                    extension,
                    Resource {
                        crc,
                        archive,
                        preload,
                        entry: at,
                        size: size as usize,
                        offset: offset
                            + if archive == 0x7fff {
                                header_len + tree_length as u64
                            } else {
                                0
                            },
                    },
                );
                if size == 0 && extension == b"json" && folder == b"deadlock_local" && name == b"settings" {
                    if preloaded.is_empty() || manifest.is_some() {
                        return Err(invalid("Invalid lacrima settings manifest.").into());
                    }
                    manifest = Some(preloaded.to_vec());
                }
                entries += 1;
                if size > 0 && archive == 0x7fff {
                    embedded_end = embedded_end.max(offset + size);
                } else if size > 0 {
                    let end = shards.entry(archive).or_insert(0);
                    *end = (*end).max(offset + size);
                }
            }
        }
    }
    if entries == 0 {
        return Err(invalid("The VPK contains no files.").into());
    }
    if embedded_end > 0 && file.metadata()?.len() < header_len + tree_length as u64 + embedded_end {
        return Err(invalid("The VPK file is incomplete.").into());
    }

    let stem = index
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("Invalid VPK file name."))?;
    let lower = stem.to_ascii_lowercase();
    let mut result = vec![(index.to_path_buf(), "_dir.vpk".into())];
    for (archive, end) in shards {
        let base = lower
            .strip_suffix("_dir")
            .ok_or_else(|| invalid("Select the _dir.vpk file for a split package."))?;
        let suffix = format!("_{archive:03}.vpk");
        let name = format!("{}{suffix}", &stem[..base.len()]);
        let path = index.with_file_name(&name);
        if !matches!(fs::metadata(&path), Ok(metadata) if metadata.is_file() && metadata.len() >= end)
        {
            return Err(invalid(&format!("Missing or incomplete VPK part: {name}")).into());
        }
        result.push((path, suffix));
    }
    Ok((result, manifest))
}
