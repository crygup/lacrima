use super::{Package, Pose};
use crate::vpk::Result;
use glam::{Quat, Vec3};
use heatel::{Resource, kv3::Value, model::Bone};

fn field<'a>(v: &'a Value, key: &str) -> Result<&'a Value> {
    v.get(key)
        .ok_or_else(|| format!("Missing animation field {key}.").into())
}
fn array<'a>(v: &'a Value, key: &str) -> Result<&'a [Value]> {
    field(v, key)?
        .as_array()
        .ok_or_else(|| format!("Invalid animation array {key}.").into())
}
fn number(v: &Value) -> Result<f32> {
    v.as_f64()
        .map(|x| x as f32)
        .filter(|x| x.is_finite())
        .ok_or_else(|| "Invalid animation number.".into())
}
fn vector<const N: usize>(v: &Value) -> Result<[f32; N]> {
    let a = v
        .as_array()
        .filter(|a| a.len() == N)
        .ok_or("Invalid animation transform.")?;
    let mut out = [0.; N];
    for (o, i) in out.iter_mut().zip(a) {
        *o = number(i)?;
    }
    Ok(out)
}
fn quat(q: [f32; 4]) -> Result<Quat> {
    let q = Quat::from_array(q);
    if !(0.9..1.1).contains(&q.length_squared()) {
        return Err("Invalid bone rotation.".into());
    }
    Ok(q.normalize())
}
struct Track {
    start: Pose,
    translation_range: Vec3,
    scale_range: f32,
    rotation: Option<usize>,
    translation: Option<usize>,
    scale: Option<usize>,
    rest: Pose,
}
pub(super) struct External {
    pub duration: f32,
    frames: Vec<usize>,
    data: Vec<u8>,
    tracks: Vec<Track>,
    additive: bool,
}
impl External {
    pub(super) fn read(
        pkg: &Package,
        resource: &Resource,
        from_mod: bool,
    ) -> Result<(Vec<Bone>, Self)> {
        let d = resource.data().ok_or("Missing animation data.")??;
        let name = field(&d, "m_skeleton")?
            .as_str()
            .ok_or("Missing animation skeleton.")?;
        let path = format!("{}_c", name.to_ascii_lowercase());
        let bytes = if from_mod {
            pkg.read(&path)?
        } else {
            pkg.read_from(&path, false)?
        };
        let skel = Resource::parse(&bytes)?
            .data()
            .ok_or("Missing skeleton data.")??;
        let names = array(&skel, "m_boneIDs")?;
        let parents = array(&skel, "m_parentIndices")?;
        let reference = array(&skel, "m_parentSpaceReferencePose")?;
        let settings = array(&d, "m_trackCompressionSettings")?;
        let offsets = array(&d, "m_compressedPoseOffsets")?;
        let count = field(&d, "m_nNumFrames")?
            .as_u64()
            .ok_or("Invalid frame count.")?;
        if names.is_empty()
            || names.len() > 4096
            || [settings.len(), parents.len(), reference.len()]
                .iter()
                .any(|&n| n != names.len())
            || offsets.len() as u64 != count
            || !(2..=100_000).contains(&count)
        {
            return Err("Invalid animation track or frame count.".into());
        }
        let duration = number(field(&d, "m_flDuration")?)?;
        if duration <= 0. || duration > 86400. {
            return Err("Invalid animation duration.".into());
        }
        let additive = d
            .get("m_bIsAdditive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut bones = Vec::with_capacity(names.len());
        let mut tracks = Vec::with_capacity(names.len());
        let mut stride = 0usize;
        for (i, config) in settings.iter().enumerate() {
            let [x, y, z, s, qx, qy, qz, qw] = vector(&reference[i])?;
            let rest = Pose {
                pos: Vec3::new(x, y, z),
                scale: s,
                rot: quat([qx, qy, qz, qw])?,
            };
            let parent = parents[i].as_i64().ok_or("Invalid animation parent.")?;
            let parent = match parent {
                -1 => None,
                p if p >= 0 && (p as usize) < i => Some(p as usize),
                _ => return Err("Invalid animation bone hierarchy.".into()),
            };
            let bind = rest.from_source(parent.is_none());
            bones.push(Bone {
                name: names[i].as_str().ok_or("Invalid bone name.")?.to_owned(),
                parent,
                translation: bind.pos.to_array(),
                rotation: bind.rot.to_array(),
                scale: s,
            });
            let range = |key| -> Result<(f32, f32)> {
                let r = field(config, key)?;
                Ok((
                    number(field(r, "m_flRangeStart")?)?,
                    number(field(r, "m_flRangeLength")?)?,
                ))
            };
            let (x, dx) = range("m_translationRangeX")?;
            let (y, dy) = range("m_translationRangeY")?;
            let (z, dz) = range("m_translationRangeZ")?;
            let (scale, ds) = range("m_scaleRange")?;
            let start = Pose {
                pos: Vec3::new(x, y, z),
                scale,
                rot: quat(vector(field(config, "m_constantRotation")?)?)?,
            };
            let mut slot = |key, n| -> Result<Option<usize>> {
                if field(config, key)?
                    .as_bool()
                    .ok_or("Invalid animation storage flag.")?
                {
                    Ok(None)
                } else {
                    let begin = stride;
                    stride += n;
                    Ok(Some(begin))
                }
            };
            tracks.push(Track {
                start,
                translation_range: Vec3::new(dx, dy, dz),
                scale_range: ds,
                rotation: slot("m_bIsRotationStatic", 3)?,
                translation: slot("m_bIsTranslationStatic", 3)?,
                scale: slot("m_bIsScaleStatic", 1)?,
                rest,
            });
        }
        let data = field(&d, "m_compressedPoseData")?
            .as_blob()
            .ok_or("Invalid compressed animation.")?;
        let frames = offsets
            .iter()
            .map(|v| {
                v.as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .filter(|&o| {
                        o.checked_add(stride)
                            .is_some_and(|end| end <= data.len() / 2)
                    })
                    .ok_or("Invalid animation frame offset.")
            })
            .collect::<std::result::Result<_, _>>()?;
        Ok((
            bones,
            Self {
                tracks,
                data: data.to_vec(),
                frames,
                duration,
                additive,
            },
        ))
    }
    fn frame(&self, track: &Track, frame: usize) -> Pose {
        let read = |i: usize| {
            let at = 2 * (self.frames[frame] + i);
            u16::from_le_bytes([self.data[at], self.data[at + 1]])
        };
        let mut p = track.start;
        if let Some(o) = track.rotation {
            // The top two flags identify the omitted (largest) quaternion component.
            let words = [read(o), read(o + 1), read(o + 2)];
            let missing = (((words[0] >> 15) * 2 + (words[1] >> 15)) as usize).min(3);
            let small =
                words.map(|v| ((v & 0x7fff) as f32 / 32767. - 0.5) * std::f32::consts::SQRT_2);
            let large = (1. - Vec3::from_array(small).length_squared())
                .max(0.)
                .sqrt();
            let mut q = [0.; 4];
            let mut j = 0;
            for (i, v) in q.iter_mut().enumerate() {
                if i == missing {
                    *v = large
                } else {
                    *v = small[j];
                    j += 1;
                }
            }
            p.rot = Quat::from_array(q).normalize();
        }
        if let Some(o) = track.translation {
            p.pos += track.translation_range
                * Vec3::from_array([0, 1, 2].map(|i| read(o + i) as f32 / 65535.));
        }
        if let Some(o) = track.scale {
            p.scale += track.scale_range * (read(o) as f32 / 65535.);
        }
        if self.additive {
            p = Pose {
                pos: track.rest.pos + p.pos,
                rot: track.rest.rot * p.rot,
                scale: track.rest.scale + p.scale,
            };
        }
        p
    }
    pub(super) fn pose(&self, bone: usize, time: f32, root: bool) -> Pose {
        let f = (time / self.duration).clamp(0., 1.) * (self.frames.len() - 1) as f32;
        let a = f as usize;
        let b = (a + 1).min(self.frames.len() - 1);
        self.frame(&self.tracks[bone], a)
            .blend(self.frame(&self.tracks[bone], b), f.fract())
            .from_source(root)
    }
}
