use crate::online;
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use image::{ImageReader, Limits};
use std::{
    collections::HashMap,
    io::Cursor,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::Instant,
};

pub fn filter_icon(ctx: &Context, name: &str) -> eframe::egui::Image<'static> {
    use eframe::egui::{Id, Image, Rect, Vec2, pos2};
    if name == "Local Mods" {
        let key = Id::new("file icon");
        let texture = ctx
            .data(|d| d.get_temp::<TextureHandle>(key))
            .unwrap_or_else(|| {
                let image = decode(include_bytes!("../assets/local-file.png"), 48).unwrap();
                let icon = ctx.load_texture("file icon", image, TextureOptions::LINEAR);
                ctx.data_mut(|d| d.insert_temp(key, icon.clone()));
                icon
            });
        return Image::new((texture.id(), Vec2::splat(24.0)))
            .tint(crate::palette(ctx).text);
    }
    if name == online::Site::Crygup.label() {
        let key = Id::new("crygup filter icon");
        let texture = ctx
            .data(|d| d.get_temp::<TextureHandle>(key))
            .unwrap_or_else(|| {
                let icon = Previews::default().crygup_icon(ctx).clone();
                ctx.data_mut(|d| d.insert_temp(key, icon.clone()));
                icon
            });
        return Image::new((texture.id(), Vec2::splat(24.0)));
    }
    let key = Id::new("filter icons");
    let cached = ctx.data(|d| d.get_temp::<TextureHandle>(key));
    let texture = cached.unwrap_or_else(|| {
        let image = decode(include_bytes!("../assets/filter-icons.png"), 384)
            .expect("Invalid bundled filter icons");
        let texture = ctx.load_texture("filter icons", image, TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(key, texture.clone()));
        texture
    });
    let i = include_str!("../assets/filter-icons.txt")
        .lines()
        .position(|title| title.eq_ignore_ascii_case(name))
        .unwrap_or(3); // Deadlock emblem for a new hero
    let cell = Vec2::splat(48.0) / texture.size_vec2();
    let uv = Rect::from_min_size(pos2((i % 8) as f32 * cell.x, (i / 8) as f32 * cell.y), cell);
    Image::new((texture.id(), Vec2::splat(24.0))).uv(uv)
}

pub enum Preview {
    Loading,
    Ready(TextureHandle),
    Unavailable,
}

enum ImageState {
    Loading(Receiver<Option<ColorImage>>),
    Ready(TextureHandle),
    Unavailable,
}

struct Entry {
    state: ImageState,
    used: Instant,
}

#[derive(Default)]
pub struct Previews {
    entries: HashMap<(String, u32), Entry>,
    fallback: Option<TextureHandle>,
    crygup: Option<TextureHandle>,
}

impl Previews {
    pub fn crygup_icon(&mut self, ctx: &Context) -> &TextureHandle {
        self.crygup.get_or_insert_with(|| {
            let image = decode(include_bytes!("../assets/crygup-mod-icon.png"), 184)
                .expect("Invalid bundled crygup icon");
            ctx.load_texture("crygup mod icon", image, TextureOptions::LINEAR)
        })
    }

    pub fn fallback(&mut self, ctx: &Context) -> TextureHandle {
        self.fallback
            .get_or_insert_with(|| {
                let image = decode(include_bytes!("../assets/deadlock-icon.png"), 256)
                    .expect("Invalid bundled Deadlock icon");
                ctx.load_texture("Deadlock icon", image, TextureOptions::LINEAR)
            })
            .clone()
    }

    pub fn expire(&mut self, now: Instant) {
        // Keep small list icons. Grid covers can reload from the disk cache.
        self.entries.retain(|(_, size), entry| {
            *size <= 96 || now.saturating_duration_since(entry.used).as_secs() < 30
        });
    }

    pub fn update(&mut self, ctx: &Context) {
        for ((url, _), entry) in &mut self.entries {
            if let ImageState::Loading(receive) = &entry.state {
                entry.state = match receive.try_recv() {
                    Ok(Some(image)) => {
                        ImageState::Ready(ctx.load_texture(url, image, TextureOptions::LINEAR))
                    }
                    Ok(None) | Err(TryRecvError::Disconnected) => ImageState::Unavailable,
                    Err(TryRecvError::Empty) => continue,
                };
            }
        }
    }

    pub fn get(&mut self, ctx: &Context, url: &str, size: u32) -> Preview {
        let key = (url.to_owned(), size);
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.used = Instant::now();
            return match &entry.state {
                ImageState::Loading(_) => Preview::Loading,
                ImageState::Ready(texture) => Preview::Ready(texture.clone()),
                ImageState::Unavailable => Preview::Unavailable,
            };
        }
        if self
            .entries
            .values()
            .filter(|entry| matches!(entry.state, ImageState::Loading(_)))
            .count()
            >= 6
        {
            return Preview::Loading;
        }
        let limit = match size {
            96 => 96,
            530 => 48,
            _ => 8,
        };
        if self
            .entries
            .keys()
            .filter(|(_, mode)| *mode == size)
            .count()
            >= limit
            && let Some((oldest, _)) = self
                .entries
                .iter()
                .filter(|((_, mode), entry)| {
                    *mode == size && !matches!(entry.state, ImageState::Loading(_))
                })
                .min_by_key(|(_, entry)| entry.used)
        {
            let oldest = oldest.clone();
            self.entries.remove(&oldest);
        }
        let (send, receive) = mpsc::channel();
        let (ctx, url) = (ctx.clone(), url.to_owned());
        thread::spawn(move || {
            let _ = send.send(fetch(&url, size));
            ctx.request_repaint();
        });
        self.entries.insert(
            key,
            Entry {
                state: ImageState::Loading(receive),
                used: Instant::now(),
            },
        );
        Preview::Loading
    }
}

const SCREENSHOTS: &str = "https://images.gamebanana.com/img/ss/mods/";

fn small_screenshot(url: &str) -> Option<&str> {
    let file = url.strip_prefix(SCREENSHOTS)?;
    file.strip_prefix("100-90_")
        .or_else(|| file.strip_prefix("220-90_"))
        .filter(|name| !name.is_empty() && !name.contains(['/', '?', '#']))
}

fn fetch(url: &str, size: u32) -> Option<ColorImage> {
    use sha2::{Digest, Sha256};
    // Bound disk use to 256 slots. Check the full URL digest on every hit.
    let key = Sha256::digest(url.as_bytes());
    let slot = format!("grid-{}", key[0]);
    if size == 530
        && let Some(data) = cached(&slot, 7 * 86400)
        && let Some(image) = data
            .strip_prefix(&key[..])
            .and_then(|bytes| decode(bytes, size))
    {
        return Some(image);
    }
    let load = |source: &str| {
        let bytes = online::image_bytes(source).ok()?;
        let image = decode(&bytes, size)?;
        if size == 530 && small_screenshot(source).is_none() {
            if bytes.len() <= 256 * 1024 {
                remember(&slot, &[&key[..], &bytes].concat());
            } else {
                let pixels: Vec<_> = image
                    .pixels
                    .iter()
                    .flat_map(|p| p.to_srgba_unmultiplied())
                    .collect();
                let mut data = key.to_vec();
                if image::codecs::webp::WebPEncoder::new_lossless(&mut data)
                    .encode(
                        &pixels,
                        image.width() as u32,
                        image.height() as u32,
                        image::ExtendedColorType::Rgba8,
                    )
                    .is_ok()
                {
                    remember(&slot, &data);
                }
            }
        }
        Some(image)
    };
    let Some(file) = small_screenshot(url) else {
        return load(url);
    };
    let original = || load(&format!("{SCREENSHOTS}{file}"));
    if size > 96 {
        load(&format!("{SCREENSHOTS}530-90_{file}"))
            .or_else(original)
            .or_else(|| load(url))
    } else {
        load(url).or_else(original)
    }
}

fn cache_dir() -> Option<std::path::PathBuf> {
    static DIR: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| crate::invite_launch::data_dir().ok().map(|root|root.join("cache"))).clone()
}

pub fn cached(name: &str, seconds: u64) -> Option<Vec<u8>> {
    let path = cache_dir()?.join(name);
    let m = path.metadata().ok()?;
    if m.len() > 512 * 1024 || m.modified().ok()?.elapsed().ok()?.as_secs() >= seconds {
        return None;
    }
    std::fs::read(path).ok()
}

pub fn remember(name: &str, bytes: &[u8]) -> Option<()> {
    use std::io::Write;
    if bytes.len() > 512 * 1024 {
        return None;
    }
    let dir = cache_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let mut temp = tempfile::NamedTempFile::new_in(&dir).ok()?;
    temp.write_all(bytes).ok()?;
    temp.persist(dir.join(name)).ok()?;
    Some(())
}

pub(crate) fn decode(bytes: &[u8], size: u32) -> Option<ColorImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let mut image = reader.decode().ok()?;
    if image.width().max(image.height()) > size {
        image = image.thumbnail(size, size);
    }
    let image = image.into_rgba8();
    let [width, height] = [image.width() as usize, image.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(
        [width, height],
        image.as_raw(),
    ))
}
