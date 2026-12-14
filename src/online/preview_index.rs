// Check package directories using bounded HTTP ranges. Opening details must never fall back to an install download.
use super::{CRYGUP_URL, Listing, Site, crygup_release, download_target, package_members};
use crate::{
    transfer::{Progress, RangeSource},
    vpk::{self, Result},
};
use eframe::egui::{self, Ui};
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
    time::Duration,
};

struct IndexReader<'a> {
    source: RangeSource,
    progress: &'a Progress,
    dir: &'a Path,
    offset: u64,
    blocks: Vec<(u64, Vec<u8>)>,
    remaining: usize,
}

impl Seek for IndexReader<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.offset = match position {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.source.size.checked_add_signed(n),
            SeekFrom::Current(n) => self.offset.checked_add_signed(n),
        }
        .ok_or_else(|| io::Error::other("Invalid archive offset"))?;
        Ok(self.offset)
    }
}

impl Read for IndexReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.offset >= self.source.size || buffer.is_empty() {
            return Ok(0);
        }
        let block = self
            .blocks
            .iter()
            .position(|(start, data)| (*start..*start + data.len() as u64).contains(&self.offset));
        let index = match block {
            Some(i) => i,
            None => {
                let length = (self.source.size - self.offset)
                    .min(
                        (buffer.len() as u64)
                            .max(4096.min(self.source.size / 16))
                            .min(64 << 10),
                    )
                    .min(self.remaining as u64);
                if self.blocks.len() >= 20 || length == 0 {
                    return Err(io::Error::other("Preview index exceeds the preview budget"));
                }
                let dir = tempfile::tempdir_in(self.dir)?;
                let files = self
                    .source
                    .fetch(self.progress, &[(self.offset, length)], dir.path())
                    .map_err(io::Error::other)?;
                let bytes = fs::read(&files[0])?;
                self.remaining -= bytes.len();
                self.blocks.push((self.offset, bytes));
                self.blocks.len() - 1
            }
        };
        let (start, data) = &self.blocks[index];
        let n = (&data[(self.offset - start) as usize..]).read(buffer)?;
        self.offset += n as u64;
        Ok(n)
    }
}

#[derive(Clone, Default, Debug)]
pub(crate) struct Packages {
    pub(crate) sounds: Vec<String>,
    pub(crate) models: Vec<String>,
}

impl Packages {
    fn record(&mut self, name: String, resources: vpk::PreviewResources, game: Option<&Path>) {
        if resources.sounds {
            self.sounds.push(name.clone());
        }
        if crate::skin_preview::has_model(&resources, game) {
            self.models.push(name);
        }
    }
}

pub(crate) struct PreviewIndex {
    pub(crate) local: Option<PathBuf>,
    progress: Progress,
    pub(crate) game: Option<PathBuf>,
    packages: Packages,
    work: Option<JoinHandle<Result<Packages>>>,
    cache_key: egui::Id,
}

impl Drop for PreviewIndex {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

impl PreviewIndex {
    pub(crate) fn start(
        ctx: &egui::Context,
        row: &Listing,
        local: Option<PathBuf>,
        game: Option<&Path>,
    ) -> Self {
        let cache_key = egui::Id::new((
            "online preview index",
            game,
            row.origin.site,
            &row.origin.id,
            row.updated,
            &row.origin.package,
        ));
        let mut index = Self {
            local,
            game: game.map(Path::to_owned),
            progress: Progress::default(),
            packages: Packages::default(),
            work: None,
            cache_key,
        };
        if index.local.is_none()
            && let Some((at, packages)) =
                ctx.data_mut(|d| d.get_temp::<(std::time::Instant, Packages)>(cache_key))
            && at.elapsed() < Duration::from_secs(600)
        {
            index.packages = packages;
            return index;
        }
        let ctx = ctx.clone();
        let file = index.local.clone();
        let game = index.game.clone();
        let row = row.clone();
        let progress = index.progress.clone();
        index.work = Some(thread::spawn(move || {
            let result = if let Some(path) = file {
                std::fs::File::open(path)
                    .and_then(vpk::preview_resources)
                    .map(|resources| {
                        let mut packages = Packages::default();
                        packages.record("pak_dir.vpk".into(), resources, game.as_deref());
                        packages
                    })
                    .map_err(Into::into)
            } else {
                preview_packages(row, &progress, game.as_deref())
            };

            ctx.request_repaint();
            result
        }));
        index
    }

    pub(crate) fn packages(&mut self, ui: &Ui) -> &Packages {
        if self.work.as_ref().is_some_and(JoinHandle::is_finished) {
            if let Ok(Ok(packages)) = self.work.take().unwrap().join() {
                if self.local.is_none() {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(
                            self.cache_key,
                            (std::time::Instant::now(), packages.clone()),
                        )
                    });
                }
                self.packages = packages;
            }
        } else if self.work.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        &self.packages
    }
}

pub(crate) fn preview_packages(
    mut row: Listing,
    progress: &Progress,
    game: Option<&Path>,
) -> Result<Packages> {
    let (url, size, raw_name) = if row.origin.site == Site::Crygup {
        let id = &row.origin.id;
        let release = crygup_release(id)?;
        (
            format!("{CRYGUP_URL}{id}-{}.vpk", release.sha256),
            release.bytes,
            format!("crygup's {}.vpk", id.replace('_', " ")),
        )
    } else {
        let target = download_target(&mut row)?;
        (target.url, target.size, "download.vpk".into())
    };
    let size = size.ok_or("Unknown package size")?;
    let dir = tempfile::tempdir()?;
    let source = RangeSource::open(progress, &url, size, dir.path())?;
    let mut reader = IndexReader {
        source,
        progress,
        dir: dir.path(),
        offset: 0,
        blocks: Vec::new(),
        remaining: (256 << 10).min((size / 2) as usize),
    };
    let mut magic = [0; 4];
    reader.read_exact(&mut magic)?;
    reader.rewind()?;
    let mut found = Packages::default();
    if magic == 0x55aa1234u32.to_le_bytes() {
        found.record(
            raw_name,
            vpk::preview_resources(reader.take(2 << 20))?,
            game,
        );
        return Ok(found);
    }
    if !magic.starts_with(b"PK") {
        return Err("No readable package index".into());
    }
    let mut zip = zip::ZipArchive::new(reader)?;
    if zip.len() > 2048 {
        return Err("Archive index too large".into());
    }
    let names = zip
        .file_names()
        .collect::<zip::result::ZipResult<Vec<_>>>()?;
    let (packages, _) = package_members(names.iter().map(|s| s.as_ref()), true)?;
    let mut incomplete = false;
    for name in packages {
        if progress.cancelled() {
            return Err(crate::transfer::CANCELLED.into());
        }
        match zip
            .by_name(&name)
            .ok()
            .and_then(|member| vpk::preview_resources(member.take(2 << 20)).ok())
        {
            Some(resources) => found.record(name, resources, game),
            None => incomplete = true,
        }
    }
    if incomplete && found.sounds.is_empty() && found.models.is_empty() {
        return Err("Preview index unavailable".into());
    }
    Ok(found)
}
