use super::{Edit, Source};
use crate::vpk::{Archive, Result};
use heatel::{Budget, Resource, kv3::Value};
use std::{fs::File, io::Cursor};
use symphonia::core::{
    formats::{TrackType, probe::Hint},
    io::{MediaSource, MediaSourceStream},
};

const LIMIT: usize = 128 << 20;

struct Audio {
    samples: Vec<i16>,
    rate: u32,
    channels: usize,
}

fn decode(input: Box<dyn MediaSource>) -> Result<Audio> {
    let mut reader = symphonia::default::get_probe().probe(
        &Hint::new(),
        MediaSourceStream::new(input, Default::default()),
        Default::default(),
        Default::default(),
    )?;
    let track = reader
        .default_track(TrackType::Audio)
        .ok_or("No audio track found.")?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or("Unsupported audio format.")?;
    let mut decoder =
        symphonia::default::get_codecs().make_audio_decoder(params, &Default::default())?;
    let id = track.id;
    let mut audio = Audio {
        samples: Vec::new(),
        rate: 0,
        channels: 0,
    };
    while let Some(packet) = reader.next_packet()? {
        if packet.track_id != id {
            continue;
        }
        let b = decoder.decode(&packet)?;
        let (rate, channels) = (b.spec().rate(), b.spec().channels().count());
        if !(1..=2).contains(&channels) || !(8000..=192000).contains(&rate) {
            return Err("Choose mono or stereo audio between 8 and 192 kHz.".into());
        }
        if audio.channels == 0 {
            (audio.rate, audio.channels) = (rate, channels);
        }
        if (audio.rate, audio.channels) != (rate, channels) {
            return Err("Audio format changes within this clip.".into());
        }
        let offset = audio.samples.len();
        let end = offset + b.samples_interleaved();
        if end > LIMIT / 2 {
            return Err("Audio exceeds 128 MB when decoded. Choose a shorter clip.".into());
        }
        audio.samples.resize(end, 0);
        b.copy_to_slice_interleaved(&mut audio.samples[offset..]);
    }
    if audio.samples.is_empty() {
        return Err("The sound is empty.".into());
    }
    Ok(audio)
}

fn game_audio(bytes: Vec<u8>) -> Result<Audio> {
    let sound = heatel::Sound::parse(&bytes, &mut Budget::new(LIMIT))?;
    let samples = sound.samples();
    let file = sound.file().into_owned();
    drop(bytes);
    let mut audio = decode(Box::new(Cursor::new(file)))?;
    // Compressed streams can include padding after the declared last sample.
    if samples > 0 && samples < (audio.samples.len() / audio.channels) as u64 {
        audio.samples.truncate(samples as usize * audio.channels);
    }
    Ok(audio)
}

struct Timing {
    rate: u32,
    channels: usize,
    frames: usize,
    start: i32,
    end: i32,
}

impl Timing {
    fn new(target: &Resource<'_>) -> Result<Self> {
        let key = target
            .kv3_in(b"CTRL", &mut Budget::new(LIMIT))
            .ok_or("Missing sound controls.")??;
        let sound = key
            .root
            .get("m_vSound")
            .ok_or("This is not an audio clip.")?;
        let n = |k: &str| {
            sound
                .get(k)
                .and_then(Value::as_i64)
                .ok_or("Invalid game sound.")
        };
        let t = Self {
            rate: u32::try_from(n("m_nRate")?)?,
            channels: usize::try_from(n("m_nChannels")?)?,
            frames: usize::try_from(n("m_nSampleCount")?)?,
            start: i32::try_from(n("m_nLoopStart")?)?,
            end: i32::try_from(n("m_nLoopEnd")?)?,
        };
        if target.trailing().is_empty()
            || key.root.get("_class").and_then(Value::as_str) != Some("CVoiceContainerDefault")
        {
            return Err("This sound links to other clips. Edit an individual clip.".into());
        }
        if !(8000..=96000).contains(&t.rate)
            || !(1..=2).contains(&t.channels)
            || t.frames == 0
            || t.frames > LIMIT / 2 / t.channels
        {
            return Err("Unsupported game sound format.".into());
        }
        Ok(t)
    }

    fn header(&self, out: &mut Vec<u8>) -> usize {
        let bytes = self.frames * self.channels * 2;
        let meta = control(self, bytes as u32);
        let header_len = (out.len() + meta.len()) as u32;
        out.reserve(meta.len() + bytes);
        out[..4].copy_from_slice(&header_len.to_le_bytes());
        out[48..52].copy_from_slice(&(meta.len() as u32).to_le_bytes());
        out.extend(meta);
        bytes
    }

    fn mix(&mut self, audio: &Audio, edit: &Edit, out: &mut Vec<u8>) -> Result<()> {
        let step = audio.rate as f64 / self.rate as f64 * 2f64.powf(edit.pitch as f64 / 12.);
        let input = audio.samples.len() / audio.channels;
        self.frames = (input as f64 / step).round().max(1.) as usize;
        if self.frames > LIMIT / 2 / self.channels {
            return Err(
                "Edited audio exceeds 128 MB. Raise the pitch or choose a shorter clip.".into(),
            );
        }
        let last = self.frames as i32 - 1;
        if self.start >= 0 {
            if edit.source == Source::Original {
                self.start = ((self.start as f64 / step).round() as i32).min(last);
                if self.end > 0 {
                    self.end = (((self.end as f64 + 1.) / step).round() as i32 - 1)
                        .clamp(self.start, last);
                }
            } else {
                self.start = 0;
                if self.end > 0 {
                    self.end = last;
                }
            }
        }
        self.header(out);
        let gain = edit.volume as f64 / 100.;
        let sample = |frame: usize, c: usize| {
            let i = frame.min(input - 1) * audio.channels;
            if self.channels == 1 && audio.channels == 2 {
                (audio.samples[i] as f64 + audio.samples[i + 1] as f64) * 0.5
            } else {
                audio.samples[i + c.min(audio.channels - 1)] as f64
            }
        };
        for frame in 0..self.frames {
            let pos = frame as f64 * step;
            for c in 0..self.channels {
                let a = sample(pos as usize, c);
                let b = sample(pos as usize + 1, c);
                let v = (a + (b - a) * pos.fract()) * gain;
                out.extend_from_slice(&(v.round() as i16).to_le_bytes());
            }
        }
        Ok(())
    }
}

fn words(buf: &mut Vec<u8>, values: &[u32]) {
    for v in values {
        buf.extend(v.to_le_bytes());
    }
}

// CVoiceContainerDefault, in the v5 binary KV3 layout used by Deadlock.
// PCM needs no seek table. Do not reuse a different clip's phonemes or envelope.
fn control(t: &Timing, size: u32) -> Vec<u8> {
    let names=b"_class\0CVoiceContainerDefault\0m_vSound\0m_Sentences\0m_nRate\0m_nFormat\0PCM16\0m_nChannels\0m_nLoopStart\0m_nSampleCount\0m_flDuration\0m_nStreamingSize\0m_nLoopEnd\0m_pEnvelopeAnalyzer\0";
    let mut strings = names.to_vec();
    strings.resize(strings.len().next_multiple_of(4), 0);
    words(&mut strings, &[14]);

    let mut values = Vec::new();
    words(&mut values, &[3, 9]); // Object sizes.
    let fields = [
        0,
        1,
        2,
        3,
        0,
        4,
        t.rate,
        5,
        6,
        7,
        t.channels as u32,
        8,
        t.start as u32,
        9,
        t.frames as u32,
        10,
        11,
        size,
        12,
        t.end as u32,
        13,
    ];
    words(&mut values, &fields);
    values.resize(values.len().next_multiple_of(8), 0);
    values.extend((t.frames as f64 / t.rate as f64).to_le_bytes());
    let types = [9, 6, 9, 8, 11, 6, 12, 11, 12, 5, 12, 11, 1];
    values.extend(types);
    words(&mut values, &[0xffeedd00]);

    let (a, b) = (strings.len() as u32, values.len() as u32);
    let mut ctrl = vec![5, b'3', b'V', b'K'];
    // Generic KV3 format ID, no compression, lane counts and buffer sizes.
    ctrl.extend([
        0x7c, 0x16, 0x12, 0x74, 0xe9, 0x06, 0x98, 0x46, 0xaf, 0xf2, 0xe6, 0x3e, 0xb5, 0x90, 0x37,
        0xe7,
    ]);
    words(
        &mut ctrl,
        &[
            0,
            0,
            names.len() as u32,
            1,
            0,
            types.len() as u32,
            2 | (1 << 16),
            a + b,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    words(
        &mut ctrl,
        &[
            a,
            0,
            b,
            0,
            0,
            0,
            fields.len() as u32,
            1,
            types.len() as u32,
            2,
            1,
            2,
        ],
    );
    ctrl.extend(strings);
    ctrl.extend(values);
    ctrl
}

pub(super) fn render(archive: &Archive, path: &str, edit: &Edit) -> Result<Vec<u8>> {
    if edit.volume > 200 || !(-12..=12).contains(&edit.pitch) {
        return Err("Invalid audio settings.".into());
    }
    let read = |path: &str| -> Result<Vec<u8>> {
        archive.read(
            archive
                .entries
                .get(path)
                .ok_or("Game sound no longer exists.")?,
            LIMIT,
        )
    };
    let original = read(path)?;
    let resource = Resource::parse(&original)?;
    let mut t = Timing::new(&resource)?;
    // Preserve the original edit info and all block offsets except the new CTRL size.
    let [_, data, ctrl] = resource.blocks() else {
        return Err("Unsupported game sound layout.".into());
    };
    if resource.version() != 5
        || data.kind != *b"DATA"
        || data.size != 0
        || ctrl.kind != *b"CTRL"
        || ctrl.offset < 52
        || &original[40..44] != b"CTRL"
        || ctrl.offset + ctrl.size != resource.file_size()
    {
        return Err("Unsupported game sound layout.".into());
    }
    let mut out = original[..ctrl.offset as usize].to_vec();
    if !edit.enabled || edit.volume == 0 {
        drop(original);
        let bytes = t.header(&mut out);
        out.resize(out.len() + bytes, 0);
        return Ok(out);
    }
    let audio = match &edit.source {
        Source::Original => game_audio(original)?,
        Source::Game(path) => {
            drop(original);
            game_audio(read(path)?)?
        }
        Source::File(path) => {
            drop(original);
            let file =
                File::open(path).map_err(|e| format!("Cannot open {}. {e}", path.display()))?;
            let metadata = file.metadata()?;
            if !metadata.is_file() || metadata.len() > LIMIT as u64 {
                return Err("Choose an audio file under 128 MB.".into());
            }
            decode(Box::new(file))?
        }
    };
    t.mix(&audio, edit, &mut out)?;
    Ok(out)
}

pub(super) fn preview(archive: &Archive, path: &str, edit: &Edit) -> Result<(Vec<u8>, f32)> {
    let sound = render(archive, path, edit)?;
    let compiled = heatel::Sound::parse(&sound, &mut Budget::default())?;
    Ok((compiled.file().into_owned(), compiled.duration()))
}

// WinMM expects a WAV file in memory. Decode compressed game audio before handing it to Windows.
pub(super) fn mod_clip(archive: &Archive, key: &str, volume: u8) -> Result<(Vec<u8>, f32)> {
    let entry = archive.entries.get(key).ok_or("This clip is missing.")?;
    let audio = game_audio(archive.read(entry, LIMIT)?)?;
    preview_wave(&audio, volume)
}

fn preview_wave(audio: &Audio, volume: u8) -> Result<(Vec<u8>, f32)> {
    let length = u32::try_from(audio.samples.len() * 2)?;
    let channels = u16::try_from(audio.channels)?;
    let block = channels * 2;
    let mut wav = Vec::with_capacity(44 + length as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + length).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(channels.to_le_bytes());
    wav.extend(audio.rate.to_le_bytes());
    wav.extend((audio.rate * u32::from(block)).to_le_bytes());
    wav.extend(block.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(length.to_le_bytes());
    let gain = i32::from(volume.min(100));
    wav.extend(audio.samples.iter().flat_map(|&sample| {
        ((i32::from(sample) * gain / 100) as i16).to_le_bytes()
    }));
    let seconds = audio.samples.len() as f32 / audio.channels as f32 / audio.rate as f32;
    Ok((wav, seconds))
}
