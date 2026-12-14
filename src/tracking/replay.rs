use super::wire::{self, Game};
use prost::Message;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const MAX_FRAME: usize = 8 * 1024 * 1024;
const DEM_PACKET: u32 = 7;
const COMPRESSED: u32 = 64;
const POST_MATCH_DETAILS: u32 = 316;

#[derive(Message)]
struct DemoPacket {
    #[prost(bytes, tag = "3")]
    data: Vec<u8>,
}

#[derive(Message)]
struct PostMatch {
    #[prost(bytes, tag = "1")]
    details: Vec<u8>,
}

fn varint(mut byte: impl FnMut() -> Option<u8>) -> Option<u32> {
    let mut value = 0;
    for shift in (0..=28).step_by(7) {
        let b = byte()?;
        if shift == 28 && b > 15 {
            return None;
        }
        value |= u32::from(b & 127) << shift;
        if b < 128 {
            return Some(value);
        }
    }
    None
}

struct Bits<'a> {
    bytes: &'a [u8],
    cursor: usize,
}

impl Bits<'_> {
    fn read(&mut self, count: usize) -> Option<u32> {
        let end = self.cursor + count;
        let bytes = self.bytes.get(self.cursor / 8..end.div_ceil(8))?;
        let mut word = 0u64;
        for (i, b) in bytes.iter().enumerate() {
            word |= u64::from(*b) << (8 * i);
        }
        let value = (word >> (self.cursor % 8)) as u32 & ((1 << count) - 1);
        self.cursor = end;
        Some(value)
    }
}

fn match_in_packet(bytes: &[u8], expected: u64) -> Option<Game> {
    let packet = DemoPacket::decode(bytes).ok()?;
    let mut bits = Bits {
        bytes: &packet.data,
        cursor: 0,
    };
    while bits.cursor + 14 <= bits.bytes.len() * 8 {
        let prefix = bits.read(6)?;
        let extra = [0, 4, 8, 28][(prefix >> 4) as usize];
        let kind = (prefix & 15) | (bits.read(extra)? << 4);
        let size = varint(|| Some(bits.read(8)? as u8))? as usize;
        if size > (bits.bytes.len() * 8 - bits.cursor) / 8 {
            return None;
        }
        if kind == POST_MATCH_DETAILS {
            let mut payload = Vec::with_capacity(size);
            for _ in 0..size {
                payload.push(bits.read(8)? as u8);
            }
            let post = PostMatch::decode(&payload[..]).ok()?;
            if let Some(game) = wire::decode_details(&post.details, expected) {
                return Some(game);
            }
        } else {
            bits.cursor += size * 8;
        }
    }
    None
}

pub(super) fn scoreboard(path: &Path, expected: u64) -> Option<Game> {
    let file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if !(20..=2 * 1024 * 1024 * 1024).contains(&len) {
        return None;
    }
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut header = [0u8; 16];
    reader.read_exact(&mut header).ok()?;
    let footer = u64::from(u32::from_le_bytes(header[8..12].try_into().ok()?));
    if !header.starts_with(b"PBDEMS2\0") || !(16..len).contains(&footer) {
        return None;
    }
    // Only keep packet locations. Post-match data is normally in the last packets.
    let mut packets = Vec::new();
    let mut at = 16u64;
    while at < footer {
        let mut next = || {
            let mut b = [0];
            reader.read_exact(&mut b).ok()?;
            at += 1;
            Some(b[0])
        };
        let cmd = varint(&mut next)?;
        let _tick = varint(&mut next)?;
        let size = varint(&mut next)? as usize;
        if at + size as u64 > footer {
            return None;
        }
        if cmd & !COMPRESSED == DEM_PACKET && size > 0 && size <= MAX_FRAME {
            if packets.len() >= 1_000_000 {
                return None;
            }
            packets.push((at, size as u32, cmd & COMPRESSED != 0));
        }
        reader.seek_relative(size as i64).ok()?;
        at += size as u64;
    }
    let mut frame = Vec::new();
    let mut unpacked = Vec::new();
    let mut decoder = snap::raw::Decoder::new();
    for (offset, size, compressed) in packets.into_iter().rev() {
        reader.seek(SeekFrom::Start(offset)).ok()?;
        frame.resize(size as usize, 0);
        reader.read_exact(&mut frame).ok()?;
        let bytes = if compressed {
            let length = snap::raw::decompress_len(&frame).ok()?;
            if length > MAX_FRAME {
                continue;
            }
            unpacked.resize(length, 0);
            decoder.decompress(&frame, &mut unpacked).ok()?;
            &unpacked[..]
        } else {
            &frame[..]
        };
        if let Some(game) = match_in_packet(bytes, expected) {
            return Some(game);
        }
    }
    None
}
