mod animation;
mod assets;
pub(crate) mod ranges;
mod render;
use animation::Motion;
use std::time::{Duration, Instant};

use crate::{
    deadlock::{self, Mod},
    online::{Download, Listing, PreviewArchive, Site},
    transfer::Progress,
    vpk::Result,
};
use assets::{Package, Scene};
pub(crate) use assets::has_model;
use eframe::egui::{
    self, Color32, Context, Id, Rect, Sense, TextureHandle, TextureOptions, Ui, Vec2,
};
use render::Camera;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
};

enum Source {
    Installed(std::result::Result<PathBuf, String>),
    Online(Listing, Vec<String>, Option<PreviewArchive>),
    Downloaded(Arc<Download>),
}

impl Source {
    fn revision(&self, game: Option<&Path>) -> Option<Id> {
        let game = game?;
        let index = std::fs::metadata(game.join("game/citadel/pak01_dir.vpk")).ok()?;
        let key = Id::new((game, index.len(), index.modified().ok()?));
        match self {
            Self::Online(row, _, _) => Some(key.with((
                row.origin.site,
                &row.origin.id,
                row.origin.gamebanana,
                &row.origin.package,
                row.updated,
            ))),
            Self::Installed(Ok(index)) => {
                // A local VPK can keep its directory file and replace just one data part.
                let mut parts = Vec::new();
                for entry in std::fs::read_dir(index.parent()?).ok()? {
                    let entry = entry.ok()?;
                    let path = entry.path();
                    if path
                        .extension()
                        .is_some_and(|v| v.eq_ignore_ascii_case("vpk"))
                    {
                        let info = entry.metadata().ok()?;
                        parts.push((entry.file_name(), info.len(), info.modified().ok()?));
                    }
                }
                parts.sort_unstable();
                (!parts.is_empty()).then(|| key.with((index, parts)))
            }
            _ => None,
        }
    }
}

impl Viewer {
    pub fn installed_button(
        &mut self,
        ui: &mut Ui,
        host: Id,
        game: Option<&Path>,
        root: &Path,
        item: &Mod,
    ) {
        self.button(ui, host, host.with(&item.folder), game, || {
            Source::Installed(
                deadlock::mod_folder(root, item)
                    .map(|dir| dir.join("pak_dir.vpk"))
                    .map_err(|e| e.to_string()),
            )
        });
    }
    pub fn installed_details(
        &mut self,
        ui: &mut Ui,
        host: Id,
        game: Option<&Path>,
        root: &Path,
        item: &Mod,
    ) {
        let key = egui::Id::new((
            "previewable VPK",
            game,
            root,
            &item.folder,
            item.origin.as_ref().and_then(|o| o.installed_at),
        ));
        let cached = ui.data(|d| d.get_temp::<bool>(key));
        let available = cached.unwrap_or_else(|| {
            let available = deadlock::mod_folder(root, item).ok()
                .and_then(|dir| std::fs::File::open(dir.join("pak_dir.vpk")).ok())
                .and_then(|file| crate::vpk::preview_resources(file).ok())
                .is_some_and(|resources| has_model(&resources, game));
            ui.data_mut(|d| d.insert_temp(key, available));
            available
        });
        if available {
            self.installed_button(ui, host, game, root, item);
        }
    }
    pub fn online_button(
        &mut self,
        ui: &mut Ui,
        host: Id,
        game: Option<&Path>,
        row: &Listing,
        local: Option<(&Path, &Mod)>,
        packages: &[String],
        shared: Option<&PreviewArchive>,
    ) {
        if packages.is_empty() { return; }
        if let Some((root, item)) = local {
            self.installed_button(ui, host, game, root, item);
        } else if row.downloadable {
            self.button(ui, host, host, game, || Source::Online(row.clone(), packages.to_vec(), shared.cloned()));
        }
    }
}

enum Loaded {
    Variants(Arc<Download>),
    Package(Arc<Package>),
    Scene(Scene),
    Motion(std::result::Result<Motion, String>),
}
type Message = std::result::Result<Loaded, String>;

#[derive(Default)]
pub struct Viewer {
    active: Option<Open>,
    recent: Option<(Instant, Open)>,
    visited: bool,
    cached: Option<(DownloadKey, Instant, Arc<Download>)>,
}
type DownloadKey = (Site, String, Option<u64>, Option<String>, i64);
const ARCHIVE_LIFETIME: Duration = Duration::from_secs(300);

struct Open {
    host: Id,
    button: Id,
    revision: Option<Id>,
    page_open: bool,
    cache_key: Option<DownloadKey>,
    percent: u8,
    game: PathBuf,
    progress: Progress,
    loading: Option<mpsc::Receiver<Message>>,
    variants: Option<Arc<Download>>,
    variant: Option<usize>,
    package: Option<Arc<Package>>,
    reload_index: bool,
    selected: usize,
    scene: Option<Scene>,
    motion: Option<(Motion, Instant)>,
    clip_error: Option<String>,
    backdrop: Option<TextureHandle>,
    error: Option<String>,
    camera: Camera,
    texture: Option<TextureHandle>,
    last: Option<(Camera, [usize; 2], u32)>,
}
impl Drop for Open {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

impl Open {
    fn start(source: Source, host: Id, button: Id, game: Option<&Path>, ctx: &Context) -> Self {
        let mut view = Self {
            host,
            button,
            revision: None,
            page_open: false,
            cache_key: None,
            percent: 0,
            game: game.map(Path::to_owned).unwrap_or_default(),
            progress: Default::default(),
            loading: None,
            variants: None,
            variant: None,
            package: None,
            reload_index: false,
            selected: 0,
            scene: None,
            motion: None,
            clip_error: None,
            backdrop: None,
            error: None,
            camera: Default::default(),
            texture: None,
            last: None,
        };
        if game.is_none() {
            view.error =
                Some("Choose your Deadlock installation in Settings to preview skins.".into());
            return view;
        }
        match source {
            Source::Installed(path) => view.load(ctx, move |game, _| {
                Ok(Loaded::Package(Arc::new(Package::open(
                    &path?, game, None,
                )?)))
            }),
            Source::Online(row, packages, shared) => view.load(ctx, move |_, progress| {
                let archive = if let Some(shared) = shared {
                    shared.fetch(row, progress)?.for_packages(&packages)?
                } else {
                    Download::fetch_preview(row, progress, &packages)?
                };
                Ok(Loaded::Variants(Arc::new(archive)))
            }),
            Source::Downloaded(archive) => view.set_variants(archive, ctx),
        }
        view
    }
    fn load(
        &mut self,
        ctx: &Context,
        task: impl FnOnce(&Path, &Progress) -> Result<Loaded> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        self.loading = Some(rx);
        self.error = None;
        let ctx = ctx.clone();
        let game = self.game.clone();
        self.progress = Progress::default();
        let progress = self.progress.clone();
        thread::spawn(move || {
            let result = task(&game, &progress).map_err(|e| e.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    fn choose_model(&mut self, index: usize, ctx: &Context) {
        if self.reload_index {
            if let Some(mut package) = self.package.take().and_then(Arc::into_inner) {
                self.selected = index;
                self.clear_model();
                self.load(ctx, move |game, _| {
                    package.reload_index(game)?;
                    Ok(Loaded::Package(Arc::new(package)))
                });
            }
            self.reload_index = false;
            return;
        }
        let Some(package) = self.package.clone() else {
            return;
        };
        self.selected = index;
        self.clear_model();
        self.load(ctx, move |_, progress| {
            Ok(Loaded::Scene(
                package.scene(&package.paths[index], progress)?,
            ))
        });
    }
    fn clear_model(&mut self) {
        self.scene = None;
        self.motion = None;
        self.clip_error = None;
        self.texture = None;
        self.last = None;
        self.camera = Camera::default();
    }
    fn load_idle(&mut self, scene: &mut Scene, ctx: &Context) {
        if scene.clips.is_empty() {
            return;
        }
        let Some(package) = self.package.clone() else {
            return;
        };
        let choices = std::mem::take(&mut scene.clips);
        let model = package.paths[self.selected].clone();
        let bones = scene.bones.clone();
        self.load(ctx, move |_, progress| {
            let mut error = "No idle animation available.".to_owned();
            for choice in &choices {
                if progress.cancelled() {
                    break;
                }
                match Motion::load(&package, &model, bones.clone(), choice) {
                    Ok(motion) => return Ok(Loaded::Motion(Ok(motion))),
                    Err(e) => error = e.to_string(),
                }
            }
            Ok(Loaded::Motion(Err(error)))
        });
    }
    fn poll(&mut self, ctx: &Context) {
        let Some(rx) = &self.loading else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("Could not read the model.".into()),
        };
        self.loading = None;
        match result {
            Err(e) => self.error = Some(e),
            Ok(Loaded::Variants(d)) => self.set_variants(d, ctx),
            Ok(Loaded::Package(p)) => {
                self.package = Some(p);
                self.choose_model(self.selected, ctx);
            }
            Ok(Loaded::Scene(mut scene)) => {
                self.load_idle(&mut scene, ctx);
                self.scene = Some(scene);
            }
            Ok(Loaded::Motion(result)) => match result {
                Ok(motion) => {
                    self.motion = Some((motion, Instant::now()));
                    self.last = None;
                }
                Err(e) => self.clip_error = Some(e),
            },
        }
    }
    fn set_variants(&mut self, d: Arc<Download>, ctx: &Context) {
        let single = d.packages.len() == 1;
        self.variants = Some(d);
        if single {
            self.choose_variant(0, ctx);
        }
    }
    fn choose_variant(&mut self, index: usize, ctx: &Context) {
        let Some(d) = self.variants.clone() else {
            return;
        };
        if self.variant.is_some() {
            self.percent = 0;
        }
        self.variant = Some(index);
        self.package = None;
        self.reload_index = false;
        self.selected = 0;
        self.clear_model();
        self.load(ctx, move |game, progress| {
            let staged = tempfile::tempdir()?;
            let path = d.unpack_to(index, progress, staged.path())?;
            Ok(Loaded::Package(Arc::new(Package::open(
                &path,
                game,
                Some(staged),
            )?)))
        });
    }
    fn package_selector(&mut self, ui: &mut Ui) {
        if let Some(d) = &self.variants
            && d.packages.len() > 1
        {
            let mut selection = self.variant;
            ui.add_enabled_ui(self.loading.is_none(), |ui| {
                crate::dropdown::Dropdown::from_id_salt(("preview package", self.button))
                    .selected_text(
                        selection
                            .map(|i| d.packages[i].as_str())
                            .unwrap_or("Choose a package"),
                    )
                    .show_ui(ui, |ui| {
                        for (i, name) in d.packages.iter().enumerate() {
                            ui.selectable_value(&mut selection, Some(i), name);
                        }
                    });
            });
            if selection != self.variant
                && let Some(i) = selection
            {
                self.choose_variant(i, ui.ctx());
            }
        }
    }

    fn model_selector(&mut self, ui: &mut Ui) {
        let Some(package) = &self.package else {
            return;
        };
        let mut selected = self.selected;
        if package.paths.len() > 1 {
            ui.add_enabled_ui(self.loading.is_none(), |ui| {
                crate::dropdown::Dropdown::from_id_salt("preview model")
                    .selected_text(model_name(&package.paths[selected]))
                    .show_ui(ui, |ui| {
                        for (i, path) in package.paths.iter().enumerate() {
                            ui.selectable_value(&mut selected, i, model_name(path))
                                .on_hover_text(path);
                        }
                    });
            });
        }
        if selected != self.selected {
            self.choose_model(selected, ui.ctx());
        }
    }

    fn contents(&mut self, ui: &mut Ui) -> bool {
        let mut back = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 28.;
            back = crate::navigation::back_link(ui, "Back");
            self.package_selector(ui);
            self.model_selector(ui);
            if self.scene.is_some() {
                if ui.button("Reset view").clicked() {
                    self.camera = Camera::default();
                }
                ui.weak("Drag to rotate · Right-drag to pan · Scroll to zoom");
            }
        });
        if back {
            return true;
        }
        if let Some(error) = &self.clip_error {
            ui.weak(error);
        }
        if self.loading.is_some() && self.scene.is_none() {
            ui.horizontal(|ui| {
                if !self.progress.show(ui) {
                    ui.label(format!("Loading {}%", self.loading_percent()));
                }
            });
        } else if let Some(error) = &self.error {
            ui.label(error);
        } else if let Some(scene) = &self.scene {
            if ui.input(|input| input.viewport().minimized == Some(true)) {
                return false;
            }
            if scene.untextured > 0 {
                ui.weak(format!("{} untextured materials", scene.untextured));
            }
            let h = ui
                .available_height()
                .min(ui.ctx().content_rect().height() - 182.)
                .clamp(48., 560.);
            let (rect, response) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::drag());
            if response.dragged_by(egui::PointerButton::Primary) {
                let d = response.drag_delta();
                self.camera.yaw += d.x * 0.01;
                self.camera.pitch = (self.camera.pitch + d.y * 0.01).clamp(-1.5, 1.5);
            }
            if response.dragged_by(egui::PointerButton::Secondary) {
                let d = response.drag_delta();
                self.camera.pan[0] =
                    (self.camera.pan[0] + d.x / rect.width().max(1.)).clamp(-1.5, 1.5);
                self.camera.pan[1] =
                    (self.camera.pan[1] + d.y / rect.height().max(1.)).clamp(-1.5, 1.5);
            }
            if response.hovered() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                self.camera.zoom = (self.camera.zoom * (scroll * 0.004).exp()).clamp(0.4, 4.);
            }
            let scale = (900. / rect.width().max(1.)).min(1.);
            let size = [
                (scale * rect.width()).round().max(1.) as usize,
                (scale * h).round().max(1.) as usize,
            ];
            let frame = self.motion.as_ref().map_or(0, |(motion, start)| {
                ((start.elapsed().as_secs_f32() % motion.duration) * 24.) as u32
            });
            if self.motion.is_some() {
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f32(1. / 24.));
            }
            let key = (self.camera, size, frame);
            if self.last != Some(key) {
                let pose = self
                    .motion
                    .as_ref()
                    .map(|(motion, _)| motion.sample(frame as f32 / 24., &scene.bones))
                    .unwrap_or_default();
                let image = render::render(scene, self.camera, size, Color32::TRANSPARENT, &pose)
                    .or_else(|| {
                        render::render(
                            scene,
                            self.camera,
                            size.map(|n| (n / 2).max(1)),
                            Color32::TRANSPARENT,
                            &pose,
                        )
                    });
                if let Some(image) = image {
                    if let Some(texture) = &mut self.texture {
                        texture.set(image, TextureOptions::LINEAR);
                    } else {
                        self.texture = Some(ui.ctx().load_texture(
                            "skin preview",
                            image,
                            TextureOptions::LINEAR,
                        ));
                    }
                } else {
                    self.texture = None;
                }
                self.last = Some(key);
            }
            if let Some(texture) = &self.texture {
                render::paint_hideout(ui, rect, &mut self.backdrop);
                ui.painter().image(
                    texture.id(),
                    rect,
                    Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1., 1.)),
                    Color32::WHITE,
                );
            } else {
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "This view is too complex. Zoom out or choose another model.",
                    egui::FontId::proportional(14.),
                    crate::colors(ui).text,
                );
            }
        }
        false
    }

    fn loading_percent(&mut self) -> u8 {
        // A partial ZIP transfers the model after its package list is available.
        // Use the same byte range for both transfer paths.
        let (start, end) = if self.scene.is_some() {
            (99, 99)
        } else if self.package.is_none() {
            (0, 90)
        } else if self.variants.is_some() {
            (90, 99)
        } else {
            (20, 99)
        };
        let fraction = self.progress.fraction().unwrap_or(0.);
        self.percent = self
            .percent
            .max(start + (fraction * (end - start) as f32) as u8);
        self.percent
    }
}
fn model_name(path: &str) -> &str {
    path.rsplit('/')
        .next()
        .unwrap_or(path)
        .trim_end_matches(".vmdl_c")
}
impl Viewer {
    fn button(
        &mut self,
        ui: &mut Ui,
        host: Id,
        button: Id,
        game: Option<&Path>,
        source: impl FnOnce() -> Source,
    ) {
        if self
            .recent
            .as_ref()
            .is_some_and(|(_, v)| v.host == host && v.button == button)
        {
            self.visited = true;
        }
        if let Some(view) = self
            .active
            .as_mut()
            .filter(|v| v.host == host && v.button == button)
        {
            if view.loading.is_some() {
                let paused = view.progress.is_paused();
                let label = if paused { "Resume" } else { "Loading" };
                let percent = view.loading_percent();
                let response = ui
                    .button(format!("{label} {percent}%"))
                    .on_hover_text(if paused {
                        "Resume loading the preview"
                    } else {
                        "Click to cancel loading the preview"
                    });
                let cancel = response.clicked() && !paused;
                if response.clicked() && paused {
                    view.progress.resume();
                }
                response.context_menu(|ui| {
                    if !paused && view.progress.can_pause() && ui.button("Pause").clicked() {
                        view.progress.pause();
                        ui.close();
                    }
                    if ui.button("Cancel preview").clicked() {
                        view.progress.cancel();
                        ui.close();
                    }
                });
                if cancel || view.progress.cancelled() {
                    self.back();
                }
                ui.ctx().request_repaint_after(Duration::from_millis(100));
                return;
            }
            if let Some(error) = &view.error {
                ui.colored_label(crate::colors(ui).error, error);
                view.package_selector(ui);
                view.model_selector(ui);
                if view.loading.is_some() {
                    return;
                }
            } else if view.variant.is_none() && view.variants.is_some() {
                view.package_selector(ui);
                return;
            }
        }
        if !ui.button("Preview in 3D").clicked() {
            return;
        }
        let mut source = source();
        let revision = source.revision(game);
        if let Some((saved, mut view)) = self.recent.take()
            && view.host == host
            && view.button == button
            && revision.is_some()
            && revision == view.revision
        {
            if let Some((_, start)) = &mut view.motion {
                *start += saved.elapsed();
            }
            self.active = Some(view);
            self.visited = true;
            ui.ctx().request_discard("reopen skin preview");
            return;
        }
        let mut cache_key = None;
        if let Source::Online(row, _, None) = &source {
            let key = row.updated.map(|t| {
                (
                    row.origin.site,
                    row.origin.id.clone(),
                    row.origin.gamebanana,
                    row.origin.package.clone(),
                    t.timestamp(),
                )
            });
            if let Some((saved_key, _, archive)) = &self.cached
                && Some(saved_key) == key.as_ref()
            {
                source = Source::Downloaded(archive.clone());
            } else {
                self.cached = None;
                cache_key = key;
            }
        }
        let mut view = Open::start(source, host, button, game, ui.ctx());
        view.revision = revision;
        view.cache_key = cache_key;
        self.active = Some(view);
        self.visited = true;
        ui.ctx().request_repaint();
    }

    pub fn show_page(&mut self, ui: &mut Ui, host: Id) -> bool {
        let Some(view) = self.active.as_mut().filter(|v| v.host == host) else {
            return false;
        };
        self.visited = true;
        if ui.ctx().memory(|m| m.top_modal_layer().is_none())
            && !egui::Popup::is_any_open(ui.ctx())
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.back();
            ui.ctx().request_repaint();
            return false;
        }
        view.poll(ui.ctx());
        if let Some(archive) = &view.variants
            && let Some(key) = view.cache_key.take()
            && archive.fits_preview_cache()
        {
            self.cached = Some((key, Instant::now(), archive.clone()));
        }
        if !view.page_open && view.scene.is_some() && view.loading.is_none() {
            view.page_open = true;
            ui.ctx().request_discard("3D preview is ready");
        }
        if !view.page_open {
            return false;
        }
        if view.contents(ui) {
            self.back();
            ui.ctx().request_repaint();
        }
        true
    }

    pub fn back(&mut self) -> bool {
        let Some(mut view) = self.active.take() else {
            return false;
        };
        if view.page_open
            && view.loading.is_none()
            && view.revision.is_some()
            && view.error.is_none()
            && view.scene.is_some()
        {
            view.texture = None;
            view.backdrop = None;
            view.last = None;
            if view.package.as_ref().is_some_and(|p| p.paths.len() == 1) {
                view.package = None;
            } else if let Some(package) = view.package.as_mut().and_then(Arc::get_mut) {
                package.unload_index();
                view.reload_index = true;
            }
            self.recent = Some((Instant::now(), view));
        }
        true
    }

    pub fn showing(&self, host: Id) -> bool {
        self.active
            .as_ref()
            .is_some_and(|v| v.host == host && v.page_open)
    }

    pub fn finish_frame(&mut self, ctx: &Context) {
        if !std::mem::take(&mut self.visited) {
            self.active = None;
            self.recent = None;
        }
        if let Some((_, saved, _)) = &self.cached {
            let remaining = ARCHIVE_LIFETIME.saturating_sub(saved.elapsed());
            if remaining.is_zero() {
                self.cached = None;
            } else {
                ctx.request_repaint_after(remaining);
            }
        }
    }
}
