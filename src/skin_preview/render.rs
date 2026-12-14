use super::assets::Scene;
use eframe::egui::{Color32, ColorImage, Rect, TextureHandle, TextureOptions, Ui, pos2, vec2};
use glam::{Affine3A, Vec3A};

#[derive(Clone, Copy, PartialEq)]
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub pan: [f32; 2],
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: 0.18,
            pitch: 0.05,
            zoom: 1.,
            pan: [0., 0.],
        }
    }
}

#[derive(Clone, Copy)]
struct Point {
    x: f32,
    y: f32,
    z: f32,
    u: f32,
    v: f32,
    light: f32,
}

// Main hall reflection probe from Deadlock's maps/dl_hideout.vpk, tone-mapped to sRGB.
pub fn paint_hideout(ui: &Ui, rect: Rect, cached: &mut Option<TextureHandle>) {
    let texture = cached.get_or_insert_with(|| {
        let image = image::load_from_memory(include_bytes!("../../assets/hideout-lobby.webp"))
            .expect("bundled Hideout backdrop")
            .into_rgb8();
        let size = [image.width() as usize, image.height() as usize];
        ui.ctx().load_texture(
            "skin-preview-hideout",
            ColorImage::from_rgb(size, image.as_raw()),
            TextureOptions::LINEAR,
        )
    });
    let image_size = texture.size_vec2();
    let aspect_ratio = (rect.width() / rect.height()) / (image_size.x / image_size.y);
    let uv = Rect::from_center_size(
        pos2(0.5, 0.5),
        vec2(aspect_ratio.min(1.), aspect_ratio.recip().min(1.)),
    );
    ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
}

// Orthographic projection keeps the skin's proportions when inspecting it close up.
pub fn render(
    scene: &Scene,
    camera: Camera,
    size: [usize; 2],
    background: Color32,
    pose: &[Affine3A],
) -> Option<ColorImage> {
    let [width, height] = size;
    let mut pixels = vec![background; width * height];
    let mut depth = vec![f32::NEG_INFINITY; pixels.len()];
    // Bound the work for community meshes with many overlapping triangles.
    let mut remaining = 12_000_000usize;
    let (sy, cy) = camera.yaw.sin_cos();
    let (sp, cp) = camera.pitch.sin_cos();
    let scale = 0.85 * width.min(height) as f32 * camera.zoom / scene.extent;
    let view: Vec<Vec<_>> = scene
        .buffers
        .iter()
        .zip(&scene.skins)
        .map(|(buffer, skin)| {
            buffer
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let mut pos = Vec3A::from_array(v.pos);
                    let mut normal = Vec3A::from_array(v.normal);
                    if !pose.is_empty()
                        && let Some(s) = skin
                    {
                        let mut point = Vec3A::ZERO;
                        let mut direction = Vec3A::ZERO;
                        let mut total = 0.;
                        for (&j, &w) in s.joints[i].iter().zip(&s.weights[i]) {
                            if w > 0.
                                && let Some(m) = pose.get(j as usize)
                            {
                                point += w * m.transform_point3a(pos);
                                direction += w * m.transform_vector3a(normal);
                                total += w;
                            }
                        }
                        if total > 0. {
                            pos = point / total;
                            normal = direction.normalize_or_zero();
                        }
                    }
                    let [x, y, z] = (pos - Vec3A::from_array(scene.center)).to_array();
                    let facing = z * cy - x * sy;
                    let [nx, ny, nz] = normal.to_array();
                    let nz1 = nz * cy - nx * sy;
                    let side = nx * cy + nz * sy;
                    let up = ny * cp - nz1 * sp;
                    let front = nz1 * cp + ny * sp;
                    // Window light from the left and softer lamplight from the right.
                    let window = (-0.58 * side + 0.62 * up + 0.53 * front).max(0.);
                    let lamps = (0.72 * side + 0.42 * up + 0.55 * front).max(0.);
                    Point {
                        x: width as f32 * (0.5 + camera.pan[0]) + scale * (x * cy + z * sy),
                        y: height as f32 * (0.5 + camera.pan[1]) - scale * (y * cp - facing * sp),
                        z: facing * cp + y * sp,
                        u: v.uv[0],
                        v: v.uv[1],
                        light: 0.62 + 0.30 * window + 0.14 * lamps,
                    }
                })
                .collect()
        })
        .collect();
    for draw in &scene.draws {
        let points = &view[draw.buffer];
        let material = &scene.materials[draw.material];
        let texture = material.texture.map(|i| &scene.images[i]);
        let tint: [f32; 3] =
            std::array::from_fn(|i| (draw.tint[i] * material.tint[i]).clamp(0., 4.));
        for tri in draw.indices.chunks_exact(3) {
            let [a, b, c] = [
                points[tri[0] as usize],
                points[tri[1] as usize],
                points[tri[2] as usize],
            ];
            let abx = b.x - a.x;
            let aby = b.y - a.y;
            let acx = c.x - a.x;
            let acy = c.y - a.y;
            let area = abx * acy - aby * acx;
            if !area.is_finite() || area.abs() < 0.0001 {
                continue;
            }
            let inverse_area = area.recip();
            // Only pixel centers can be covered, especially for triangles smaller than one pixel.
            let x0 = (a.x.min(b.x).min(c.x) - 0.5).ceil().clamp(0., width as f32) as usize;
            let x1 = (a.x.max(b.x).max(c.x) + 0.5)
                .floor()
                .clamp(0., width as f32) as usize;
            let y0 = (a.y.min(b.y).min(c.y) - 0.5)
                .ceil()
                .clamp(0., height as f32) as usize;
            let y1 = (a.y.max(b.y).max(c.y) + 0.5)
                .floor()
                .clamp(0., height as f32) as usize;
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            remaining = remaining.checked_sub((x1 - x0) * (y1 - y0))?;
            for y in y0..y1 {
                let dy = y as f32 + 0.5 - a.y;
                for x in x0..x1 {
                    let dx = x as f32 + 0.5 - a.x;
                    let wb = (dx * acy - dy * acx) * inverse_area;
                    let wc = (dy * abx - dx * aby) * inverse_area;
                    let wa = 1. - wb - wc;
                    if wa < 0. || wb < 0. || wc < 0. {
                        continue;
                    }
                    let i = y * width + x;
                    let z = wa * a.z + wb * b.z + wc * c.z;
                    if z <= depth[i] {
                        continue;
                    }
                    let sample = if let Some(tex) = texture {
                        let u = (wa * a.u + wb * b.u + wc * c.u).rem_euclid(1.);
                        let v = (wa * a.v + wb * b.v + wc * c.v).rem_euclid(1.);
                        let row = ((v * tex.h as f32) as usize).min(tex.h - 1);
                        let col = ((u * tex.w as f32) as usize).min(tex.w - 1);
                        let offset = 4 * (row * tex.w + col);
                        let rgba = &tex.pixels[offset..offset + 4];
                        if (rgba[3] as f32) < material.cutoff * 255. {
                            continue;
                        }
                        [rgba[0], rgba[1], rgba[2]]
                    } else {
                        [205, 202, 198]
                    };
                    let light = wa * a.light + wb * b.light + wc * c.light;
                    let rgb: [u8; 3] =
                        std::array::from_fn(|k| (sample[k] as f32 * tint[k] * light) as u8);
                    pixels[i] = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                    depth[i] = z;
                }
            }
        }
    }
    Some(ColorImage::new(size, pixels))
}
