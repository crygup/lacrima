use eframe::egui::{self, Align, ColorImage, Rect, TextureHandle, Vec2};
use image::{DynamicImage, ImageFormat, ImageReader, Limits};
use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

const MIN_SIDE: u32 = 50;
const MAX_SIDE: u32 = 500;
const MAX_FILE: u64 = 10 * 1024 * 1024;

pub(super) fn read(path: &Path) -> Result<DynamicImage, String> {
    let file = File::open(path).map_err(|_| "Could not open this image.")?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read this image.")?;
    if bytes.len() as u64 > MAX_FILE {
        return Err("Choose an image of 10 MB or less.".into());
    }
    let mut reader = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|_| "Choose a PNG, JPEG, GIF or WebP image.")?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|_| "Could not decode the image. Try a smaller PNG, JPEG, GIF or WebP.")?;
    if image.width().min(image.height()) < MIN_SIDE {
        return Err("Choose an image at least 50 pixels wide and tall.".into());
    }
    Ok(image)
}

pub(super) struct Crop {
    image: DynamicImage,
    texture: TextureHandle,
    center: Vec2,
    zoom: f32,
}

impl Crop {
    pub fn new(ctx: &egui::Context, image: DynamicImage) -> Self {
        let preview = image.thumbnail(1000, 1000).to_rgba8();
        let pixels = ColorImage::from_rgba_unmultiplied(
            [preview.width() as usize, preview.height() as usize],
            preview.as_raw(),
        );
        Self {
            center: egui::vec2(image.width() as f32, image.height() as f32) * 0.5,
            image,
            zoom: 1.0,
            texture: ctx.load_texture("crop modpack image", pixels, egui::TextureOptions::LINEAR),
        }
    }

    fn region(&mut self) -> (u32, u32, u32) {
        let width = self.image.width();
        let height = self.image.height();
        let side = ((width.min(height) as f32 / self.zoom).round() as u32)
            .clamp(MIN_SIDE, width.min(height));
        let half = side as f32 / 2.;
        self.center.x = self.center.x.clamp(half, width as f32 - half);
        self.center.y = self.center.y.clamp(half, height as f32 - half);
        (
            (self.center.x - half).round() as u32,
            (self.center.y - half).round() as u32,
            side,
        )
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let view = ui
            .available_width()
            .min((ui.ctx().content_rect().height() - 250.).clamp(84., 280.));
        ui.vertical_centered(|ui| {
            let (rect, response) = ui.allocate_exact_size(Vec2::splat(view), egui::Sense::drag());
            let response = response.on_hover_cursor(egui::CursorIcon::Grab);
            let (_, _, side) = self.region();
            if response.dragged() {
                self.center -= response.drag_delta() * (side as f32 / view);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            let (x, y, side) = self.region();
            let size = egui::vec2(self.image.width() as f32, self.image.height() as f32);
            let uv = Rect::from_min_size(
                (egui::vec2(x as f32, y as f32) / size).to_pos2(),
                Vec2::splat(side as f32) / size,
            );
            ui.painter().rect_filled(rect, 0, crate::colors(ui).base);
            ui.painter()
                .image(self.texture.id(), rect, uv, egui::Color32::WHITE);
            ui.label(
                egui::RichText::new("Drag to position the image")
                    .small()
                    .color(crate::colors(ui).muted),
            );
        });
        ui.horizontal(|ui| {
            ui.label("Zoom");
            let max =
                (self.image.width().min(self.image.height()) as f32 / MIN_SIDE as f32).min(10.);
            ui.add_enabled(
                max > 1.,
                egui::Slider::new(&mut self.zoom, 1.0..=max).show_value(false),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Reset").clicked() {
                    self.center =
                        egui::vec2(self.image.width() as f32, self.image.height() as f32) * 0.5;
                    self.zoom = 1.;
                }
            });
        });
    }

    pub fn png(&mut self) -> Result<Vec<u8>, String> {
        let (x, y, side) = self.region();
        let cropped = self.image.crop_imm(x, y, side, side);
        let output = if side > MAX_SIDE {
            cropped.thumbnail_exact(MAX_SIDE, MAX_SIDE)
        } else {
            cropped
        };
        let mut bytes = Cursor::new(Vec::new());
        output
            .to_rgba8()
            .write_to(&mut bytes, ImageFormat::Png)
            .map_err(|_| "Could not save the cover image.")?;
        Ok(bytes.into_inner())
    }
}
