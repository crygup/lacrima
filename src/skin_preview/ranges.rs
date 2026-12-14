//! Rebuild a viewer-only VPK from verified ranges of a known publisher archive.
//! tools/index_skin_preview.py produces the seek tables and low-resolution mip headers.
use crate::{
    transfer::{self, Progress},
    vpk::Result,
};
use flate2::read::{DeflateDecoder, GzDecoder};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

#[derive(Deserialize)]
struct Index {
    url: String,
    size: u64,
    header: String,
    ranges: Vec<Span>,
}
#[derive(Deserialize)]
struct Span {
    start: u64,
    length: u64,
    sha256: String,
    parts: Vec<Slice>,
}
#[derive(Deserialize)]
struct Slice {
    offset: usize,
    length: usize,
    bits: usize,
    skip: u64,
    bytes: u64,
    output: u64,
    patches: Vec<(u64, String)>,
    history: String,
}

fn unhex(hex: &str) -> Result<Vec<u8>> {
    if !hex.is_ascii() || !hex.len().is_multiple_of(2) {
        return Err("Invalid preview index".into());
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(Into::into))
        .collect()
}

// Empty DEFLATE blocks from the indexer's alignment(). A stored block first loads
// the 32 KiB history window. Both blocks preserve alignment for later stored blocks.
const ALIGN: [&[u8]; 8] = [
    &[],
    &[4, 224, 129, 0, 0, 0, 0, 0, 16, 252, 95, 67, 0, 1, 0],
    &[2, 0],
    &[4, 224, 129, 0, 0, 0, 0, 0, 16, 252, 95, 67, 0, 1, 4, 0],
    &[2, 8, 0],
    &[4, 224, 129, 0, 0, 0, 0, 0, 16, 252, 95, 3],
    &[2, 8, 32, 0],
    &[4, 224, 129, 0, 0, 0, 0, 0, 16, 252, 95, 67, 0],
];

impl Slice {
    fn write(&self, span: &[u8], out: &mut File) -> Result<()> {
        let data = span
            .get(
                self.offset
                    ..self
                        .offset
                        .checked_add(self.length)
                        .ok_or("Invalid range")?,
            )
            .ok_or("Invalid resource range")?;
        let mut prefix = ALIGN
            .get(self.bits)
            .ok_or("Invalid block alignment")?
            .to_vec();
        let mut window = vec![0u8; 32768];
        for pair in unhex(&self.history)?.chunks_exact(4) {
            let cell = u16::from_le_bytes([pair[0], pair[1]]) as usize;
            let source = u16::from_le_bytes([pair[2], pair[3]]) as usize;
            *window.get_mut(cell).ok_or("Invalid dictionary index")? =
                *data.get(source).ok_or("Invalid dictionary source")?;
        }
        let data = if self.bits != 0 {
            let (first, rest) = data.split_first().ok_or("Empty preview range")?;
            *prefix.last_mut().ok_or("Invalid block prefix")? |= first & (0xff << self.bits);
            rest
        } else {
            data
        };
        let seed = [0, 0, 128, 255, 127]
            .as_slice()
            .chain(window.as_slice())
            .chain(prefix.as_slice());
        let mut decoded = DeflateDecoder::new(seed.chain(data));
        let skip = 32768 + self.skip;
        if io::copy(&mut (&mut decoded).take(skip), &mut io::sink())? != skip {
            return Err("Incomplete preview checkpoint".into());
        }
        out.seek(SeekFrom::Start(self.output))?;
        if io::copy(&mut decoded.take(self.bytes), out)? != self.bytes {
            return Err("Incomplete preview resource".into());
        }
        for (at, patch) in &self.patches {
            let value = unhex(patch)?;
            if at + value.len() as u64 > self.bytes {
                return Err("Invalid texture header".into());
            }
            out.seek(SeekFrom::Start(self.output + at))?;
            out.write_all(&value)?;
        }
        Ok(())
    }
}

pub(crate) fn fetch(url: &str, size: u64, dir: &Path, progress: &Progress) -> Result<bool> {
    let packed: &[u8] = match url {
        "https://gamebanana.com/dl/1914299" => include_bytes!("../../assets/preview-gigi.gz"),
        "https://gamebanana.com/dl/1887736" => include_bytes!("../../assets/preview-roxy.gz"),
        _ => return Ok(false),
    };
    let index: Index = serde_json::from_reader(GzDecoder::new(packed))?;
    if size != index.size || url != index.url {
        return Ok(false);
    }
    let temp = tempfile::tempdir_in(dir)?;
    // Keep the four connections busy when one model spans several megabytes.
    // Request larger pieces first and reassemble them in archive order.
    let mut spans = Vec::new();
    for range in &index.ranges {
        let pieces = range.length.div_ceil(1 << 20);
        for i in 0..pieces {
            let start = range.length * i / pieces;
            let end = range.length * (i + 1) / pieces;
            spans.push((range.start + start, end - start));
        }
    }
    spans.sort_unstable_by_key(|&(_, len)| std::cmp::Reverse(len));
    let origin = transfer::RangeSource::open(progress, url, size, temp.path())?;
    let files = origin.fetch(progress, &spans, temp.path())?;
    let mut chunks: Vec<_> = spans.into_iter().zip(files).collect();
    chunks.sort_unstable_by_key(|((start, _), _)| *start);
    let mut chunks = chunks.into_iter().peekable();
    let path = temp.path().join("preview.vpk");
    let mut out = File::create_new(&path)?;
    out.write_all(&unhex(&index.header)?)?;
    for range in &index.ranges {
        let mut data = Vec::with_capacity(range.length as usize);
        while let Some(((_, len), path)) =
            chunks.next_if(|((start, _), _)| *start < range.start + range.length)
        {
            File::open(path)?.take(len).read_to_end(&mut data)?;
        }
        if range.length != data.len() as u64
            || format!("{:x}", Sha256::digest(&data)) != range.sha256
        {
            return Err("The publisher archive changed".into());
        }
        for slice in &range.parts {
            if progress.cancelled() {
                return Err(transfer::CANCELLED.into());
            }
            slice.write(&data, &mut out)?;
        }
    }
    drop(out);
    fs::rename(path, dir.join("download"))?;
    Ok(true)
}
