use crate::{
    App, WorkUpdate, colors,
    deadlock::{self, Mod},
    online::{self, Listing, Required},
    primary,
    repairs::FileReview,
    updates::Updates,
};
use eframe::egui::{self, Align, Context, Layout, Ui};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Panel {
    open: bool,
    pair: Option<(usize, usize)>,
    undo: Vec<(String, bool)>,
}

impl Panel {
    pub fn open(&mut self) {
        *self = Self { open: true, ..Self::default() };
    }
}

enum Fix {
    Toggle(Vec<usize>, bool),
    Undo,
    Install(Listing),
    Reinstall(usize, bool),
    Update(String, Listing),
    Repair(crate::repairs::Action),
    Refresh,
}

fn target(mods: &[Mod], requirement: &Required) -> Option<usize> {
    mods.iter().position(|m| {
        m.origin.as_ref().is_some_and(|o| {
            o.gamebanana == Some(requirement.id)
                || (matches!(
                    o.site,
                    online::Site::GameBanana | online::Site::DeadlockMods
                ) && o.id.parse::<u64>().ok() == Some(requirement.id))
        })
    })
}

fn dependencies<'a>(
    mods: &[Mod],
    updates: &'a Updates,
) -> Vec<(usize, &'a Required, Option<usize>)> {
    let mut result = Vec::new();
    for (folder, required) in &updates.requirements {
        if let Some(parent) = mods.iter().position(|m| m.enabled && m.folder == *folder) {
            for r in required {
                result.push((parent, r, target(mods, r)));
            }
        }
    }
    result
}

fn keep_crygup(
    mods: &[Mod],
    files: &FileReview,
    deps: &[(usize, &Required, Option<usize>)],
) -> Vec<usize> {
    let catalog = online::crygup_catalog();
    let own = |i: usize| catalog.rows.iter().any(|r| r.installed_as(&mods[i]));
    let mut off = BTreeSet::new();
    for &(a, b) in files.overlaps.keys() {
        match (own(a), own(b)) {
            (true, false) => {
                off.insert(b);
            }
            (false, true) => {
                off.insert(a);
            }
            _ => {}
        }
    }
    if files
        .overlaps
        .keys()
        .any(|(a, b)| !off.contains(a) && !off.contains(b))
        || deps
            .iter()
            .any(|(parent, _, i)| !off.contains(parent) && i.is_some_and(|i| off.contains(&i)))
    {
        return vec![];
    }
    off.into_iter().collect()
}

fn block(ui: &mut Ui, label: &str, body: impl FnOnce(&mut Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.;
        if label == "Error" {
            ui.colored_label(colors(ui).error, label);
        } else {
            ui.strong(label);
        }
        body(ui);
    });
}

fn disable(ui: &mut Ui, mods: &[Mod], i: usize, fix: &mut Option<Fix>) {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 31.),
        Layout::right_to_left(Align::Center),
        |ui| {
            if ui.button("Disable").clicked() {
                *fix = Some(Fix::Toggle(vec![i], false));
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(&mods[i].name).wrap())
            });
        },
    );
}

impl App {
    pub(super) fn mod_tools_button(&mut self, ui: &mut Ui, size: egui::Vec2, busy: bool) {
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = size.y;
            crate::dropdown::Dropdown::from_id_salt("mod tools")
                .selected_text("Mod Tools")
                .width(size.x)
                .show_ui(ui, |ui| {
                    crate::mod_menu::menu_style(ui, false);
                    if ui.add(crate::mod_menu::row("Review Mods")).clicked() {
                        self.review.open();
                        ui.close();
                    }
                    if ui.add_enabled(!busy, crate::mod_menu::row("Restore points")).clicked() {
                        self.open_restore_points();
                        ui.close();
                    }
                });
        });
    }

    pub(super) fn review_mods(&mut self, ctx: &Context, ui: &mut Ui, busy: bool) {
        let mods = &self.library.profile().mods;
        let files = self.repairs.files();
        let deps = dependencies(mods, &self.updates);
        let missing = || {
            deps.iter().filter(|(_, _, i)| {
                i.is_none_or(|i| !mods[i].enabled && !files.broken.contains_key(&i))
            })
        };
        let errors = files.broken.len() + missing().count();
        let pairs = files.overlaps.len();
        let pending = self.repairs.pending() || self.updates.pending();
        let c = colors(ui);
        if errors > 0 || pairs > 0 {
            ui.horizontal(|ui| {
                if errors > 0 {
                    ui.colored_label(c.error, format!("Error ({errors})"));
                }
                if pairs > 0 {
                    ui.colored_label(c.accent, format!("Possible conflict ({pairs})"));
                }
            });
        }
        if !self.review.open || self.install_choices.is_some() || self.transfer.is_some() {
            return;
        }
        let mut fix = None;
        let dialog = crate::profile_modal(ctx, "mod review").show(ctx, |ui| {
            crate::profile_modal_size(ui);
            ui.spacing_mut().item_spacing.y = 8.;
            let close = crate::dialog_heading(ui, "Review Mods");
            ui.separator();
            if busy || pending {
                ui.label(if busy { "Applying changes..." } else { "Checking mods..." });
            }
            if self.updates.offline {
                ui.colored_label(c.muted, "Some online checks are unavailable. Saved requirements may be out of date.");
            }
            let height = (ctx.content_rect().height() - 250.).clamp(120., 650.);
            crate::scroll::show(egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]), ui, |ui| {
                if busy {
                    ui.disable();
                }
                for (&i, error) in &files.broken {
                    block(ui, "Error", |ui| {
                        let m = &mods[i];
                        ui.label(&m.name);
                        ui.label(error);
                        for (parent, _, target) in &deps {
                            if *target == Some(i) {
                                ui.label(format!("Required by {}.", mods[*parent].name));
                            }
                        }
                        ui.horizontal_wrapped(|ui| {
                            if (m.origin.is_some() || online::crygup_catalog().rows.iter().any(|r| r.installed_as(m))) && ui.add(primary(ui, "Reinstall")).clicked() {
                                fix = Some(Fix::Reinstall(i, false));
                            }
                            if m.origin.is_none() && ui.button("Choose VPK").clicked() {
                                fix = Some(Fix::Reinstall(i, true));
                            }
                            if m.enabled && ui.button("Disable").clicked() {
                                fix = Some(Fix::Toggle(vec![i], false));
                            }
                        });
                    });
                }
                for &(parent, r, target) in missing() {
                    block(ui, "Error", |ui| {
                        ui.label(format!("{} requires {}.", mods[parent].name, r.name));
                        if let Some(i) = target {
                            ui.label("The required mod is disabled.");
                            if ui.add(primary(ui, "Enable required mod")).clicked() {
                                fix = Some(Fix::Toggle(vec![i], true));
                            }
                        } else {
                            ui.label("No linked copy in this profile. Check local mods before installing.");
                            if ui.add(primary(ui, "Install required mod")).on_hover_text(format!("GameBanana mod {}", r.id)).clicked() {
                                fix = Some(Fix::Install(r.listing()));
                            }
                        }
                        if ui.button("Disable dependent mod").clicked() {
                            fix = Some(Fix::Toggle(vec![parent], false));
                        }
                    });
                }
                if pairs > 0 {
                    block(ui, "Possible conflict", |ui| {
                        let mut pair = self
                            .review
                            .pair
                            .filter(|p| files.overlaps.contains_key(p))
                            .unwrap_or(*files.overlaps.first_key_value().unwrap().0);
                        if pairs > 1 {
                            let name = |(a, b): (usize, usize)| format!("{} + {}", mods[a].name, mods[b].name);
                            crate::dropdown::Dropdown::from_id_salt("conflicting pair")
                                .width(ui.available_width())
                                .truncate()
                                .selected_text(name(pair))
                                .show_ui(ui, |ui| {
                                    for &p in files.overlaps.keys() {
                                        ui.selectable_value(&mut pair, p, name(p));
                                    }
                                });
                        }
                        self.review.pair = Some(pair);
                        let paths = &files.overlaps[&pair];
                        let feature = match paths.as_slice() {
                            [p] => match p.rsplit('/').next().unwrap_or("") {
                                "element_circular_progress.vxml_c" => "the ability charge display",
                                "citadel_hud_top_bar.vxml_c" => "the HUD top bar",
                                "friends_list.vxml_c" => "the friends list",
                                "citadel_ui_context_menu_player.vxml_c" => "the player menu",
                                "popup_settings.vxml_c" => "the settings menu",
                                "citadel_ui_build_selector.vcss_c" => "the build selector style",
                                _ => "the same file",
                            },
                            _ => "the same files",
                        };
                        ui.label(format!("Both mods replace {feature}. In Installed Mods, use Reorder mods to put the one you prefer first, or disable one below. Restart Deadlock to apply the change."));
                        for i in [pair.0, pair.1] {
                            disable(ui, mods, i, &mut fix);
                            for (parent, _, target) in &deps {
                                if *target == Some(i) {
                                    ui.colored_label(c.accent, format!("Required by {}.", mods[*parent].name));
                                }
                            }
                        }
                        ui.collapsing(format!("Shared files ({})", paths.len()), |ui| {
                            for path in paths.iter().take(100) {
                                ui.add(egui::Label::new(path).wrap());
                            }
                            if paths.len() > 100 {
                                ui.label("Showing the first 100 files.");
                            }
                        });
                    });
                    if !pending && !self.updates.offline && pairs > 1 {
                        let list = keep_crygup(mods, files, &deps);
                        if !list.is_empty() {
                            block(ui, "Keep crygup's mods enabled", |ui| {
                                ui.label("Disable these mods to clear all listed overlaps.");
                                for &i in &list {
                                    ui.label(&mods[i].name);
                                }
                                if ui.add(primary(ui, "Disable listed mods")).clicked() {
                                    fix = Some(Fix::Toggle(list, false));
                                }
                            });
                        }
                    }
                }
                for (folder, row) in &self.updates.available {
                    if files.broken.keys().any(|&i| mods[i].folder == *folder) {
                        continue;
                    }
                    block(ui, "Update available", |ui| {
                        ui.label(&row.name);
                        if ui.add(primary(ui, "Update mod")).clicked() {
                            fix = Some(Fix::Update(folder.clone(), row.clone()));
                        }
                    });
                }
                let mut repair_issue = false;
                for item in mods {
                    if let Some(label) = self.repairs.issue(item) {
                        repair_issue = true;
                        block(ui, &item.name, |ui| {
                            if let Some(detail) = self.repairs.review_reason(item) {
                                ui.weak(detail);
                            } else {
                                ui.weak(label);
                                if let Some(action) = self.repairs.control(ui, item, busy) {
                                    fix = Some(Fix::Repair(action));
                                }
                            }
                        });
                    }
                }
                if !pending && !busy && !repair_issue && pairs == 0 && errors == 0 && self.updates.available.is_empty() {
                    ui.label("No issues found with mods");
                }
                if let Some(notice) = &self.notice && notice.error {
                    ui.colored_label(c.error, &notice.text);
                }
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!busy && !pending, primary(ui, "Check again")).clicked() {
                    fix = Some(Fix::Refresh);
                }
                if !self.review.undo.is_empty() && ui.add_enabled(!busy, egui::Button::new("Undo switches")).clicked() {
                    fix = Some(Fix::Undo);
                }
            });
            close
        });
        if dialog.inner || dialog.should_close() {
            self.review.open = false;
        }
        if let Some(fix) = fix {
            self.apply_fix(ctx, fix);
        }
    }

    fn apply_fix(&mut self, ctx: &Context, fix: Fix) {
        match fix {
            Fix::Repair(action) => self.repair_mod(ctx, action),
            Fix::Refresh => {
                self.repairs = Default::default();
                self.updates.refresh();
                self.notice = None;
            }
            Fix::Toggle(list, on) => {
                let mut next = self.library.clone();
                let mut undo = vec![];
                for i in list {
                    let m = &mut next.mods_mut()[i];
                    undo.push((m.folder.clone(), m.enabled));
                    m.enabled = on;
                }
                self.select_profile(next);
                if self.notice.is_none() {
                    self.review.undo = undo;
                }
            }
            Fix::Undo => {
                let mut next = self.library.clone();
                for (folder, on) in &self.review.undo {
                    if let Some(m) = next.mods_mut().iter_mut().find(|m| m.folder == *folder) {
                        m.enabled = *on;
                    }
                }
                self.select_profile(next);
                if self.notice.is_none() {
                    self.review.undo.clear();
                }
            }
            Fix::Install(row) => self.download(ctx, row),
            action => {
                self.review.undo.clear();
                let root = self.root.clone();
                let mut next = self.library.clone();
                self.start_transfer(ctx, move |progress| {
                    match action {
                        Fix::Reinstall(i, choose) => {
                            let path = if choose {
                                let Some(file) = rfd::FileDialog::new()
                                    .set_title("Choose the original mod file")
                                    .add_filter("Mod", &["vpk"])
                                    .pick_file()
                                else {
                                    return Ok(WorkUpdate::Done(None, String::new()));
                                };
                                Some(file)
                            } else {
                                None
                            };
                            deadlock::reinstall(&root, &mut next, i, path.as_deref(), &progress)
                        }
                        Fix::Update(folder, row) => {
                            crate::recovery::capture(&root,next.profile(),"Before mod update").map_err(|e| e.to_string())?;
                            deadlock::update_online(&root, &mut next, &folder, &row, &progress)
                        }
                        _ => unreachable!(),
                    }
                    .map_err(|e| e.to_string())?;
                    Ok(WorkUpdate::Done(Some(next), String::new()))
                });
            }
        }
        ctx.request_repaint();
    }
}
