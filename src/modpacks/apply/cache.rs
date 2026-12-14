use super::{has_variant, trusted_origin};
use crate::{
    deadlock::{self, Mod},
    modpacks::{Entry, Pack},
    vpk::{self, Result},
};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{BTreeSet, VecDeque},
    fs,
    path::{Path, PathBuf},
};
use tempfile::{NamedTempFile, TempDir};

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn directories(root: &Path, pack: &Pack) -> impl Iterator<Item = PathBuf> {
    super::pack_keys(&pack.key, &pack.remote_id)
        .into_iter()
        .map(|key| root.join("modpack-downloads").join(digest(key.as_bytes())))
}

fn receipt_name(entry: &Entry) -> String {
    let key = format!("{}\0{}\0{:?}", entry.site.label(), entry.id, entry.package);
    format!("{}.json", digest(key.as_bytes()))
}

fn read(directory: &Path, name: &str, entry: &Entry) -> Option<(Mod, PathBuf)> {
    let item: Mod = serde_json::from_reader(fs::File::open(directory.join(name)).ok()?).ok()?;
    let path = deadlock::mod_folder(directory, &item).ok()?;
    (item.available()
        && item.origin.as_ref()?.matches(&trusted_origin(entry))
        && has_variant(&item, entry.package.as_deref())
        && path.join("pak_dir.vpk").is_file())
    .then_some((item, path))
}

pub(super) fn present(root: &Path, pack: &Pack, entry: &Entry) -> bool {
    thread_local! {
        static INDEX_PATHS: RefCell<VecDeque<(PathBuf, PathBuf)>> = const {RefCell::new(VecDeque::new())};
    }
    let name = receipt_name(entry);
    directories(root, pack).any(|dir| {
        let receipt = dir.join(&name);
        INDEX_PATHS.with_borrow_mut(|paths| {
            if let Some(index) = paths.iter().position(|(key, _)| key == &receipt) {
                if receipt.is_file() && paths[index].1.is_file() {
                    return true;
                }
                paths.remove(index);
            }
            let Some((_, folder)) = read(&dir, &name, entry) else {
                return false;
            };
            if paths.len() >= 256 {
                paths.pop_front();
            }
            paths.push_back((receipt, folder.join("pak_dir.vpk")));
            true
        })
    })
}

fn link_parts(index: &Path, target: &Path) -> Result<()> {
    for (source, suffix) in vpk::files(index)? {
        let dest = target.join(format!("pak{suffix}"));
        if fs::hard_link(&source, &dest).is_err() {
            fs::copy(source, dest)?;
        }
    }
    Ok(())
}

pub(super) fn load(root: &Path, pack: &Pack, entry: &Entry) -> Result<Option<(TempDir, Mod)>> {
    let name = receipt_name(entry);
    for directory in directories(root, pack) {
        let Some((mut item, source)) = read(&directory, &name, entry) else {
            continue;
        };
        let folder = tempfile::Builder::new().prefix("mod-").tempdir_in(root)?;
        if link_parts(&source.join("pak_dir.vpk"), folder.path()).is_err() {
            continue;
        }
        item.folder = folder
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        return Ok(Some((folder, item)));
    }
    Ok(None)
}

pub(super) fn store(root: &Path, pack: &Pack, entry: &Entry, source: &Mod) -> Result<()> {
    let name = receipt_name(entry);
    let mut paths = directories(root, pack);
    let first = paths.next().ok_or("Missing modpack ID.")?;
    let directory = std::iter::once(first.clone())
        .chain(paths)
        .find(|d| d.join(&name).is_file())
        .unwrap_or(first);
    fs::create_dir_all(&directory)?;
    let previous = read(&directory, &name, entry);
    let source_dir = deadlock::mod_folder(root, source)?;
    let source_index = source_dir.join("pak_dir.vpk");
    if let Some((saved, path)) = &previous
        && match (&saved.origin, &source.origin) {
            (Some(a), Some(b)) => a.package == b.package && a.installed_at == b.installed_at,
            (Some(a), None) => {
                a.package.as_deref() == Some(&source.filename)
                    && fs::metadata(&source_index)?.modified()?
                        == fs::metadata(path.join("pak_dir.vpk"))?.modified()?
            }
            _ => false,
        }
        && vpk::files(&path.join("pak_dir.vpk")).is_ok()
    {
        return Ok(());
    }
    let folder = tempfile::Builder::new()
        .prefix("mod-")
        .tempdir_in(&directory)?;
    link_parts(&source_index, folder.path())?;
    let mut item = source.clone();
    item.modpacks.clear();
    if item.origin.is_none() {
        let mut origin = trusted_origin(entry);
        origin.package = Some(item.filename.clone());
        item.origin = Some(origin);
    }
    item.folder = folder
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let mut receipt = NamedTempFile::new_in(&directory)?;
    serde_json::to_writer(receipt.as_file_mut(), &item)?;
    receipt.as_file_mut().sync_all()?;
    receipt.persist(directory.join(&name))?;
    let _ = folder.keep();
    if let Some((_, path)) = previous {
        let _ = fs::remove_dir_all(path);
    }
    Ok(())
}

pub(super) fn prune(root: &Path, pack: &Pack) {
    let keep: BTreeSet<_> = pack.mods.iter().map(receipt_name).collect();
    for directory in directories(root, pack) {
        let Ok(files) = fs::read_dir(&directory) else {
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.len() != 69
                || !name.ends_with(".json")
                || keep.contains(name)
                || !name.as_bytes()[..64].iter().all(u8::is_ascii_hexdigit)
            {
                continue;
            }
            let Ok(data) = fs::read(file.path()) else {
                continue;
            };
            let Ok(item) = serde_json::from_slice::<Mod>(&data) else {
                continue;
            };
            if let Ok(folder) = deadlock::mod_folder(&directory, &item)
                && fs::remove_file(file.path()).is_ok()
            {
                let _ = fs::remove_dir_all(folder);
            }
        }
    }
}
