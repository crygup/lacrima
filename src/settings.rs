#[path = "autoexec_catalog.rs"]
mod autoexec_catalog;

use crate::{App, NameAction, ProfileName, ShareDialog, colors, deadlock, profile};
use eframe::egui::{self, Align, Button, FontId, Layout, Rect, RichText, Sense, Stroke, Ui, Vec2};

const BUTTON_WIDTH: f32 = 160.0;
const BUTTON_HEIGHT: f32 = 38.0;
const ACTION_WIDTH: f32 = 2.0 * BUTTON_WIDTH + 8.0;
const ROW_HEIGHT: f32 = 70.0;

impl App {
    pub(super) fn help_view(&mut self, ui: &mut Ui, busy: bool) {
        use crate::Page;
        ui.add_space(12.0);
        crate::scroll::show(egui::ScrollArea::vertical().id_salt("help"), ui, |ui| {
            ui.set_max_width(ui.available_width().min(940.0));
            ui.spacing_mut().item_spacing.y = 2.0;
            section(ui, "Getting started");
            if actions(ui, "Find a mod", "Browse mods for the current profile.",
                &[("Online Mods", true)]).is_some() {
                self.page = Page::OnlineMods;
            }
            if actions(ui, "Import from another manager", "Preview profiles and mods before you copy them.",
                &[("Choose source", !busy)]).is_some() {
                self.migration = Some(Default::default());
            }
            section(ui, "Troubleshooting");
            if actions(ui, "Check installed mods", "Review file conflicts, missing mods and updates.",
                &[("Review mods", true)]).is_some() {
                self.page = Page::InstalledMods;
                self.review.open();
            }
            if actions(ui, "Deadlock installation", "Detect the game or choose its folder.",
                &[("Settings", true)]).is_some() {
                self.page = Page::Settings;
            }
            help_faq(ui);
            ui.add_space(14.0);
            section(ui, "Support");
            if actions(ui, "Discord server", "Ask for help or report a bug.",
                &[("Join Discord", true)]).is_some() {
                ui.ctx().open_url(egui::OpenUrl::new_tab("https://discord.gg/rM9u4MRFBE"));
            }
            if actions(ui, "Support crygup", "Open Ko-fi in your browser.",
                &[("Support on Ko-fi", true)]).is_some() {
                ui.ctx().open_url(egui::OpenUrl::new_tab("https://ko-fi.com/crygup"));
            }
        });
    }

    fn theme_view(&mut self, ui: &mut Ui) {
        let mut row = action_group(ui, "Theme", "System follows Windows.", BUTTON_WIDTH);
        let mut theme = self.library.appearance();
        crate::dropdown::Dropdown::from_id_salt("theme")
            .width(BUTTON_WIDTH)
            .height(320.)
            .selected_text(theme.label())
            .show_ui(&mut row, |ui| {
                for value in crate::cloud::Theme::ALL {
                    ui.selectable_value(&mut theme, value, value.label());
                }
            });
        if theme != self.library.appearance() {
            let mut next = self.library.clone();
            next.set_appearance(theme);
            self.select_profile(next);
            crate::theme::apply(ui.ctx(), &self.library);
        }
    }

    fn performance_view(&mut self, ui: &mut Ui) {
        use crate::performance::{PARTICLE_LIGHTS, Preset};
        self.presets.update();
        let profile = self.library.profile();
        let preset = &profile.graphics.preset;
        let open_id = ui.id().with("graphics details");
        let mut open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
        let detail = format!("Next modded launch · {}", profile.name);
        let mut row = action_group(ui, "Performance preset", &detail, ACTION_WIDTH);
        let mut choice = None;
        let picker = crate::dropdown::Dropdown::from_id_salt("graphics preset")
            .width(BUTTON_WIDTH)
            .truncate()
            .height((ui.ctx().content_rect().height() * 0.6).min(370.0))
            .selected_text(preset.label())
            .show_ui(&mut row, |ui| {
                ui.set_min_width(202.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                for item in [Preset::Off, Preset::Balanced, Preset::Performance] {
                    if ui.selectable_label(*preset == item, item.label()).clicked() {
                        choice = Some(item);
                    }
                }
                ui.separator();
                ui.label(RichText::new("Community presets").color(colors(ui).accent));
                if self.presets.offline {
                    ui.label("Offline · Using saved presets");
                }
                for entry in &self.presets.entries {
                    let current = matches!(preset, Preset::Community(p) if p.id == entry.id);
                    let updated = matches!(preset, Preset::Community(p) if current && p != entry);
                    let label = if updated && self.presets.fetched {
                        format!("{} (updated)", entry.name)
                    } else {
                        entry.name.clone()
                    };
                    ui.push_id(&entry.id, |ui| {
                        if ui
                            .selectable_label(current, label)
                            .on_hover_text(format!(
                                "Adapted from {}.\n{}",
                                entry.credit, entry.description
                            ))
                            .clicked()
                        {
                            choice = Some(Preset::Community(entry.clone()));
                        }
                    });
                }
            });
        if picker.response.clicked() {
            self.presets.refresh(ui.ctx());
        }
        if let Some(selected) = choice
            && &selected != preset
        {
            if matches!(selected, Preset::Community(_)) {
                open = true;
                ui.data_mut(|d| d.insert_temp(open_id, true));
            }
            let mut next = self.library.clone();
            next.profiles[next.active].graphics.choose(selected);
            self.select_profile(next);
        }
        let button = if open { "Hide changes" } else { "Show changes" };
        if row
            .add(
                Button::new(button)
                    .min_size(Vec2::new(BUTTON_WIDTH, BUTTON_HEIGHT))
                    .corner_radius(6),
            )
            .clicked()
        {
            open = !open;
            ui.data_mut(|d| d.insert_temp(open_id, open));
        }
        if !open {
            return;
        }
        let graphics = &self.library.profile().graphics;
        let mut toggled = None;
        ui.indent("graphics changes", |ui| {
            if let Preset::Community(entry) = &graphics.preset {
                if !entry.valid() {
                    ui.label("Invalid preset. Choose Off or another preset.");
                    return;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("Adapted from {}", entry.credit));
                    ui.hyperlink_to("Source", &entry.source);
                });
                ui.label(&entry.description);
                ui.add_space(6.0);
            }
            let help = if graphics.preset == Preset::Off {
                "No graphics changes. Choose a preset to see the settings."
            } else {
                "Turn off a switch to keep your game setting. Deadlock may ignore some of these values."
            };
            ui.label(RichText::new(help).color(colors(ui).muted));
            for (key, label, value) in graphics.preset.changes() {
                let enabled = graphics.enabled(key);
                let amount = match value {
                    _ if !enabled => "Game setting",
                    "512" => "512 px",
                    "256" => "256 px",
                    "0.75" => "75%",
                    "0.5" => "50%",
                    "false" | "true" => "Apply change",
                    _ => value,
                };
                let detail = format!("{amount} · {key}");
                if key == PARTICLE_LIGHTS {
                    ui.add_space(8.0);
                    ui.label(RichText::new("Optional · Some ability effects may look dimmer.").color(colors(ui).muted));
                }
                if switch(ui, label, &detail, enabled) { toggled = Some(key); }
            }
        });
        if let Some(key) = toggled {
            let mut next = self.library.clone();
            next.profiles[next.active].graphics.toggle(key);
            self.select_profile(next);
        }
    }

    pub(super) fn autoexec_view(&mut self, ui: &mut Ui, busy: bool) {
        let current = self.library.active;
        let profile = self.library.profile();
        let name = profile.name.clone();
        let id = egui::Id::new(("autoexec draft", &name));
        let saved = profile.autoexec.clone();
        let mut draft = ui
            .data_mut(|d| d.remove_temp::<deadlock::Autoexec>(id))
            .unwrap_or_else(|| saved.clone());
        let copy_id = id.with("copy");
        let mut target = ui.data_mut(|d| d.remove_temp::<usize>(copy_id));
        if busy {
            ui.disable();
        }
        let dirty = saved != draft;
        egui::TopBottomPanel::bottom(id.with("actions"))
            .frame(egui::Frame::NONE.inner_margin(egui::Margin { top: 8, ..Default::default() }))
            .show_separator_line(false)
            .show_inside(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(dirty, crate::primary(ui, "Save")).clicked() {
                        let mut next = self.library.clone();
                        next.profiles[current].autoexec = draft.clone();
                        self.select_profile(next);
                    }
                    if ui
                        .add_enabled(dirty, egui::Button::new("Discard changes"))
                        .clicked()
                    {
                        draft = saved.clone();
                    }
                    if ui
                        .add_enabled(
                            !dirty && self.library.profiles.len() > 1,
                            egui::Button::new("Copy to another profile"),
                        )
                        .on_disabled_hover_text(if dirty {
                            "Save your changes first."
                        } else {
                            "Create a second profile first."
                        })
                        .clicked()
                    {
                        target = Some(usize::MAX);
                    }
                    if dirty {
                        ui.weak("Unsaved");
                    }
                });
            });
        let viewport_height = ui.available_height();
        crate::scroll::show(egui::ScrollArea::vertical()
            .id_salt(id.with("scroll"))
            .auto_shrink([false, false])
            , ui, |ui| {
                let top = ui.cursor().top();
                ui.add_space(10.);
                ui.scope(|ui| {
                    ui.set_max_width(ui.available_width().min(520.));
                    compact_switch(ui, "Enabled", &mut draft.enabled);
                    ui.add_enabled_ui(draft.enabled, |ui| {
                        compact_switch(ui, "Enabled for vanilla launches", &mut draft.vanilla);
                    });
                });
                ui.separator();
                ui.scope(|ui| {
                    ui.visuals_mut().indent_has_left_vline = false;
                    autoexec_catalog::show(ui, id, &mut draft.commands);
                });
                let height = (viewport_height - (ui.cursor().top() - top)).max(88.);
                crate::text_field(
                    ui,
                    [ui.available_width(), height],
                    egui::TextEdit::multiline(&mut draft.commands)
                        .id(id.with("commands"))
                        .font(egui::TextStyle::Monospace)
                        .margin(12)
                        .hint_text(RichText::new("fps_max 144").color(colors(ui).muted.gamma_multiply(0.55)))
                        .char_limit(16_384),
                );
            });
        if draft != self.library.profile().autoexec {
            ui.data_mut(|d| d.insert_temp(id, draft));
        }
        let Some(mut to) = target else { return };
        let dialog = crate::profile_modal(ui.ctx(), "copy autoexec").show(ui.ctx(), |ui| {
            crate::profile_modal_size(ui);
            ui.heading("Copy Autoexec");
            ui.label(format!(
                "Copy commands and both launch switches from {name}."
            ));
            crate::scroll::show(egui::ScrollArea::vertical()
                .max_height((ui.ctx().content_rect().height() - 285.).clamp(72., 300.))
                , ui, |ui| {
                    for (i, p) in self
                        .library
                        .profiles
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != current)
                    {
                        ui.selectable_value(
                            &mut to,
                            i,
                            format!("{}  ·  {}", p.name, autoexec_summary(&p.autoexec)),
                        );
                    }
                });
            let destination = self.library.profiles.get(to).filter(|_| to != current);
            let overwrite = destination.is_some_and(|p| !p.autoexec.is_default());
            let unsaved = destination.is_some_and(|p| {
                ui.data(|d| {
                    d.get_temp::<deadlock::Autoexec>(egui::Id::new(("autoexec draft", &p.name)))
                        .is_some()
                })
            });
            if unsaved {
                ui.weak("Save or discard the edits in that profile first.");
            } else if overwrite {
                ui.label(format!(
                    "This replaces the Autoexec in {}.",
                    destination.unwrap().name
                ));
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    ui.close();
                }
                ui.add_enabled(
                    destination.is_some() && !busy && !unsaved,
                    crate::primary(ui, if overwrite {
                        "Overwrite Autoexec"
                    } else {
                        "Copy Autoexec"
                    }),
                )
                .clicked()
            })
            .inner
        });
        if dialog.inner {
            let mut next = self.library.clone();
            next.profiles[to].autoexec = saved;
            self.select_profile(next);
            if self.notice.is_none() {
                self.notice = Some(crate::Notice::new(
                    format!("Copied Autoexec to {}.", self.library.profiles[to].name),
                    false,
                ));

            }
        } else if !dialog.should_close() {
            ui.data_mut(|d| d.insert_temp(copy_id, to));
        }
    }

    pub(super) fn settings_view(&mut self, ui: &mut Ui, busy: bool) {
        ui.add_space(12.0);
        let changed = crate::online_view::catalog_search(ui, ui.available_width(), &mut self.settings_query, "Search settings").changed();
        let mut filter = SettingsFilter::new(&self.settings_query);
        ui.add_space(10.);
        ui.spacing_mut().scroll.floating = false;
        let mut scroll = egui::ScrollArea::vertical().id_salt("settings rows").auto_shrink([false, false]);
        if changed { scroll = scroll.vertical_scroll_offset(0.); }
        crate::scroll::show(scroll, ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add_enabled_ui(!busy, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.style_mut().text_styles.insert(egui::TextStyle::Button, FontId::proportional(15.0));
                    if filter.row(ui, "App", "Deadlock installation folder choose detect Steam") {
                        let path = self
                            .library
                            .install
                            .as_ref()
                            .map(|p| p.to_string_lossy().replace('/', "\\"))
                            .unwrap_or_else(|| "No folder selected".into());
                        match actions(
                            ui,
                            "Deadlock installation",
                            &path,
                            &[("Choose folder", true), ("Detect from Steam", true)],
                        ) {
                            Some(0) => {
                                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                                    self.save_install(path);
                                }
                            }
                            Some(1) => {
                                self.steam = deadlock::steam_root();
                                match self.steam.as_deref().and_then(deadlock::detect) {
                                    Some(path) => self.save_install(path),
                                    None => self.notice = Some(crate::Notice::new(
                                        "Steam could not find Deadlock. Choose the folder manually."
                                            .into(),
                                        true,
                                    )),
                                }
                            }
                            _ => {}
                        }
                    }
                    if filter.row(ui, "App", "Theme appearance color system default Windows dark light") {
                        self.theme_view(ui);
                    }
                    if filter.row(ui, "App", "Auto updates check for updates update and reopen Lacrima") {
                        let mut row = action_group(ui, "Auto updates", "Update and reopen Lacrima.", BUTTON_WIDTH + 52.0);
                        let (_, track) = row.allocate_space(Vec2::new(44.0, BUTTON_HEIGHT));
                        if toggle(&row, track, "Auto updates", self.library.auto_update_app, Vec2::new(44.0, 24.0)).clicked() {
                            let mut next = self.library.clone();
                            next.auto_update_app = !next.auto_update_app;
                            self.select_profile(next);
                            if self.library.auto_update_app && self.app_update.can_check() {
                                self.app_update.check(ui.ctx(), true);
                            }
                        }
                        if row.add_enabled(self.app_update.can_check(),
                            Button::new("Check for updates").min_size(Vec2::new(BUTTON_WIDTH, BUTTON_HEIGHT))).clicked() {
                            self.app_update.check(ui.ctx(), true);
                        }
                    }
                    if filter.row(ui, "App", "Performance preset graphics show changes") {
                        self.performance_view(ui);
                    }
                    if filter.row(ui, "Account", "Steam sign in sign out refresh sync delete cloud data") {
                        self.account.settings(ui);
                    }
                    self.tracking.settings(ui, &self.root, self.account.tracking_account(), &mut filter);
                    if filter.row(ui, "Mods", "Sound preview volume clips playback") {
                        let controls = ACTION_WIDTH.min(ui.available_width());
                        let mut row = action_group(ui, "Sound preview volume",
                            "Set the volume for clips in Preview sounds.", controls);
                        crate::sound::mod_preview::volume_slider(&mut row);
                    }
                    if filter.row(ui, "Mods", "Hide NSFW mods filter mature content online") {
                        if switch(
                            ui,
                            "Hide NSFW mods",
                            "Filter mature content from Online Mods.",
                            self.library.hide_nsfw,
                        ) {
                            let mut next = self.library.clone();
                            next.hide_nsfw = !next.hide_nsfw;
                            self.select_profile(next);
                        }
                    }
                    if filter.row(ui, "Mods", "Hide crygup's mods tab online") {
                        if switch(
                            ui,
                            "Hide crygup's mods",
                            "Hide the crygup's mods tab in Online Mods.",
                            self.library.hide_crygup_tab,
                        ) {
                            let mut next = self.library.clone();
                            next.hide_crygup_tab = !next.hide_crygup_tab;
                            self.select_profile(next);
                        }
                    }
                    if filter.row(ui, "Mods", "Installed mods enable all disable all") {
                        let current = self.library.profile();
                        let total = current.mods.iter().filter(|item| item.available()).count();
                        let count = current.mods.iter().filter(|item| item.enabled && item.available()).count();
                        let summary = format!("{count} of {total} enabled in {}", current.name);
                        if let Some(index) = actions(
                            ui,
                            "Installed mods",
                            &summary,
                            &[("Enable all", count < total), ("Disable all", count > 0)],
                        ) {
                            let mut next = self.library.clone();
                            for item in next.mods_mut().iter_mut().filter(|item| item.available()) {
                                item.enabled = index == 0;
                            }
                            self.select_profile(next);
                        }
                    }
                    if deadlock::missing_bundle(self.library.profile()) && filter.row(ui, "Mods", "Bundled mods reinstall missing restore") {
                        if actions(
                                ui,
                                "Bundled mods",
                                "Reinstall missing bundled mods.",
                                &[("Restore", true)],
                            )
                            .is_some()
                            && let Err(e) = deadlock::install_bundles(&self.root, &mut self.library)
                        {
                            self.notice = Some(crate::Notice::new(e.to_string(), true));
                        }
                    }
                    if filter.row(ui, "Profiles", "Current profile change rename duplicate") {
                        let current = &self.library.profile().name;
                        match actions(
                            ui,
                            "Current profile",
                            current,
                            &[("Change", true), ("Rename", true), ("Duplicate", true)],
                        ) {
                            Some(0) => {
                                self.open_picker = true;
                                ui.ctx().request_repaint();
                            }
                            Some(index) => {
                                let (action, name) = if index == 1 {
                                    (NameAction::Rename, current.clone())
                                } else {
                                    (
                                        NameAction::Duplicate,
                                        profile::unique_name(&self.library, current),
                                    )
                                };
                                self.profile_name = Some(ProfileName {
                                    action,
                                    index: self.library.active,
                                    name,
                                });
                            }
                            None => {}
                        }
                    }
                    if filter.row(ui, "Profiles", "Export profile share as code file") {
                        match actions(
                            ui,
                            "Export profile",
                            "Codes expire after 24 hours.",
                            &[("As code", true), ("As file", true)],
                        ) {
                            Some(0) => self.share_dialog = Some(ShareDialog::Export(false)),
                            Some(1) => self.share_dialog = Some(ShareDialog::File(true)),
                            _ => {}
                        }
                    }
                    if filter.row(ui, "Profiles", "Import profile from code file add new") {
                        match actions(
                            ui,
                            "Import profile",
                            "Add a new profile.",
                            &[("From code", true), ("From file", true)],
                        ) {
                            Some(0) => {
                                self.share_dialog = Some(ShareDialog::Import(String::new(), None))
                            }
                            Some(1) => self.transfer_profile(ui.ctx(), None),
                            _ => {}
                        }
                    }
                    if filter.row(ui, "Profiles", "Import from another manager copy profiles mods choose source") {
                        if actions(
                            ui,
                            "Import from another manager",
                            "Copy profiles and mods from other mod managers.",
                            &[("Choose source", true)],
                        )
                        .is_some()
                        {
                            self.migration = Some(Default::default());
                        }
                    }
                    if filter.row(ui, "Uninstall", "Uninstall the app remove local data from this PC") {
                        if actions(ui, "Uninstall the app", "Remove the app and its data from this PC.", &[("Uninstall", true)]).is_some()
                            && crate::uninstall::confirm(&self.root)
                        {
                            self.tracking.stop_full_history();
                            match crate::uninstall::schedule(&self.root, self.library.install.as_deref()) {
                                Ok(()) => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close),
                                Err(error) => self.notice = Some(crate::Notice::new(error.to_string(), true)),
                            }
                        }
                    }
                    if filter.row(ui, "Other", "Track full game history while Lacrima is open background save games we missed") {
                        self.tracking.full_history_setting(ui, &self.root, self.account.tracking_account());
                    }
                    if filter.row(ui, "Other", concat!("Version Source GitHub repository commit ", env!("LACRIMA_BUILD_VERSION"))) {
                        version_row(ui);
                    }
                    if filter.last_section.is_none() {
                        ui.weak("No matching settings.");
                    }
                });
            });
    }
}

fn help_faq(ui: &mut Ui) {
    const QUESTIONS: &[(&str, &str)] = &[
        (
            "How do I play without mods?",
            "You can launch directly through steam or click the arrow next to Start modded to start vanilla Deadlock",
        ),
        (
            "How do I bring my mods over from another manager?",
            "Use the Choose source button under Import from another manager. Select your old manager and its data folder. Review the profiles and mods before you import them.",
        ),
        (
            "How do I use a community modpack?",
            "Open Modpacks, select a pack in Browse, then choose Get Modpack. Choose Install into profile to add its mods to your current profile, or Launch with these mods to use the pack for one session.",
        ),
        (
            "How can I report a modpack?",
            "You can report a mod in the Lacrima Discord",
        ),
        (
            "How do I share a profile?",
            "Open Settings and find Export profile. Choose As code to share it for 24 hours, or As file to keep a copy.",
        ),
        (
            "What does Possible conflict mean?",
            "Two enabled mods replace the same file. In Installed Mods, choose Reorder mods and move the one you want above the other. Save the order and restart Deadlock. If the mods still conflict, disable one.",
        ),
        (
            "What does Repair change?",
            "Repair compares the files a mod changes with the current game files. When it can merge a game update with the mod’s changes, it saves a separate copy for modded launches. If the mod still fails, choose Undo Repair to use the original.",
        ),
    ];
    section(ui, "FAQ");
    let id = ui.id().with("help question");
    let mut open = ui.data(|d| d.get_temp::<usize>(id));
    for (index, &(question, answer)) in QUESTIONS.iter().enumerate() {
        let p = colors(ui);
        let width = ui.available_width();
        let question_text = ui.painter().layout(
            question.to_owned(),
            FontId::proportional(16.),
            p.text,
            (width - 56.).max(1.),
        );
        let (row, response) = ui.allocate_exact_size(
            Vec2::new(width, (question_text.size().y + 18.).max(42.)),
            Sense::click(),
        );
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            open = if open == Some(index) {
                None
            } else {
                Some(index)
            };
            ui.data_mut(|d| {
                if let Some(i) = open {
                    d.insert_temp(id, i);
                } else {
                    d.remove::<usize>(id);
                }
            });
        }
        let expanded = open == Some(index);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, expanded, question)
        });
        let fill = if response.hovered() || response.has_focus() {
            p.hover
        } else {
            p.panel
        };
        ui.painter().rect_filled(row, 5, fill);
        ui.painter().galley(
            egui::pos2(
                row.left() + 14.,
                row.center().y - question_text.size().y * 0.5,
            ),
            question_text,
            p.text,
        );
        let tip = row.right_center() - Vec2::new(17., 0.);
        let points = if expanded {
            [Vec2::new(-4., 2.), Vec2::new(0., -2.), Vec2::new(4., 2.)]
        } else {
            [Vec2::new(-4., -2.), Vec2::new(0., 2.), Vec2::new(4., -2.)]
        };
        for segment in points.windows(2) {
            ui.painter().line_segment(
                [tip + segment[0], tip + segment[1]],
                Stroke::new(1.5_f32, p.muted),
            );
        }
        if expanded {
            let answer_text = ui.painter().layout(
                answer.to_owned(), FontId::proportional(15.), p.text, (row.width() - 28.).max(1.),
            );
            let (answer_row, answer_response) = ui.allocate_exact_size(
                Vec2::new(row.width(), answer_text.size().y + 20.), Sense::hover(),
            );
            ui.painter().rect_filled(answer_row, 3, p.side);
            ui.painter().galley(answer_row.min + Vec2::new(14., 10.), answer_text, p.text);
            answer_response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, answer));
        }
        ui.add_space(3.);
    }
}

const SOURCE_URL: &str = "https://github.com/crygup/lacrima";

fn version_row(ui: &mut Ui) {
    let version = env!("LACRIMA_BUILD_VERSION");
    if actions(ui, "Version", version, &[("Source", true)]).is_some() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(SOURCE_URL));
    }
}

pub(crate) struct SettingsFilter {
    words: Vec<String>,
    last_section: Option<&'static str>,
}

impl SettingsFilter {
    fn new(query: &str) -> Self {
        Self { words: query.split_whitespace().map(str::to_lowercase).collect(), last_section: None }
    }

    fn matches(&self, group: &str, terms: &str) -> bool {
        if self.words.is_empty() { return true; }
        let text = format!("{group} {terms}").to_lowercase();
        self.words.iter().all(|word| text.contains(word))
    }

    pub(crate) fn row(&mut self, ui: &mut Ui, group: &'static str, terms: &str) -> bool {
        if !self.matches(group, terms) { return false; }
        if self.last_section != Some(group) {
            if self.last_section.is_some() { ui.add_space(18.); }
            section(ui, group);
            self.last_section = Some(group);
        }
        true
    }
}

pub(crate) fn section(ui: &mut Ui, title: &str) {
    let p = colors(ui);
    ui.horizontal(|ui| {
        let heading = ui.label(RichText::new(title).size(20.0).strong().color(p.accent));
        ui.painter().hline(
            heading.rect.right() + 14.0..=ui.max_rect().right(),
            heading.rect.center().y,
            Stroke::new(1.0_f32, p.line),
        );
    });
    ui.add_space(5.0);
}

fn labels(ui: &Ui, rect: Rect, title: &str, detail: &str) {
    let p = colors(ui);
    let title_y = if detail.is_empty() { 0.0 } else { -11.5 };
    for (text, y, size, color) in [(title, title_y, 17.0, p.text), (detail, 12.5, 14.5, p.muted)] {
        if text.is_empty() { continue; }
        let mut job = egui::text::LayoutJob::simple_singleline(
            text.into(),
            FontId::proportional(size),
            color,
        );
        job.wrap.max_width = rect.width();
        job.wrap.max_rows = 1;
        let galley = ui.painter().layout_job(job);
        let pos = egui::pos2(rect.left(), rect.center().y + y - galley.size().y * 0.5);
        if galley.elided {
            ui.interact(
                Rect::from_min_size(pos, galley.size()),
                ui.id().with((title, text)),
                Sense::hover(),
            )
            .on_hover_text(text);
        }
        ui.painter().galley(pos, galley, color);
    }
}

pub(crate) fn action_group(ui: &mut Ui, title: &str, detail: &str, controls: f32) -> Ui {
    let width = ui.available_width();
    let stacked = width < controls + 190.0 || (title == "Deadlock installation" && width < 660.0);
    let (_, row) = ui.allocate_space(Vec2::new(width, if stacked { 108.0 } else { ROW_HEIGHT }));
    let mut text = row;
    let (left, top) = if stacked {
        text.set_height(54.0);
        (row.left(), row.top() + 56.0)
    } else {
        text.set_right(row.right() - controls - 18.0);
        (row.right() - controls, row.center().y - BUTTON_HEIGHT * 0.5)
    };
    labels(ui, text, title, detail);
    let rect = Rect::from_min_size(egui::pos2(left, top), Vec2::new(controls, BUTTON_HEIGHT));
    let mut group = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(title)
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    group.spacing_mut().item_spacing.x = 8.0;
    group.spacing_mut().interact_size.y = BUTTON_HEIGHT;
    group
}

fn actions(ui: &mut Ui, title: &str, detail: &str, buttons: &[(&str, bool)]) -> Option<usize> {
    let controls = if buttons.len() == 1 {
        BUTTON_WIDTH
    } else {
        ACTION_WIDTH
    };
    let mut group = action_group(ui, title, detail, controls);
    let size = Vec2::new((controls + 8.0) / buttons.len() as f32 - 8.0, BUTTON_HEIGHT);
    let mut clicked = None;
    for (index, &(name, enabled)) in buttons.iter().enumerate() {
        let response =
            group.add_enabled(enabled, Button::new(name).min_size(size).corner_radius(6));
        if response.clicked() {
            clicked = Some(index);
        }
    }
    clicked
}

fn autoexec_summary(config: &deadlock::Autoexec) -> String {
    let state = if config.enabled { "On" } else { "Off" };
    match config.command_count() {
        0 => state.into(),
        1 => format!("{state} • 1 command"),
        n => format!("{state} • {n} commands"),
    }
}

pub(super) fn compact_switch(ui: &mut Ui, title: &str, on: &mut bool) {
    let (_, row) = ui.allocate_space(Vec2::new(ui.available_width(), 28.0));
    ui.painter().text(
        row.left_center(),
        egui::Align2::LEFT_CENTER,
        title,
        FontId::proportional(15.0),
        colors(ui).text,
    );
    if toggle(ui, row, title, *on, Vec2::new(44.0, 24.0)).clicked() {
        *on = !*on;
    }
}

pub(super) fn switch(ui: &mut Ui, title: &str, detail: &str, on: bool) -> bool {
    let (_, row) = ui.allocate_space(Vec2::new(ui.available_width(), ROW_HEIGHT));
    let mut text = row;
    text.set_right(row.right() - 60.0);
    labels(ui, text, title, detail);
    toggle(ui, row, title, on, Vec2::new(44.0, 24.0)).clicked()
}

pub(super) fn mod_switch(ui: &mut Ui, name: &str, on: bool) -> bool {
    let (_, row) = ui.allocate_space(Vec2::new(44.0, 28.0));
    toggle(ui, row, name, on, Vec2::new(36.0, 20.0))
        .on_hover_text(if on { "Disable mod" } else { "Enable mod" })
        .clicked()
}

pub(super) fn toggle(ui: &Ui, row: Rect, title: &str, on: bool, size: Vec2) -> egui::Response {
    let id = ui.id().with(("switch", title));
    let response = ui
        .interact(row, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, response.enabled(), on, title)
    });
    let p = colors(ui);
    let track = Rect::from_center_size(row.right_center() - Vec2::new(22.0, 0.0), size);
    let highlighted = response.hovered() || response.has_focus();
    let fill = if on {
        if highlighted {
            p.accent.lerp_to_gamma(p.text, 0.45)
        } else {
            p.accent
        }
    } else {
        p.base
            .lerp_to_gamma(p.muted, if highlighted { 0.78 } else { 0.60 })
    };
    let radius = size.y / 2.0;
    ui.painter().rect_filled(track, radius, fill);
    let t = ui.ctx().animate_bool_with_time(id, on, 0.12);
    let thumb = egui::pos2(
        track.left() + radius + (size.x - size.y) * t,
        track.center().y,
    );
    ui.painter()
        .circle_filled(thumb, radius * 2.0 / 3.0, if on { p.base } else { p.text });
    response
}
