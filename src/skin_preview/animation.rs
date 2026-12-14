mod nm;

use super::assets::Package;
use crate::vpk::Result;
use glam::{Affine3A, Quat, Vec3};
use heatel::{
    Model, Resource,
    anim::{self, Keys},
    model::Bone,
};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone)]
pub struct Choice {
    pub name: String,
    pub path: String,
    pub from_mod: bool,
    pub(super) overrides_idle: bool,
    rank: u8,
}
impl Choice {
    pub(super) fn idle(
        name: &str,
        path: &str,
        from_mod: bool,
        idle_activity: bool,
    ) -> Option<Self> {
        let lower = name.rsplit('/').next()?.to_ascii_lowercase();
        let rank = match lower.as_str() {
            "out_of_combat_stand_idle" | "outofcombat_stand_idle" | "custom_idle" => 0,
            _ if idle_activity => 0,
            "primary_stand_idle" | "primary_idle" => 1,
            "out_of_combat_idle" | "stand_idle" | "idle" | "idle_loop" | "idle01" | "idle_01" => 2,
            "hideout_stand_idle" => 3,
            "weapon_stand_idle" | "weapon_idle" => 4,
            _ => return None,
        };
        Some(Self {
            name: name.into(),
            path: path.into(),
            from_mod,
            overrides_idle: from_mod,
            rank,
        })
    }
    pub fn priority(&self) -> (bool, bool, bool, u8, &str, bool) {
        // Use a mod's standing idle first. Current heroes use the external animation
        // graph. Older models can carry an embedded copy of the same idle.
        (
            self.rank >= 3,
            !self.overrides_idle,
            self.path.ends_with(".vmdl_c"),
            self.rank,
            &self.name,
            !self.from_mod,
        )
    }
}

#[derive(Clone, Copy)]
struct Pose {
    pos: Vec3,
    rot: Quat,
    scale: f32,
}
impl Pose {
    fn from_bone(b: &Bone) -> Self {
        Self {
            pos: b.translation.into(),
            rot: Quat::from_array(b.rotation),
            scale: b.scale,
        }
    }
    fn matrix(self) -> Affine3A {
        Affine3A::from_scale_rotation_translation(Vec3::splat(self.scale), self.rot, self.pos)
    }
    fn blend(self, other: Self, t: f32) -> Self {
        Self {
            pos: self.pos.lerp(other.pos, t),
            rot: self.rot.slerp(other.rot, t),
            scale: self.scale + (other.scale - self.scale) * t,
        }
    }
    fn from_source(self, root: bool) -> Self {
        let mut p = Self {
            pos: self.pos * 0.0254,
            ..self
        };
        if root {
            let basis = Quat::from_xyzw(-0.5, -0.5, -0.5, 0.5);
            p.pos = basis * p.pos;
            p.rot = basis * p.rot;
        }
        p
    }
}

enum Data {
    Embedded(anim::Clip),
    External(nm::External),
}

pub struct Motion {
    data: Data,
    source: Arc<Vec<Bone>>,
    inverse_bind: Vec<Affine3A>,
    // Skin matrices for unmatched clothing and accessories follow the nearest matched parent.
    mapping: Vec<Option<usize>>,
    pub duration: f32,
}

fn interval<const N: usize>(keys: &Keys<N>, time: f32) -> Option<([f32; N], [f32; N], f32)> {
    if keys.times.is_empty() {
        return None;
    }
    let b = keys
        .times
        .partition_point(|&t| t <= time)
        .min(keys.times.len() - 1);
    let a = b.saturating_sub(1);
    let span = keys.times[b] - keys.times[a];
    let t = if span > 0. {
        (time - keys.times[a]) / span
    } else {
        0.
    };
    Some((keys.values[a], keys.values[b], t.clamp(0., 1.)))
}
impl Motion {
    pub fn load(
        pkg: &Package,
        model: &str,
        target: Arc<Vec<Bone>>,
        choice: &Choice,
    ) -> Result<Self> {
        let bytes = pkg.read_from(&choice.path, choice.from_mod)?;
        let r = Resource::parse(&bytes)?;
        let (source, data, duration) = if choice.path.ends_with(".vnmclip_c") {
            let (bones, clip) = nm::External::read(pkg, &r, choice.from_mod)?;
            let duration = clip.duration;
            (Arc::new(bones), Data::External(clip), duration)
        } else {
            let clip = anim::read_clips(&r, &[&choice.name])?
                .into_iter()
                .next()
                .ok_or("This embedded animation has no full pose.")?;
            let bones = if choice.path == model && choice.from_mod == pkg.has_mod(model) {
                target.clone()
            } else {
                Arc::new(Model::read(&r)?.bones)
            };
            if bones.len() != clip.tracks.len() {
                return Err("The animation skeleton does not match its tracks.".into());
            }
            let duration = clip.duration();
            (bones, Data::Embedded(clip), duration)
        };
        if !duration.is_finite() || duration <= 0. || source.is_empty() || source.len() > 4096 {
            return Err("This animation has no playable duration or skeleton.".into());
        }
        let mut bind: Vec<Affine3A> = Vec::with_capacity(source.len());
        let mut names = HashMap::new();
        for (i, b) in source.iter().enumerate() {
            if b.parent.is_some_and(|parent| parent >= i) {
                return Err("The animation skeleton has an invalid bone hierarchy.".into());
            }
            let local = Pose::from_bone(b).matrix();
            let world = b.parent.map_or(local, |p| bind[p] * local);
            if !world.is_finite() || world.matrix3.determinant().abs() < 1e-12 {
                return Err("The animation skeleton has an invalid bind pose.".into());
            }
            bind.push(world);
            names.insert(b.name.to_ascii_lowercase(), i);
        }
        if target
            .iter()
            .enumerate()
            .any(|(i, b)| b.parent.is_some_and(|parent| parent >= i))
        {
            return Err("The skin has an invalid bone hierarchy.".into());
        }
        let mapping: Vec<_> = target
            .iter()
            .map(|b| names.get(&b.name.to_ascii_lowercase()).copied())
            .collect();
        if !mapping.iter().any(Option::is_some) {
            return Err("This animation belongs to another skeleton.".into());
        }
        Ok(Self {
            data,
            source,
            inverse_bind: bind.into_iter().map(|v| v.inverse()).collect(),
            mapping,
            duration,
        })
    }
    pub fn sample(&self, time: f32, target: &[Bone]) -> Vec<Affine3A> {
        let mut world: Vec<Affine3A> = Vec::with_capacity(self.source.len());
        for (i, b) in self.source.iter().enumerate() {
            let rest = Pose::from_bone(b);
            let pose = match &self.data {
                Data::External(c) => c.pose(i, time, b.parent.is_none()),
                Data::Embedded(c) => {
                    let t = &c.tracks[i];
                    let pos = interval(&t.translation, time)
                        .map_or(rest.pos, |(a, b, t)| Vec3::from_array(a).lerp(b.into(), t));
                    let rot = interval(&t.rotation, time).map_or(rest.rot, |(a, b, t)| {
                        Quat::from_array(a).slerp(Quat::from_array(b), t)
                    });
                    let scale = interval(&t.scale, time)
                        .map_or(rest.scale, |(a, b, t)| a[0] + (b[0] - a[0]) * t);
                    Pose { pos, rot, scale }
                }
            };
            let local = pose.matrix();
            world.push(b.parent.map_or(local, |p| world[p] * local));
        }
        let mut skin = Vec::with_capacity(target.len());
        for (b, source) in target.iter().zip(&self.mapping) {
            skin.push(match *source {
                Some(i) => world[i] * self.inverse_bind[i],
                None => b.parent.map_or(Affine3A::IDENTITY, |p| skin[p]),
            });
        }
        skin
    }
}
