//! Inspect a ZIP directory before fetching a skin variant. All ranges use the
//! same verified mirror and entity tag. The normal ZIP reader checks each member.
use super::{LIMIT, package_members};
use crate::{
    transfer::{Progress, RangeSource},
    vpk::{self, Result},
};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const TAIL: u64 = 128 << 10;

struct Segment {
    start: u64,
    length: u64,
    file: File,
}
struct Segments {
    size: u64,
    position: u64,
    files: Vec<Segment>,
}

impl Seek for Segments {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.position = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.size.checked_add_signed(n),
            SeekFrom::Current(n) => self.position.checked_add_signed(n),
        }
        .ok_or_else(|| io::Error::other("Invalid ZIP offset"))?;
        Ok(self.position)
    }
}
impl Read for Segments {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.position >= self.size || out.is_empty() {
            return Ok(0);
        }
        for part in &mut self.files {
            if let Some(offset) = self.position.checked_sub(part.start)
                && offset < part.length
            {
                part.file.seek(SeekFrom::Start(offset))?;
                let n = out.len().min((part.length - offset) as usize);
                let n = part.file.read(&mut out[..n])?;
                self.position += n as u64;
                return Ok(n);
            }
        }
        Err(io::Error::other("ZIP offset outside downloaded ranges"))
    }
}

pub(super) struct RemoteZip {
    source: RangeSource,
    tail: PathBuf,
    members: HashMap<String, (u64, u64)>,
}
impl RemoteZip {
    fn reader(&self) -> Result<Segments> {
        let length = TAIL.min(self.source.size);
        Ok(Segments {
            size: self.source.size,
            position: 0,
            files: vec![Segment {
                start: self.source.size - length,
                length,
                file: File::open(&self.tail)?,
            }],
        })
    }

    pub(super) fn open(
        url: &str,
        size: u64,
        dir: &Path,
        progress: &Progress,
    ) -> Result<Option<(Self, Vec<String>)>> {
        let source = RangeSource::open(progress, url, size, dir)?;
        let length = TAIL.min(size);
        let tail = progress
            .read_zip_directory(|| source.fetch(progress, &[(size - length, length)], dir))?
            .remove(0);
        let mut remote = Self {
            source,
            tail,
            members: HashMap::new(),
        };
        let zip = zip::ZipArchive::new(remote.reader()?)?;
        if zip.len() > 2048 {
            return Ok(None);
        }
        let meta = zip.metadata();
        let names = zip
            .file_names()
            .collect::<zip::result::ZipResult<Vec<_>>>()?;
        let (packages, shards) = package_members(names.iter().map(|s| s.as_ref()), true)?;
        if !shards.is_empty() {
            return Ok(None);
        }
        let mut starts = vec![zip.central_directory_start()];
        for i in 0..zip.len() {
            starts.push(meta.entry(i)?.header_start());
        }
        starts.sort_unstable();
        for name in &packages {
            let info = meta.entry(zip.index_for_name(name).ok_or("Unknown package")?)?;
            if info.encrypted()
                || info.size() > LIMIT
                || !matches!(
                    info.compression(),
                    zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
                )
            {
                return Ok(None);
            }
            let start = info.header_start();
            let next = *starts
                .get(starts.partition_point(|pos| *pos <= start))
                .ok_or("Invalid ZIP member")?;
            if next > size
                || next - start < info.compressed_size()
                || next - start - info.compressed_size() > (160 << 10)
            {
                return Ok(None);
            }
            remote.members.insert(name.clone(), (start, next - start));
        }
        // A single compressed VPK can occupy almost the whole ZIP. The ordinary
        // parallel download saves a round trip and handles these archives better.
        if !remote.members.values().any(|(_, n)| *n < size - size / 4) {
            return Ok(None);
        }
        Ok(Some((remote, packages)))
    }

    pub(super) fn unpack(&self, member: &str, path: &Path, progress: &Progress) -> Result<()> {
        let (start, length) = *self.members.get(member).ok_or("Unknown skin variant")?;
        let dir = tempfile::tempdir_in(path.parent().ok_or("Missing preview folder")?)?;
        let parts = if length >= 8 << 20 { 4 } else { 1 };
        let spans: Vec<_> = (0..parts)
            .map(|i| {
                (
                    start + length * i / parts,
                    length * (i + 1) / parts - length * i / parts,
                )
            })
            .collect();
        let files = self.source.fetch(progress, &spans, dir.path())?;
        let mut reader = self.reader()?;
        for ((start, length), file) in spans.into_iter().zip(files) {
            reader.files.push(Segment {
                start,
                length,
                file: File::open(file)?,
            });
        }
        let mut zip = zip::ZipArchive::new(reader)?;
        let mut data = zip.by_name(member)?;
        let expected = data.size();
        if expected > LIMIT {
            return Err("Preview file too large".into());
        }
        let staged = dir.path().join("pak_dir.vpk");
        let mut out = File::create_new(&staged)?;
        let mut left = expected;
        let mut buffer = [0; 64 << 10];
        loop {
            if progress.cancelled() {
                return Err(crate::transfer::CANCELLED.into());
            }
            let n = data.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            left = left.checked_sub(n as u64).ok_or("Wrong ZIP member size")?;
            out.write_all(&buffer[..n])?;
        }
        if left != 0 {
            return Err("Incomplete preview download".into());
        }
        drop(out);
        vpk::files(&staged)?;
        std::fs::rename(staged, path)?;
        Ok(())
    }
}
