use super::animation::Choice;
use crate::{
    transfer::Progress,
    vpk::{self, Archive, Result},
};
use heatel::{Model, Resource, Texture, material::Material, texture::PixelFormat};
use std::sync::Arc;
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

pub struct Package {
    files: Archive,
    game: Archive,
    pub paths: Vec<String>,
    _staged: Option<tempfile::TempDir>,
}

fn preview_resource(ext: &[u8]) -> bool {
    [
        b"vmdl_c".as_slice(),
        b"vmat_c",
        b"vtex_c",
        b"vnmclip_c",
        b"vnmskel_c",
    ]
    .iter()
    .any(|kind| ext.eq_ignore_ascii_case(kind))
}

fn model_folders(folder: &str) -> impl Iterator<Item = &str> {
    let folder = folder.strip_prefix("materials/").unwrap_or(folder);
    std::iter::successors(Some(folder), |dir| dir.rsplit_once('/').map(|(parent, _)| parent))
        .take_while(|dir| dir.split('/').take(3).count() == 3)
}

pub(crate) fn has_model(resources: &vpk::PreviewResources, root: Option<&Path>) -> bool {
    use std::{collections::HashSet, path::PathBuf, sync::Mutex, time::SystemTime};
    if resources.model { return true; }
    let Some(root) = root else { return false; };
    let mut candidates = resources.override_folders.iter().flat_map(|dir| model_folders(dir)).peekable();
    if candidates.peek().is_none() { return false; }
    let path = root.join("game/citadel/pak01_dir.vpk");
    let Ok(meta) = path.metadata() else { return false; };
    let Ok(modified) = meta.modified() else { return false; };
    type FolderCache = ((PathBuf, SystemTime, u64), HashSet<String>);
    static CACHE: Mutex<Option<FolderCache>> = Mutex::new(None);
    let key = (path, modified, meta.len());
    let Ok(mut cache) = CACHE.lock() else { return false; };
    if cache.as_ref().is_none_or(|(old, _)| old != &key) {
        let mut folders = HashSet::new();
        if Archive::scan(&key.0, |dir, _, ext, _| {
            if ext.eq_ignore_ascii_case(b"vmdl_c") {
                folders.insert(String::from_utf8_lossy(dir).to_ascii_lowercase());
            }
        }).is_err() { return false; }
        *cache = Some((key, folders));
    }
    candidates.any(|dir| cache.as_ref().unwrap().1.contains(dir))
}

impl Package {
    fn game_index(root: &Path) -> Result<Archive> {
        let mut entries = BTreeMap::new();
        let game = Archive::scan(
            &root.join("game/citadel/pak01_dir.vpk"),
            |dir, name, ext, entry| {
                if preview_resource(ext) {
                    entries.insert(vpk::resource_name(dir, name, ext), entry);
                }
            },
        )?;
        Ok(game.with_entries(entries))
    }

    pub(super) fn unload_index(&mut self) {
        self.game.entries.clear();
    }

    pub(super) fn reload_index(&mut self, game: &Path) -> Result<()> {
        self.game = Self::game_index(game)?;
        Ok(())
    }

    pub fn open(path: &Path, game: &Path, staged: Option<tempfile::TempDir>) -> Result<Self> {
        let mut mod_entries = BTreeMap::new();
        let mut duplicate = false;
        let directory = Archive::scan(path, |dir, name, ext, entry| {
            if preview_resource(ext) {
                duplicate |= mod_entries
                    .insert(vpk::resource_name(dir, name, ext), entry)
                    .is_some();
            }
        })?;
        if duplicate {
            return Err("Ambiguous duplicate model resources.".into());
        }
        let files = directory.with_entries(mod_entries);
        let mut paths: Vec<_> = files
            .entries
            .keys()
            .filter(|p| p.ends_with(".vmdl_c"))
            .cloned()
            .collect();
        let game = Self::game_index(game)?;
        if paths.is_empty() {
            // A recolor can replace only a material or texture below the original model's folder.
            for file in files.entries.keys().filter(|p| {
                p.ends_with(".vmat_c") || p.ends_with(".vtex_c") || p.ends_with(".vnmclip_c")
            }) {
                let Some((folder, _)) = file.rsplit_once('/') else { continue; };
                for dir in model_folders(folder) {
                    let prefix = format!("{dir}/");
                    let siblings = game
                        .entries
                        .range(prefix.clone()..)
                        .take_while(|(k, _)| k.starts_with(&prefix))
                        .filter(|(k, _)| {
                            k.ends_with(".vmdl_c") && !k[prefix.len()..].contains('/')
                        });
                    let mut found = false;
                    for (k, _) in siblings {
                        paths.push(k.clone());
                        found = true;
                    }
                    if found {
                        break;
                    }
                }
            }
        }
        if paths.is_empty() {
            return Err("No supported model was found in this package.".into());
        }
        paths.sort();
        paths.dedup();
        paths.sort_by_key(|p| {
            (
                p.contains("backup") || p.contains("physics"),
                !p.contains("heroes"),
                p.len(),
            )
        });
        Ok(Self {
            files,
            game,
            paths,
            _staged: staged,
        })
    }

    pub(super) fn has_mod(&self, path: &str) -> bool {
        self.files.entries.contains_key(path)
    }
    pub(super) fn read_from(&self, path: &str, from_mod: bool) -> Result<Vec<u8>> {
        let archive = if from_mod { &self.files } else { &self.game };
        archive.read(
            archive
                .entries
                .get(path)
                .ok_or("Missing animation resource.")?,
            64 << 20,
        )
    }
    pub(super) fn read(&self, path: &str) -> Result<Vec<u8>> {
        for source in [&self.files, &self.game] {
            if let Some(entry) = source.entries.get(path) {
                return source.read(entry, 64 << 20);
            }
        }
        Err(format!("Missing resource: {path}").into())
    }

    pub fn scene(&self, path: &str, progress: &Progress) -> Result<Scene> {
        let bytes = self.read(path)?;
        let resource = Resource::parse(&bytes)?;
        let model = Model::read(&resource)?;
        let steps = 2 + model
            .meshes
            .iter()
            .map(|mesh| mesh.primitives.len())
            .sum::<usize>();
        progress.prepared(1, steps)?;
        let mut scene = Scene::default();
        let mut materials = HashMap::new();
        let mut textures = HashMap::new();
        let mut matched = self.files.entries.contains_key(path);
        for mesh in model.meshes {
            let start = scene.buffers.len();
            for vertices in mesh.vertices {
                let mut output = Vec::with_capacity(vertices.positions.len());
                for (i, pos) in vertices.positions.into_iter().enumerate() {
                    let uv = vertices
                        .uvs
                        .first()
                        .and_then(|v| v.get(i))
                        .copied()
                        .unwrap_or_default();
                    let normal = vertices
                        .normals
                        .as_ref()
                        .and_then(|v| v.get(i))
                        .copied()
                        .unwrap_or([0., 0., 1.]);
                    output.push(Vertex { pos, uv, normal });
                }
                scene.buffers.push(output);
                scene.skins.push(vertices.skin);
            }
            for p in mesh.primitives {
                let material = if let Some(&index) = materials.get(&p.material) {
                    index
                } else {
                    let index = scene.materials.len();
                    let key = format!("{}_c", p.material.to_ascii_lowercase());
                    matched |= self.files.entries.contains_key(&key);
                    let mut surface = Surface::default();
                    if let Ok(bytes) = self.read(&key)
                        && let Ok(resource) = Resource::parse(&bytes)
                        && let Some(Ok(data)) = resource.data()
                        && let Ok(mat) = Material::from_vmat(&p.material, &data)
                    {
                        surface.tint = mat.vector("g_vColorTint").unwrap_or([1.; 4]);
                        surface.cutoff = if mat.int("F_ALPHA_TEST") != 0 {
                            mat.float("g_flAlphaTestReference").unwrap_or(0.5)
                        } else {
                            0.
                        };
                        let tex = [
                            "g_tColor",
                            "g_tColorA",
                            "g_tColor1",
                            "g_tColor0",
                            "g_tBaseColor",
                        ]
                        .iter()
                        .find_map(|key| mat.textures.iter().find(|(name, _)| name == *key));
                        if let Some((_, tex)) = tex {
                            let key = format!("{}_c", tex.to_ascii_lowercase());
                            matched |= self.files.entries.contains_key(&key);
                            surface.texture = *textures.entry(key.clone()).or_insert_with(|| {
                                let tex = self.texture(&key).ok()?;
                                if scene.texture_bytes + tex.pixels.len() > 96 << 20 {
                                    return None;
                                }
                                scene.texture_bytes += tex.pixels.len();
                                scene.images.push(tex);
                                Some(scene.images.len() - 1)
                            });
                        }
                    }
                    if surface.texture.is_none() {
                        scene.untextured += 1;
                    }
                    materials.insert(p.material, index);
                    scene.materials.push(surface);
                    index
                };
                let buffer = start
                    .checked_add(p.vertices)
                    .ok_or("Invalid vertex buffer")?;
                let vertices = scene.buffers.get(buffer).ok_or("Missing vertex buffer")?;
                if p.indices.iter().any(|&i| i as usize >= vertices.len()) {
                    return Err("Invalid triangle index.".into());
                }
                scene.draws.push(Draw {
                    buffer,
                    indices: p.indices,
                    material,
                    tint: p.tint.unwrap_or([1.; 4]),
                });
                progress.prepared(1 + scene.draws.len(), steps)?;
            }
        }
        if scene.skins.iter().any(Option::is_some) && !model.bones.is_empty() {
            scene.bones = Arc::new(model.bones);
            scene.attach_cloth(&resource);
            scene.clips = self.clips(path, &resource);
            matched |= scene.clips.iter().any(|c| c.from_mod);
        }
        if !matched {
            return Err("This model does not use the skin's materials.".into());
        }
        scene.fit()?;
        progress.prepared(steps, steps)?;
        Ok(scene)
    }

    fn clips(&self, path: &str, resource: &Resource) -> Vec<Choice> {
        let mut choices = Vec::new();
        let in_mod = self.has_mod(path);
        let base_bytes = if in_mod {
            self.read_from(path, false).ok()
        } else {
            None
        };
        let base = base_bytes.as_deref().and_then(|b| Resource::parse(b).ok());
        let embedded_override = in_mod
            && base.as_ref().is_none_or(|game| {
                [b"ANIM", b"AGRP", b"ASEQ"]
                    .iter()
                    .any(|kind| game.block(kind) != resource.block(kind))
            });
        let mut folders = std::collections::BTreeSet::new();
        for r in std::iter::once(resource).chain(base.as_ref()) {
            for entry in r.external_refs().unwrap_or_default() {
                if entry.name.ends_with(".vnmskel")
                    && let Some((dir, _)) = entry.name.rsplit_once('/')
                {
                    folders.insert(format!("{}/clips/", dir.to_ascii_lowercase()));
                }
            }
        }
        if let Some((dir, _)) = path.rsplit_once('/') {
            folders.insert(format!("{dir}/clips/"));
        }
        for (from_mod, archive) in [(false, &self.game), (true, &self.files)] {
            let embedded = if from_mod == in_mod {
                Some(resource)
            } else if !from_mod {
                base.as_ref()
            } else {
                None
            };
            for seq in embedded
                .and_then(|r| heatel::anim::read_sequences(r).ok())
                .unwrap_or_default()
            {
                let idle_activity = seq.activities.iter().any(|a| {
                    a.name.eq_ignore_ascii_case("ACT_IDLE")
                        || a.name.eq_ignore_ascii_case("ACT_DOTA_IDLE")
                });
                if seq.frames > 1
                    && seq.duration().is_finite()
                    && seq.duration() > 0.
                    && let Some(mut choice) = Choice::idle(&seq.name, path, from_mod, idle_activity)
                {
                    choice.overrides_idle = from_mod && embedded_override;
                    choices.push(choice);
                }
            }
            for folder in &folders {
                for (p, file) in archive
                    .entries
                    .range(folder.clone()..)
                    .take_while(|(p, _)| p.starts_with(folder))
                {
                    if let Some(name) = p[folder.len()..].strip_suffix(".vnmclip_c")
                        && let Some(mut choice) = Choice::idle(name, p, from_mod, false)
                    {
                        choice.overrides_idle = from_mod
                            && self.game.entries.get(p).is_none_or(|game| {
                                game.crc != file.crc
                                    || game.size + usize::from(game.preload)
                                        != file.size + usize::from(file.preload)
                            });
                        choices.push(choice);
                    }
                }
            }
        }
        choices.sort_by(|a, b| a.priority().cmp(&b.priority()));
        choices
    }

    fn texture(&self, key: &str) -> Result<Image> {
        const PREVIEW_SIDE: u32 = 512;
        let tex = Texture::parse(&self.read(key)?)?;
        let (w, h) = (tex.width(), tex.height());
        if w == 0 || h == 0 || w as u64 * h as u64 > 4096 * 4096 {
            return Err("Texture exceeds preview size".into());
        }
        // Game textures usually include smaller copies. Decode only the one this view needs.
        let mut level = 0;
        while w.max(h) >> level > PREVIEW_SIDE && level + 1 < tex.mips().len() {
            level += 1;
        }
        let (w, h) = ((w >> level).max(1), (h >> level).max(1));
        let data = &tex.mips()[level];
        let rgba = if level == 0 {
            tex.to_rgba8()?
        } else if tex.format() == PixelFormat::Rgba8 {
            data.clone()
        } else {
            let decode = match tex.format() {
                PixelFormat::Bc1 => texture2ddecoder::decode_bc1,
                PixelFormat::Bc3 => texture2ddecoder::decode_bc3,
                PixelFormat::Bc4 => texture2ddecoder::decode_bc4,
                PixelFormat::Bc5 => texture2ddecoder::decode_bc5,
                PixelFormat::Bc7 => texture2ddecoder::decode_bc7,
                _ => return Err("Unsupported preview texture format.".into()),
            };
            let mut bgra = vec![0u32; (w * h) as usize];
            decode(data, w as usize, h as usize, &mut bgra)?;
            bgra.into_iter()
                .flat_map(|pixel| {
                    let [b, g, r, a] = pixel.to_le_bytes();
                    [r, g, b, a]
                })
                .collect()
        };
        drop(tex);
        let pixels = image::RgbaImage::from_raw(w, h, rgba).ok_or("Invalid texture size")?;
        let pixels = if w.max(h) > PREVIEW_SIDE {
            let scale = PREVIEW_SIDE as f32 / w.max(h) as f32;
            image::imageops::resize(
                &pixels,
                ((w as f32 * scale) as u32).max(1),
                ((h as f32 * scale) as u32).max(1),
                image::imageops::FilterType::Triangle,
            )
        } else {
            pixels
        };
        Ok(Image {
            w: pixels.width() as usize,
            h: pixels.height() as usize,
            pixels: pixels.into_raw(),
        })
    }
}

pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}
pub struct Draw {
    pub buffer: usize,
    pub indices: Vec<u32>,
    pub material: usize,
    pub tint: [f32; 4],
}
pub struct Surface {
    pub texture: Option<usize>,
    pub tint: [f32; 4],
    pub cutoff: f32,
}
impl Default for Surface {
    fn default() -> Self {
        Self {
            texture: None,
            tint: [1.; 4],
            cutoff: 0.,
        }
    }
}
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub pixels: Vec<u8>,
}
#[derive(Default)]
pub struct Scene {
    pub skins: Vec<Option<heatel::vertices::Skin>>,
    pub bones: Arc<Vec<heatel::model::Bone>>,
    pub clips: Vec<Choice>,
    pub buffers: Vec<Vec<Vertex>>,
    pub draws: Vec<Draw>,
    pub materials: Vec<Surface>,
    pub images: Vec<Image>,
    pub center: [f32; 3],
    pub extent: f32,
    pub untextured: usize,
    texture_bytes: usize,
}
impl Scene {
    fn attach_cloth(&mut self, model: &Resource) {
        // Source 2 stores generated cloth bones at the model root. Keep the authored
        // cloth shape attached to its animated owner when previewing without simulation.
        let detached = |b: &heatel::model::Bone| b.parent.is_none() && b.name.starts_with("$cloth");
        if !self.bones.iter().any(detached) || self.bones.len() > u16::MAX as usize {
            return;
        }
        let Some(physics) = model
            .block(b"PHYS")
            .and_then(|v| heatel::kv3::decode(v).ok())
        else {
            return;
        };
        let Some(cloth) = physics.root.get("m_pFeModel") else {
            return;
        };
        let Some(names) = cloth.get("m_CtrlName").and_then(|v| v.as_array()) else {
            return;
        };
        let Some(parents) = cloth.get("m_SkelParents").and_then(|v| v.as_array()) else {
            return;
        };
        let bones: HashMap<_, _> = self
            .bones
            .iter()
            .enumerate()
            .map(|(i, b)| (b.name.as_str(), i))
            .collect();
        let mut remap: Vec<_> = (0..self.bones.len() as u16).collect();
        for (name, parent) in names.iter().zip(parents) {
            if let Some(&bone) = name.as_str().and_then(|k| bones.get(k))
                && detached(&self.bones[bone])
                && let Some(i) = parent.as_i64().and_then(|i| usize::try_from(i).ok())
                && let Some(&owner) = names
                    .get(i)
                    .and_then(|v| v.as_str())
                    .and_then(|k| bones.get(k))
                && !detached(&self.bones[owner])
            {
                remap[bone] = owner as u16;
            }
        }
        for skin in self.skins.iter_mut().flatten() {
            for joint in skin.joints.iter_mut().flatten() {
                if let Some(&owner) = remap.get(*joint as usize) {
                    *joint = owner;
                }
            }
        }
    }

    fn fit(&mut self) -> Result<()> {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for draw in &self.draws {
            for &i in &draw.indices {
                let v = self.buffers[draw.buffer][i as usize].pos;
                for k in 0..3 {
                    min[k] = min[k].min(v[k]);
                    max[k] = max[k].max(v[k]);
                }
            }
        }
        for k in 0..3 {
            self.center[k] = (min[k] + max[k]) * 0.5;
            self.extent = self.extent.max(max[k] - min[k]);
        }
        if !self.extent.is_finite() || self.extent <= 0. {
            return Err("This model has no visible geometry.".into());
        }
        Ok(())
    }
}
