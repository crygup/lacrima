mod audio;
mod browser;
mod catalog;
pub(crate) mod mod_preview;
mod topics;
use browser::{Browser, Folder, Icons};
use catalog::{Catalog, Clip};

use crate::{
    App, colors, primary,
    vpk::{self, Archive, Result},
};
use eframe::egui::{self, Button, RichText, ScrollArea, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    thread::{JoinHandle, spawn},
    time::{Duration, Instant},
};
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

pub type Edits = BTreeMap<String, Edit>;

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
enum Source {
    #[default]
    Original,
    Game(String),
    File(PathBuf),
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    enabled: bool,
    volume: u16,
    pitch: i16,
    source: Source,
}
impl Default for Edit {
    fn default() -> Self {
        Self {
            enabled: true,
            volume: 100,
            pitch: 0,
            source: Source::Original,
        }
    }
}

const GAME_ARCHIVE: &str = "game/citadel/pak01_dir.vpk";

fn sound_slider(ui: &mut Ui, slider: egui::Slider<'_>, width: f32) -> egui::Response {
    let palette = colors(ui);
    ui.scope(|ui| {
        let spacing = ui.spacing_mut();
        spacing.slider_width = width.max(1.);
        spacing.slider_rail_height = 4.;
        spacing.interact_size.y = 16.;
        let visuals = ui.visuals_mut();
        visuals.selection.bg_fill = palette.accent;
        let widgets = &mut visuals.widgets;
        widgets.inactive.bg_fill = palette.muted;
        widgets.hovered.bg_fill = palette.text;
        widgets.active.bg_fill = palette.accent;
        for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active] {
            state.fg_stroke = egui::Stroke::NONE;
            state.expansion = 0.;
            state.corner_radius = 2.into();
        }
        ui.add(slider.show_value(false).trailing_fill(true)
            .handle_shape(egui::style::HandleShape::Circle))
    }).inner
}

fn slider_input<T>(ui: &mut Ui, key: &str, value: &mut T, range: std::ops::RangeInclusive<T>, unit: &str)
where
    T: egui::emath::Numeric + std::fmt::Display + std::str::FromStr,
{
    let width = ui.available_width() - 60. - ui.spacing().item_spacing.x - 16.;
    let slider = sound_slider(ui, egui::Slider::new(value, range.clone()), width);
    let id = ui.make_persistent_id(key);
    let draft = ui.data_mut(|data| data.remove_temp::<String>(id));
    let mut text = draft.filter(|_| !slider.changed() && ui.memory(|m| m.has_focus(id)))
        .unwrap_or_else(|| format!("{value}{unit}"));
    let field = crate::text_field(ui, [60., 28.], egui::TextEdit::singleline(&mut text)
        .id(id).horizontal_align(egui::Align::Center).vertical_align(egui::Align::Center)
        .char_limit(5));
    let input = text.trim();
    if field.changed()
        && let Ok(number) = input.strip_suffix(unit).unwrap_or(input).trim().parse::<T>()
        && range.contains(&number)
    {
        *value = number;
    }
    if field.has_focus() {
        ui.data_mut(|data| data.insert_temp(id, text));
    }
}

fn editor_slider_row(ui: &mut Ui, label: &str, control: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    let stacked = width < 290.;
    if stacked {
        ui.label(RichText::new(label).size(15.));
    }
    ui.horizontal(|ui| {
        if !stacked {
            let label_width = (width - 328.).max(122.) - ui.spacing().item_spacing.x;
            ui.allocate_ui_with_layout(vec2(label_width, 28.), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(label_width);
                ui.label(RichText::new(label).size(15.));
            });
        }
        control(ui);
    });
}

fn game_sound(path: &str) -> bool {
    path.starts_with("sounds/") && path.ends_with(".vsnd_c")
}

pub fn stage(install: &Path, addons: &Path, edits: &Edits, mute_chat: bool) -> Result<()> {
    let mut edits = std::borrow::Cow::Borrowed(edits);
    if mute_chat {
        // Valve chooses between six Chat.Wheel.Received clips. Keep explicit Sound Editor choices.
        for n in 1..=6 {
            edits.to_mut().entry(format!("sounds/ui/ui_chat_msg_received_{n:02}.vsnd_c"))
                .or_insert_with(|| Edit { enabled: false, ..Edit::default() });
        }
    }
    if edits.is_empty() {
        return Ok(());
    }
    // A launch needs only the edited clips and their replacements.
    let mut wanted: BTreeSet<&str> = edits.keys().map(String::as_str).collect();
    for edit in edits.values() {
        if let Source::Game(path) = &edit.source {
            wanted.insert(path);
        }
    }
    let mut entries = BTreeMap::new();
    let mut duplicate = false;
    let mut archive = Archive::scan(&install.join(GAME_ARCHIVE), |dir, name, ext, data| {
        if ext == b"vsnd_c" && dir.starts_with(b"sounds/") {
            let key = vpk::resource_name(dir, name, ext);
            if wanted.contains(key.as_str()) {
                duplicate |= entries.insert(key, data).is_some();
            }
        }
    })?;
    if duplicate {
        return Err("The game has more than one clip with the same path.".into());
    }
    archive.entries = entries;
    let sounds = edits
        .keys()
        .map(String::as_str)
        .filter(|key| game_sound(key) && archive.entries.contains_key(*key));
    vpk::write_sounds(&addons.join("pak03_dir.vpk"), sounds, |key| {
        audio::render(&archive, key, &edits[key]).map_err(|e| {
            format!("Could not edit {key}. {e} Reset or replace it in Sound Editor.").into()
        })
    })
}
// WinMM keeps the buffer pointer during asynchronous playback.
struct Playing {
    _wav: Vec<u8>,
    until: Instant,
}
impl Drop for Playing {
    fn drop(&mut self) {
        unsafe {
            PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
        }
    }
}
#[derive(Default)]
struct Player {
    job: Option<JoinHandle<Result<(Vec<u8>, f32)>>>,
    playing: Option<Playing>,
    error: Option<String>,
}
impl Player {
    fn poll(&mut self, ui: &Ui) {
        if self.job.as_ref().is_some_and(JoinHandle::is_finished) {
            let rendered = self
                .job
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err("Could not decode this sound.".into()));
            match rendered {
                Ok((wav, seconds)) => {
                    self.playing = Some(Playing {
                        until: Instant::now() + Duration::from_secs_f32(seconds),
                        _wav: wav,
                    });
                    let wav = &self.playing.as_ref().unwrap()._wav;
                    let ok = unsafe {
                        PlaySoundW(
                            wav.as_ptr().cast(),
                            std::ptr::null_mut(),
                            SND_NODEFAULT | SND_MEMORY | SND_ASYNC,
                        )
                    };
                    if ok == 0 {
                        self.playing = None;
                        self.error = Some("Windows could not play this sound.".into());
                    }
                }
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        if self
            .playing
            .as_ref()
            .is_some_and(|p| Instant::now() > p.until + Duration::from_millis(150))
        {
            self.playing = None;
        }
        let active = self.playing.is_some() || self.job.is_some();
        if active {
            ui.ctx().request_repaint_after(Duration::from_millis(35));
        }
    }

    fn preview(&mut self, ui: &mut Ui, catalog: &Arc<Catalog>, clip: &Clip, edit: &Edit) {
        self.poll(ui);
        let active = self.playing.is_some() || self.job.is_some();
        let caption = if active { "Stop" } else { "Preview" };
        let play = ui
            .add_enabled(
                edit.enabled && edit.volume > 0 || active,
                primary(ui, caption).min_size(vec2(98., 34.)),
            )
            .clicked();
        if active && play {
            *self = Self::default();
            return;
        }
        let original = *edit != Edit::default()
            && ui
                .add_sized([114., 34.], Button::new("Play original"))
                .clicked();
        if play || original {
            *self = Self::default();
            let (cat, key) = (Arc::clone(catalog), Arc::clone(&clip.path));
            let sound = if original {
                Edit::default()
            } else {
                edit.clone()
            };
            self.job = Some(spawn(move || {
                audio::preview(&cat.selected(&key, &sound), &key, &sound)
            }));
        }
        if self.job.is_some() {
            ui.spinner();
        } else if let Some(sound) = &self.playing {
            let n = sound
                .until
                .saturating_duration_since(Instant::now())
                .as_secs_f32()
                .ceil() as u32;
            ui.colored_label(colors(ui).muted, format!("{}:{:02}", n / 60, n % 60));
        }
    }
}

#[derive(Default)]
pub struct Editor {
    install: PathBuf,
    index_modified: Option<std::time::SystemTime>,
    check_index: bool,
    profile: String,
    catalog: Option<Result<Arc<Catalog>>>,
    loading: Option<JoinHandle<Result<Arc<Catalog>>>>,
    browser: Browser,
    icons: Icons,
    picker: Option<Browser>,
    player: Player,
    dragging: Option<Edit>,
}
impl Editor {
    pub fn navigate(&mut self, step: isize) -> bool {
        if self.browser.navigate(step) {
            self.stop_preview();
            true
        } else {
            false
        }
    }
    pub fn stop(&mut self) {
        if self.catalog.is_some() || self.loading.is_some() {
            self.stop_preview();
            self.catalog = None;
            self.loading = None;
            self.icons = Icons::default();
            self.browser.invalidate();
            self.check_index = true;
        }
    }

    fn stop_preview(&mut self) {
        self.player = Player::default();
        self.picker = None;
        self.dragging = None;
    }
    pub fn dirty(&self) -> bool {
        self.dragging.is_some() || self.picker.is_some()
    }

    fn catalog(&mut self, ui: &mut Ui, install: &Path) -> Option<Arc<Catalog>> {
        if self.check_index || self.install != install {
            // Steam can replace the stock VPK between visits to the editor.
            let modified = std::fs::metadata(install.join(GAME_ARCHIVE))
                .and_then(|m| m.modified())
                .ok();
            if self.install != install || self.index_modified != modified {
                *self = Self {
                    install: install.to_owned(),
                    index_modified: modified,
                    ..Default::default()
                };
            }
            self.check_index = false;
        }
        if self.catalog.is_none() {
            let worker = self.loading.get_or_insert_with(|| {
                let path = self.install.clone();
                spawn(move || Catalog::load(&path))
            });
            if !worker.is_finished() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Reading Deadlock sounds");
                });
                return None;
            }
            self.catalog = Some(
                self.loading
                    .take()
                    .unwrap()
                    .join()
                    .unwrap_or_else(|_| Err("Could not read game sounds.".into())),
            );
        }
        match self.catalog.as_ref().unwrap() {
            Ok(c) => Some(Arc::clone(c)),
            Err(e) => {
                ui.colored_label(colors(ui).error, e.to_string());
                if ui.button("Try again").clicked() {
                    self.catalog = None;
                }
                None
            }
        }
    }

    fn choose(&mut self, ui: &mut Ui, cat: &Arc<Catalog>, key: &str, edit: &mut Edit) {
        let Some(b) = &mut self.picker else {
            return;
        };
        let dialog = crate::profile_modal(ui.ctx(), "sound picker").show(ui.ctx(), |ui| {
            let screen = ui.ctx().content_rect().size() * 0.85;
            ui.set_width(screen.x.min(800.));
            ui.set_max_height(screen.y.min(680.));
            let close = ui
                .horizontal(|ui| {
                    ui.label(RichText::new("Choose a game sound").size(20.));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_sized([30., 30.], Button::new("×"))
                            .on_hover_text("Close")
                            .clicked()
                    })
                    .inner
                })
                .inner;
            ui.add_space(6.);
            let before = b.selected.clone();
            let reset = b.controls(ui, cat, None, &mut self.icons);
            ui.add_space(6.);
            let height = (ui.available_height() - 80.).max(55.);
            ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
                b.rows(ui, cat, None, &mut self.icons, reset)
            });
            if before != b.selected {
                self.player = Player::default();
            }
            if let Some(clip) = &b.selected {
                ui.separator();
                let mut pick = false;
                ui.horizontal_wrapped(|ui| {
                    pick = ui
                        .add_sized([116., 34.], Button::new("Use this sound"))
                        .clicked();
                    self.player.preview(ui, cat, clip, &Edit::default());
                });
                if let Some(err) = &self.player.error {
                    ui.colored_label(colors(ui).error, err);
                }
                if pick {
                    edit.source = if &*clip.path == key {
                        Source::Original
                    } else {
                        Source::Game(clip.path.to_string())
                    };
                    return true;
                }
            }
            close
        });
        if dialog.inner || dialog.should_close() {
            self.stop_preview();
        }
    }

    fn details(&mut self, ui: &mut Ui, cat: &Arc<Catalog>, clip: &Clip, edit: &mut Edit) {
        let p = colors(ui);
        ui.spacing_mut().item_spacing = vec2(8., 10.);
        ui.colored_label(p.accent, clip.label());
        ui.add(egui::Label::new(crate::title(&clip.title(), 23.)).wrap())
            .on_hover_text(clip.path.as_ref());
        if cat.index(&clip.path).is_none() {
            ui.label("Deadlock no longer includes this sound. This edit has no effect.");
            if ui.button("Reset sound").clicked() {
                *edit = Edit::default();
            }
            return;
        }
        ui.separator();
        crate::settings::compact_switch(ui, "Play in game", &mut edit.enabled);
        ui.push_id(&clip.path, |ui| {
            editor_slider_row(ui, "Volume", |ui| {
                slider_input(ui, "volume", &mut edit.volume, 0..=200, "%");
            });
            editor_slider_row(ui, "Pitch (semitones)", |ui| {
                slider_input(ui, "pitch", &mut edit.pitch, -12..=12, "");
            });
        });
        ui.colored_label(p.muted, "Pitch also changes playback speed.");
        if clip.kind.group == "Voice lines" {
            ui.colored_label(p.muted, "Edited voice lines lose their lip sync.");
        }
        ui.separator();
        ui.label(RichText::new("Sound source").size(16.));
        match &edit.source {
            Source::Original => {
                ui.colored_label(p.muted, "Original game sound");
            }
            Source::Game(key) => {
                let s = Clip::new(key);
                ui.colored_label(p.muted, format!("{}  ·  {}", s.label(), s.title()))
                    .on_hover_text(key);
            }
            Source::File(path) => {
                ui.colored_label(
                    p.muted,
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .as_ref(),
                )
                .on_hover_text(path.display().to_string());
                ui.colored_label(p.muted, "Keep this file in its current folder.");
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_sized([105., 32.], Button::new("Game sound"))
                .clicked()
            {
                self.player = Player::default();
                self.picker = Some(Browser::default());
            }
            if ui
                .add_sized([95., 32.], Button::new("Audio file"))
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Audio", &["wav", "mp3", "ogg", "flac"])
                    .pick_file()
            {
                edit.source = Source::File(path);
            }
            if edit.source != Source::Original
                && ui
                    .add_sized([100., 32.], Button::new("Use original"))
                    .clicked()
            {
                edit.source = Source::Original;
            }
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if self.picker.is_none() {
                self.player.preview(ui, cat, clip, edit);
            }
            if ui
                .add_enabled(
                    *edit != Edit::default(),
                    Button::new("Reset sound").min_size(vec2(105., 34.)),
                )
                .clicked()
            {
                *edit = Edit::default();
            }
        });
        if self.picker.is_none()
            && let Some(err) = &self.player.error
        {
            ui.colored_label(p.error, err);
        }
    }
}

impl App {
    pub fn sound_view(&mut self, ui: &mut Ui, busy: bool) {
        ui.add_space(12.);
        let Some(install) = &self.library.install else {
            ui.label("Choose your Deadlock folder in Settings to browse game sounds.");
            if ui.button("Open Settings").clicked() {
                self.page = crate::Page::Settings;
            }
            return;
        };
        let view = &mut self.sound;
        let Some(cat) = view.catalog(ui, install) else {
            return;
        };
        let profile = self.library.profile();
        if view.profile != profile.name {
            view.stop_preview();
            view.profile = profile.name.clone();
            view.browser.invalidate();
        }
        let edits = &profile.sounds;
        let p = colors(ui);
        let before = view.browser.selected.clone();
        let reset = view
            .browser
            .controls(ui, &cat, Some(edits), &mut view.icons);
        ui.add_space(8.);
        if view.browser.browsing() {
            if before != view.browser.selected {
                view.stop_preview();
            }
            view.browser
                .rows(ui, &cat, Some(edits), &mut view.icons, reset);
            return;
        }
        let mut left = ui.available_rect_before_wrap();
        let mut right = left;
        if left.width() >= 440. {
            left.set_width(((left.width() - 16.) * 0.53).min(left.width() - 280.));
            right.set_left(left.right() + 16.);
        } else {
            left.set_height(left.height() * 0.36);
            right.set_top(left.bottom() + 10.);
        }
        let mut list = ui.new_child(egui::UiBuilder::new().id_salt("clips").max_rect(left));
        view.browser
            .rows(&mut list, &cat, Some(edits), &mut view.icons, reset);
        if before != view.browser.selected {
            view.stop_preview();
        }
        let Some(clip) = view.browser.selected.clone() else {
            return;
        };
        let saved = edits.get(clip.path.as_ref()).cloned().unwrap_or_default();
        let mut edit = view.dragging.take().unwrap_or_else(|| saved.clone());
        let mut detail = ui.new_child(egui::UiBuilder::new().id_salt("edit clip").max_rect(right));
        if busy {
            detail.disable();
        }
        crate::scroll::show(ScrollArea::vertical()
            .id_salt("clip controls"), &mut detail, |ui| {
                egui::Frame::new()
                    .fill(p.panel)
                    .corner_radius(6)
                    .inner_margin(18)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        view.details(ui, &cat, &clip, &mut edit);
                    });
            });
        view.choose(ui, &cat, &clip.path, &mut edit);
        if edit == saved || busy {
            return;
        }
        view.player = Player::default();
        if ui.input(|i| i.pointer.primary_down()) {
            view.dragging = Some(edit);
            return;
        }
        if edit.source != saved.source && matches!(edit.source, Source::File(_)) {
            let test = Edit {
                enabled: true,
                volume: 100,
                ..edit.clone()
            };
            if let Err(e) = audio::render(&cat.selected(&clip.path, &test), &clip.path, &test) {
                view.player.error = Some(e.to_string());
                return;
            }
        }
        let mut next = self.library.clone();
        let edits = &mut next.profiles[next.active].sounds;
        if edit == Edit::default() {
            edits.remove(clip.path.as_ref());
        } else {
            edits.insert(clip.path.to_string(), edit);
        }
        if view.browser.folder == Folder::Edited {
            view.browser.invalidate();
        }
        self.select_profile(next);
    }
}
