use super::{Player, audio};
use crate::{
    online::{Download, Listing, PreviewArchive},
    transfer::Progress,
    vpk::{self, Archive, Result},
};
use eframe::egui::{self, Ui};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread::{self, JoinHandle},
    time::Duration,
};

const VOLUME_SETTING: &str = "mod sound preview volume";

fn volume(ctx: &egui::Context) -> u8 {
    ctx.data_mut(|d| d.get_persisted::<u8>(egui::Id::new(VOLUME_SETTING)))
        .unwrap_or(100).min(100)
}

pub(crate) fn volume_slider(ui: &mut Ui) {
    let mut value = volume(ui.ctx());
    let previous = value;
    super::slider_input(ui, "preview volume input", &mut value, 0..=100, "%");
    if value != previous {
        ui.data_mut(|d| d.insert_persisted(egui::Id::new(VOLUME_SETTING), value));
    }
}

struct Clips {
    archive: Archive,
    keys: Vec<String>,
    titles: Vec<String>,
    // Decoders can outlive the panel if a user closes it during playback preparation.
    _files: Option<tempfile::TempDir>,
}

fn preview_title(key: &str) -> String {
    let path = key.trim_end_matches(".vsnd_c");
    let event = match path {
        "sounds/music/music_stinger_first_blood" => "First blood",
        "sounds/music/music_stinger_player_death" => "Player death music",
        "sounds/music/music_stinger_player_respawn" => "Player respawn music",
        "sounds/music/music_stinger_player_respawn_countdown" => "Respawn countdown",
        "sounds/music/music_stinger_rejuv_won" => "Rejuvenator secured",
        "sounds/gameplay/rejuv/rejuv_respawn_start_01" => "Rejuvenator respawn begins",
        "sounds/ui/shop_activate" => "Shop opens",
        "sounds/ui/shop_deactivate" => "Shop closes",
        "sounds/ui/ui_game_matchmake_find" => "Match search starts",
        "sounds/ui/ui_game_matchmake_made" => "Match found",
        "sounds/ui/ui_player_death_team" => "Teammate death notification",
        "sounds/ui/ui_player_death_opponent" => "Enemy death notification",
        _ => "",
    };
    if !event.is_empty() {
        return event.to_owned();
    }
    if let Some((base, number)) = path.rsplit_once('_')
        && let Ok(n) = number.parse::<u32>()
    {
        match base {
            "sounds/music/music_stinger_ks" => return format!("{n}-kill streak"),
            "sounds/ui/ui_hud_acquire_ap" => return format!("Ability point gained · Variant {n}"),
            "sounds/ui/ui_meepmop" => return format!("Action unavailable · Variant {n}"),
            "sounds/npc/tier1boss/guardian_tier1_activate" => return format!("Guardian activates · Variant {n}"),
            _ => {}
        }
    }
    let clip = super::catalog::Clip::new(key);
    let title = clip.title();
    if !clip.kind.ability.is_empty() {
        format!("{} · {} · {title}", clip.kind.hero, clip.kind.ability)
    } else if !clip.kind.hero.is_empty() {
        format!("{} · {title}", clip.kind.hero)
    } else {
        title
    }
}

impl Clips {
    fn scan(path: &Path, files: Option<tempfile::TempDir>) -> Result<Arc<Self>> {
        let mut entries = std::collections::BTreeMap::new();
        let mut duplicate = false;
        let mut archive = Archive::scan(path, |dir, name, ext, entry| {
            if ext.eq_ignore_ascii_case(b"vsnd_c") {
                duplicate |= entries
                    .insert(vpk::resource_name(dir, name, ext), entry)
                    .is_some();
            }
        })?;
        if duplicate {
            return Err("The VPK contains duplicate sound paths.".into());
        }
        let keys: Vec<_> = entries.keys().cloned().collect();
        let titles = keys.iter().map(|key| preview_title(key)).collect();
        archive.entries = entries;
        Ok(Arc::new(Self {
            archive,
            keys,
            titles,
            _files: files,
        }))
    }

    fn unpack(download: &Download, index: usize, progress: &Progress) -> Result<Arc<Self>> {
        let files = tempfile::tempdir()?;
        let path = download.unpack_to(index, progress, files.path())?;
        Self::scan(&path, Some(files))
    }
}

#[derive(Default)]
struct Contents {
    download: Option<Arc<Download>>,
    clips: Option<Arc<Clips>>,
}

pub(crate) struct Preview {
    progress: Progress,
    work: Option<JoinHandle<Result<Contents>>>,
    contents: Contents,
    player: Player,
    selected: Option<usize>,
    package: Option<usize>,
    filter: String,
    filtered: Vec<usize>,
    error: Option<String>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

impl Preview {
    pub(crate) fn open(row: Listing, local: Option<PathBuf>, packages: Vec<String>, shared: Option<PreviewArchive>) -> Self {
        let progress = Progress::default();
        let worker = progress.clone();
        let work = thread::spawn(move || {
            if let Some(path) = local {
                return Ok(Contents {
                    clips: Some(Clips::scan(&path, None)?),
                    download: None,
                });
            }
            let download = match shared {
                Some(shared) => shared.fetch(row, &worker)?,
                None => Download::fetch(row, &[], &worker)?,
            }.for_packages(&packages)?;
            if download.packages.len() == 1 {
                let clips = Clips::unpack(&download, 0, &worker)?;
                return Ok(Contents {
                    clips: Some(clips),
                    download: None,
                });
            }
            Ok(Contents {
                download: Some(Arc::new(download)),
                clips: None,
            })
        });
        Self {
            progress,
            work: Some(work),
            contents: Contents::default(),
            player: Player::default(),
            selected: None,
            package: None,
            filter: String::new(),
            filtered: Vec::new(),
            error: None,
        }
    }

    pub(crate) fn show(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.heading("Sound preview");
            if let Some(clips) = &self.contents.clips {
                ui.weak(format!(
                    "{} {}",
                    clips.keys.len(),
                    if clips.keys.len() == 1 {
                        "clip"
                    } else {
                        "clips"
                    }
                ));
            }
        });
        if self.work.as_ref().is_some_and(JoinHandle::is_finished) {
            match self
                .work
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err("Could not read the sound package.".into()))
            {
                Ok(contents) => {
                    self.filtered =
                        (0..contents.clips.as_ref().map_or(0, |c| c.keys.len())).collect();
                    self.contents = contents;
                }
                Err(error) => self.error = Some(error.to_string()),
            }
        }
        if self.work.is_some() {
            ui.horizontal_wrapped(|ui| {
                if !self.progress.show(ui) {
                    ui.spinner();
                    ui.label("Reading sounds…");
                }
            });
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            return;
        }
        if let Some(error) = &self.error {
            ui.colored_label(crate::colors(ui).error, error);
        }
        if let Some(download) = &self.contents.download {
            let mut package = None;
            crate::dropdown::Dropdown::from_id_salt("sound preview package")
                .selected_text(
                    self.package
                        .and_then(|i| download.packages.get(i))
                        .map(String::as_str)
                        .unwrap_or("Choose a VPK"),
                )
                .show_ui(ui, |ui| {
                    for (index, path) in download.packages.iter().enumerate() {
                        if ui
                            .selectable_label(self.package == Some(index), path)
                            .clicked()
                        {
                            package = Some(index);
                        }
                    }
                });
            if let Some(index) = package {
                self.package = Some(index);
                self.player = Player::default();
                self.selected = None;
                self.contents.clips = None;
                self.filter.clear();
                self.error = None;
                self.progress = Progress::default();
                let progress = self.progress.clone();
                let download = Arc::clone(download);
                self.work = Some(thread::spawn(move || {
                    let clips = Clips::unpack(&download, index, &progress)?;
                    Ok(Contents {
                        download: Some(download),
                        clips: Some(clips),
                    })
                }));
                return;
            }
        }
        let Some(clips) = &self.contents.clips else {
            return;
        };
        if clips.keys.is_empty() {
            ui.label("This VPK has no sound clips.");
            return;
        }
        self.player.poll(ui);
        let changed = crate::online_view::catalog_search(
            ui,
            ui.available_width(),
            &mut self.filter,
            "Search sounds",
        )
        .changed();
        if changed {
            let query = self.filter.trim().to_lowercase();
            self.filtered = clips
                .keys
                .iter()
                .enumerate()
                .filter(|(i, key)| {
                    key.to_lowercase().contains(&query)
                        || clips.titles[*i].to_lowercase().contains(&query)
                })
                .map(|(i, _)| i)
                .collect();
        }
        if self.filtered.is_empty() {
            ui.label("No matching sounds.");
        }
        let active = self.player.job.is_some() || self.player.playing.is_some();
        let list_height = (self.filtered.len() as f32 * (30. + ui.spacing().item_spacing.y))
            .min(224.)
            .min(ui.ctx().content_rect().height() * 0.4);
        crate::scroll::show_rows(
            egui::ScrollArea::vertical()
                .id_salt("packaged sounds")
                .auto_shrink([false, true])
                .min_scrolled_height(list_height)
                .max_height(list_height),
            ui,
            30.,
            self.filtered.len(),
            |ui, rows| {
                for row in rows {
                    let index = self.filtered[row];
                    let key = &clips.keys[index];
                    let playing = active && self.selected == Some(index);
                    ui.horizontal(|ui| {
                        let loading = self.player.job.is_some();
                        let caption = if playing && loading {
                            "Loading"
                        } else if playing {
                            "Stop"
                        } else {
                            "Play"
                        };
                        if ui
                            .add_enabled(
                                !loading,
                                egui::Button::new(caption).min_size(egui::vec2(64., 30.)),
                            )
                            .clicked()
                        {
                            self.player = Player::default();
                            self.selected = Some(index);
                            if !playing {
                                let clips = Arc::clone(clips);
                                let volume = volume(ui.ctx());
                                self.player.job = Some(thread::spawn(move || {
                                    audio::mod_clip(&clips.archive, &clips.keys[index], volume)
                                }));
                                ui.ctx().request_repaint();
                            }
                        }
                        ui.add(egui::Label::new(&clips.titles[index]).truncate())
                            .on_hover_text(key);
                    });
                }
            },
        );
        if let Some(error) = &self.player.error {
            ui.colored_label(crate::colors(ui).error, error);
        }
    }
}
