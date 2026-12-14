use super::{Entry, Pack};
use crate::{
    colors, mod_menu,
    online::Site,
    online_images::{Preview, Previews},
    online_view,
};
use eframe::egui::{
    self, Align, Context, Layout, Rect, RichText, Sense, TextureHandle, Ui as EguiUi, Vec2,
};
use std::{
    collections::HashMap,
    sync::mpsc,
    time::{Duration, Instant},
};

#[path = "cover.rs"]
mod cover;

pub(crate) enum Action {
    Refresh,
    Search(String, Option<Site>),
    More,
    Save(Pack),
    Publish(Pack),
    Delete(Pack),
    Share(Pack),
    Import(String),
    Get(Pack),
    OpenMod(Entry),
    Moderate(Pack, bool),
    Install(Pack),
    Uninstall(Pack),
    Launch(Pack),
}

#[derive(Default)]
pub(crate) struct Ui {
    mine: bool,
    browse_query: String,
    my_query: String,
    sent_query: Option<String>,
    sent_source: Option<Site>,
    search_at: Option<Instant>,
    source: Option<Site>,
    dialog: Option<Dialog>,
    pub(super) hide_dialog: bool,
    members: online_view::InstalledMedia,
    downloaded: HashMap<usize, bool>,
    checked: Option<Instant>,
    pictures: Previews,
    local_pictures: HashMap<String, (u32, TextureHandle)>,
}

enum Dialog {
    Details(Pack),
    Edit(Editor),
    Delete(Pack),
    Moderate(Pack, bool),
    Uninstall(Pack),
    Import(String),
}

struct Editor {
    pack: Pack,
    publishing: bool,
    sort: crate::reorder::RowOrder,
    crop: Option<cover::Crop>,
    loading: Option<mpsc::Receiver<Result<image::DynamicImage, String>>>,
    error: String,
}

impl Editor {
    fn new(pack: Pack, publishing: bool) -> Self {
        Self {
            sort: crate::reorder::RowOrder::new(pack.mods.len()),
            pack,
            publishing,
            crop: None,
            loading: None,
            error: String::new(),
        }
    }

    fn prepared(&self) -> Pack {
        let mut pack = self.pack.clone();
        pack.title = pack.title.trim().to_owned();
        pack.mods = self
            .sort
            .order
            .iter()
            .map(|&i| self.pack.mods[i].clone())
            .collect();
        pack
    }

    fn select_cover(&mut self, ctx: &Context) {
        let (send, recv) = mpsc::channel();
        let ctx = ctx.clone();
        self.loading = Some(recv);
        self.error.clear();
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("Choose a modpack cover")
                .add_filter("Images", &["png", "jpg", "jpeg", "gif", "webp"])
                .pick_file()
            {
                let _ = send.send(cover::read(&path));
            }
            drop(send);
            ctx.request_repaint();
        });
    }
}

impl Ui {
    pub(crate) fn new_with(&mut self, entry: Entry) {
        self.mine = true;
        let mut pack = Pack::default();
        pack.mods.push(entry);
        self.dialog = Some(Dialog::Edit(Editor::new(pack, false)));
    }
    pub(crate) fn show_mine(&mut self) {
        self.mine = true;
        self.dialog = None;
    }
    pub(crate) fn select(&mut self, pack: &Pack) {
        self.members = Default::default();
        self.checked = None;
        self.dialog = Some(Dialog::Details(pack.clone()));
    }

    pub(crate) fn show(
        &mut self,
        ui: &mut EguiUi,
        local: &[Pack],
        public: &[Pack],
        steam: &str,
        busy: bool,
        more: bool,
        profile: &crate::deadlock::Profile,
        root: &std::path::Path,
    ) -> Option<Action> {
        let mut action = None;
        self.pictures.update(ui.ctx());
        self.pictures.expire(Instant::now());
        ui.add_space(13.);
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.mine, false, "Browse");
            ui.selectable_value(&mut self.mine, true, "My Modpacks");
        });
        let mine = self.mine;
        let wide = ui.available_width() >= if mine { 640. } else { 470. };
        let gap = ui.spacing().item_spacing.x;
        let controls_width = if mine {
            116. + 108. + 92. + online_view::VIEW_WIDTH + 4. * gap
        } else {
            116. + 80. + online_view::VIEW_WIDTH + 3. * gap
        };
        let edited = ui
            .horizontal(|ui| {
                let width = if wide {
                    (ui.available_width() - controls_width).max(110.)
                } else {
                    ui.available_width()
                };
                let search = if mine {
                    &mut self.my_query
                } else {
                    &mut self.browse_query
                };
                let edit = online_view::catalog_search(ui, width, search, "Search modpacks");
                if wide {
                    self.toolbar(ui, busy, &mut action);
                }
                edit
            })
            .inner;
        if !wide {
            ui.horizontal_wrapped(|ui| self.toolbar(ui, busy, &mut action));
        }
        let grid = ui.data_mut(|d| {
            d.get_persisted::<bool>(egui::Id::new(("grid view", "modpacks")))
                .unwrap_or(false)
        });
        if !mine {
            if edited.changed() {
                self.search_at = Some(Instant::now() + Duration::from_millis(350));
            }
            let due = self.search_at.is_none_or(|at| at <= Instant::now());
            if !busy
                && action.is_none()
                && (self.sent_query.as_ref() != Some(&self.browse_query)
                    || self.sent_source != self.source)
                && due
            {
                action = Some(
                    if self.sent_query.is_none()
                        && self.browse_query.is_empty()
                        && self.source.is_none()
                    {
                        Action::Refresh
                    } else {
                        Action::Search(self.browse_query.clone(), self.source)
                    },
                );
                self.sent_query = Some(self.browse_query.clone());
                self.sent_source = self.source;
                self.search_at = None;
            }
            if let Some(wait) = self
                .search_at
                .and_then(|at| at.checked_duration_since(Instant::now()))
            {
                ui.ctx().request_repaint_after(wait);
            }
        }
        ui.add_space(7.);
        ui.separator();
        let mut items: Vec<&Pack> = if mine { local } else { public }.iter().collect();
        if mine {
            for saved in profile.saved_modpacks.values() {
                let published = public
                    .iter()
                    .find(|p| p.remote_id == saved.remote_id && p.revision > saved.revision)
                    .unwrap_or(saved);
                if let Some(owned) = items.iter_mut().find(|p| p.remote_id == saved.remote_id) {
                    if !owned.dirty && owned.revision < published.revision {
                        *owned = published;
                    }
                } else {
                    items.push(published);
                }
            }
        }
        let query = self.my_query.trim().to_lowercase();
        let rows: Vec<_> = items
            .into_iter()
            .filter(|pack| {
                (!mine
                    || query.is_empty()
                    || pack.title.to_lowercase().contains(&query)
                    || pack
                        .mods
                        .iter()
                        .any(|m| m.name.to_lowercase().contains(&query)))
                    && self
                        .source
                        .is_none_or(|site| pack.mods.iter().any(|m| m.site == site))
            })
            .collect();
        crate::scroll::show(egui::ScrollArea::vertical()
            .id_salt(("pack results", mine))
            .auto_shrink([false, false]), ui, |ui| {
                if rows.is_empty() {
                    if busy && !mine {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Loading modpacks");
                        });
                    } else if mine && local.is_empty() && profile.saved_modpacks.is_empty() {
                        ui.label("Create a modpack or import a share code.");
                    } else {
                        ui.label("No modpacks found.");
                    }
                }
                pack_cards(ui, grid, &rows, |ui, pack, card| {
                    let owned =
                        pack.remote_id.is_empty() || (!steam.is_empty() && pack.owner == steam);
                    let update = super::apply::installed_revision(profile, pack)
                        .is_some_and(|rev| rev < pack.revision);
                    let response = self.card(ui, pack, card, mine, update);
                    let managed = if owned && !pack.remote_id.is_empty() {
                        local
                            .iter()
                            .find(|p| p.remote_id == pack.remote_id && p.dirty)
                            .unwrap_or(pack)
                    } else {
                        pack
                    };
                    if response.clicked() {
                        self.select(pack);
                    }
                    response.context_menu(|ui| {
                        mod_menu::menu_style(ui, busy);
                        if ui.add(mod_menu::row("View modpack")).clicked() {
                            self.select(pack);
                            ui.close();
                        }
                        if owned {
                            self.manage_menu(ui, managed, steam, &mut action);
                        }
                        if steam == ADMIN && pack.published() {
                            for (label, block) in [
                                ("Remove modpack", false),
                                ("Remove and block uploads", true),
                            ] {
                                if block && pack.owner == ADMIN {
                                    continue;
                                }
                                if ui.add(mod_menu::row(label)).clicked() {
                                    self.dialog = Some(Dialog::Moderate(pack.clone(), block));
                                    ui.close();
                                }
                            }
                            ui.separator();
                        }
                        if acquired(profile, pack) && ui.add(mod_menu::row("Share code")).clicked()
                        {
                            action = Some(Action::Share(pack.clone()));
                            ui.close();
                        }
                    });
                });
                if !mine
                    && more
                    && ui
                        .add_enabled(!busy, egui::Button::new("More modpacks"))
                        .clicked()
                {
                    action = Some(Action::More);
                }
            });
        if !self.hide_dialog
            && let Some(dialog) = self.dialog.take()
        {
            self.members.update(ui.ctx());
            self.dialog =
                self.show_dialog(ui.ctx(), dialog, steam, busy, profile, root, &mut action);
        }
        action
    }

    fn toolbar(&mut self, ui: &mut EguiUi, busy: bool, action: &mut Option<Action>) {
        ui.spacing_mut().interact_size.y = 34.;
        crate::dropdown::Dropdown::from_id_salt("pack sources")
            .width(116.)
            .truncate()
            .selected_text(self.source.map_or("All sources", Site::label))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.source, None, "All sources");
                for site in [
                    Site::Crygup,
                    Site::GameBanana,
                    Site::Deadlocker,
                    Site::DeadlockMods,
                ] {
                    ui.selectable_value(&mut self.source, Some(site), site.label());
                }
            });
        if self.mine {
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new("New modpack").min_size(egui::vec2(108., 34.)),
                )
                .clicked()
            {
                self.dialog = Some(Dialog::Edit(Editor::new(Pack::default(), false)));
            }
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new("Import code").min_size(egui::vec2(92., 34.)),
                )
                .clicked()
            {
                self.dialog = Some(Dialog::Import(String::new()));
            }
        } else if ui
            .add_enabled(
                !busy,
                egui::Button::new("Refresh").min_size(egui::vec2(80., 34.)),
            )
            .clicked()
        {
            *action = Some(Action::Search(self.browse_query.clone(), self.source));
            self.sent_query = Some(self.browse_query.clone());
            self.sent_source = self.source;
        }
        online_view::view_picker(ui, "modpacks");
    }

    fn card(
        &mut self,
        ui: &mut EguiUi,
        pack: &Pack,
        card: online_view::Card,
        mine: bool,
        update: bool,
    ) -> egui::Response {
        let grid = card == online_view::Card::Grid;
        let (rect, r) = ui.allocate_exact_size(
            egui::vec2(
                ui.available_width(),
                if grid { ui.available_width() } else { 72. },
            ),
            Sense::click(),
        );
        if !ui.is_rect_visible(rect) {
            return r;
        }
        let p = colors(ui);
        ui.painter().rect_filled(
            rect,
            6,
            if r.hovered() || r.has_focus() {
                p.hover
            } else {
                p.panel
            },
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &pack.title));
        let area = rect.shrink(10.);
        let (cover_rect, info) = if grid {
            let side = (area.height() - 48.).max(1.);
            let image = Rect::from_min_size(
                egui::pos2(area.center().x - side / 2., area.top()),
                Vec2::splat(side),
            );
            (
                image,
                Rect::from_min_max(egui::pos2(area.left(), image.bottom() + 7.), area.max),
            )
        } else {
            let image = Rect::from_min_size(area.min, Vec2::splat(area.height()));
            (
                image,
                Rect::from_min_max(egui::pos2(image.right() + 12., area.top() + 4.), area.max),
            )
        };
        self.paint_cover(ui, pack, cover_rect);
        let mut text = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(info)
                .layout(Layout::top_down(Align::Min)),
        );
        text.spacing_mut().item_spacing.y = 3.;
        text.add(
            egui::Label::new(RichText::new(&pack.title).size(16.).strong())
                .truncate()
                .selectable(false),
        );
        let count = mod_count(pack);
        let mut meta = vec![count];
        if mine {
            meta.push(if pack.remote_id.is_empty() {
                "Local".into()
            } else if pack.dirty {
                "Unpublished changes".into()
            } else {
                "Published".into()
            });
        } else if !author(pack).is_empty() {
            meta.push(author(pack).to_owned());
        }
        if update {
            meta.insert(0, "Update available".into());
        }
        text.add(
            egui::Label::new(RichText::new(meta.join("  ·  ")).color(p.muted))
                .truncate()
                .selectable(false),
        );
        r.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    fn paint_cover(&mut self, ui: &EguiUi, pack: &Pack, rect: Rect) {
        let texture = if !pack.image.is_empty() {
            let checksum = pack.image_hash;
            if !self
                .local_pictures
                .get(&pack.key)
                .is_some_and(|(crc, _)| *crc == checksum)
                && let Some(image) = crate::online_images::decode(&pack.image, 256)
            {
                if self.local_pictures.len() >= 24 {
                    self.local_pictures.clear();
                }
                self.local_pictures.insert(
                    pack.key.clone(),
                    (
                        checksum,
                        ui.ctx()
                            .load_texture("modpack cover", image, egui::TextureOptions::LINEAR),
                    ),
                );
            }
            self.local_pictures.get(&pack.key).map(|(_, t)| t.clone())
        } else if !pack.cover.is_empty() {
            match self.pictures.get(
                ui.ctx(),
                &pack.cover,
                crate::online_images::MODPACK_COVER_SIZE,
            ) {
                Preview::Ready(texture) => Some(texture),
                _ => None,
            }
        } else {
            None
        };
        if let Some(t) = texture {
            ui.painter().image(
                t.id(),
                rect,
                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                egui::Color32::WHITE,
            );
        } else {
            ui.painter().rect_filled(rect, 4, colors(ui).base);
            let ico = self.pictures.fallback(ui.ctx());
            ui.painter().image(
                ico.id(),
                rect.shrink(rect.width() * 0.23),
                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                colors(ui).muted,
            );
        }
    }

    fn member_icon(&mut self, ui: &mut EguiUi, entry: &Entry, rect: Rect) {
        let origin = entry.origin();
        let key = format!("{}:{}", entry.site.label(), entry.id);
        let own = (entry.site == Site::Crygup).then_some(entry.id.as_str());
        self.members
            .paint_origin_icon(ui, rect, &key, &entry.name, Some(&origin), own);
    }

    fn manage_menu(
        &mut self,
        ui: &mut EguiUi,
        pack: &Pack,
        steam: &str,
        action: &mut Option<Action>,
    ) {
        if ui.add(mod_menu::row("Edit modpack")).clicked() {
            self.dialog = Some(Dialog::Edit(Editor::new(pack.clone(), false)));
            ui.close();
        }
        let label = if pack.remote_id.is_empty() {
            "Publish"
        } else {
            "Publish update"
        };
        if ui
            .add_enabled(!steam.is_empty(), mod_menu::row(label))
            .on_disabled_hover_text("Sign in with Steam to publish.")
            .clicked()
        {
            if validate(pack, true).is_err() {
                self.dialog = Some(Dialog::Edit(Editor::new(pack.clone(), true)));
            } else {
                *action = Some(Action::Publish(pack.clone()));
            }
            ui.close();
        }
        if ui.add(mod_menu::row("Delete modpack")).clicked() {
            self.dialog = Some(Dialog::Delete(pack.clone()));
            ui.close();
        }
        ui.separator();
    }
}

const ADMIN: &str = "76561199034626559";

fn pack_cards(
    ui: &mut EguiUi,
    grid: bool,
    rows: &[&Pack],
    mut draw: impl FnMut(&mut EguiUi, &Pack, online_view::Card),
) {
    if !grid {
        for pack in rows {
            draw(ui, pack, online_view::Card::List);
        }
        return;
    }
    let gap = ui.spacing().item_spacing.x;
    let columns = ((ui.available_width() + gap) / (188. + gap))
        .floor()
        .max(1.) as usize;
    for row in rows.chunks(columns) {
        ui.columns(columns, |cells| {
            for (cell, pack) in cells.iter_mut().zip(row) {
                draw(cell, pack, online_view::Card::Grid);
            }
        });
    }
}

fn acquired(profile: &crate::deadlock::Profile, pack: &Pack) -> bool {
    !pack.published() || profile.saved_modpacks.contains_key(&pack.remote_id)
}

fn author(pack: &Pack) -> &str {
    if pack.published()
        && (pack.author.is_empty()
            || pack.author.strip_prefix("Steam ") == Some(pack.owner.as_str()))
    {
        "Steam player"
    } else {
        &pack.author
    }
}

fn mod_count(pack: &Pack) -> String {
    format!(
        "{} {}",
        pack.mods.len(),
        if pack.mods.len() == 1 { "mod" } else { "mods" }
    )
}

fn validate(pack: &Pack, publish: bool) -> Result<(), &'static str> {
    if pack.title.trim().is_empty() {
        return Err("Enter a title.");
    }
    if pack.title.trim().chars().count() > 80 || !pack.title.chars().any(char::is_alphanumeric) {
        return Err("Use a title of up to 80 characters with at least one letter or number.");
    }
    if pack.description.chars().count() > 2000 {
        return Err("Keep the description under 2,001 characters.");
    }
    if pack.mods.len() > 128 {
        return Err("A modpack can contain up to 128 mods.");
    }
    if publish && pack.mods.is_empty() {
        return Err("Add a mod before publishing.");
    }
    if publish && pack.cover.is_empty() && pack.image.is_empty() {
        return Err("Choose a cover image to publish.");
    }
    Ok(())
}

impl Ui {
    fn show_dialog(
        &mut self,
        ctx: &Context,
        mut dialog: Dialog,
        steam: &str,
        busy: bool,
        profile: &crate::deadlock::Profile,
        root: &std::path::Path,
        action: &mut Option<Action>,
    ) -> Option<Dialog> {
        let mut close = false;
        let mut next = None;
        let modal = crate::profile_modal(ctx, "modpacks dialog").show(ctx, |ui| {
            let width = if matches!(dialog, Dialog::Details(_) | Dialog::Edit(_)) {
                670.
            } else {
                420.
            };
            ui.set_width((ctx.content_rect().width() - 72.).clamp(140., width));
            let heading = match &dialog {
                Dialog::Details(p) => p.title.as_str(),
                Dialog::Edit(e) if e.crop.is_some() => "Crop cover",
                Dialog::Edit(e) if e.publishing => "Publish modpack",
                Dialog::Edit(e) if e.pack.key.is_empty() => "New modpack",
                Dialog::Edit(_) => "Edit modpack",
                Dialog::Delete(_) => "Delete modpack",
                Dialog::Uninstall(_) => "Uninstall mods",
                Dialog::Moderate(_, true) => "Remove and block uploads",
                Dialog::Moderate(_, false) => "Remove modpack",
                Dialog::Import(_) => "Import modpack",
            };
            if !matches!(dialog, Dialog::Details(_)) {
                close = crate::dialog_heading(ui, heading);
                ui.separator();
            }
            match &mut dialog {
                Dialog::Details(pack) => {
                    let installed = super::apply::installed_revision(profile, pack);
                    let update = installed.is_some_and(|rev| rev < pack.revision);
                    let acquired = acquired(profile, pack);
                    let (header, _) = ui
                        .allocate_exact_size(egui::vec2(ui.available_width(), 88.), Sense::hover());
                    let cover = Rect::from_min_size(header.min, Vec2::splat(88.));
                    self.paint_cover(ui, pack, cover);
                    let mut labels = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(Rect::from_min_max(
                                egui::pos2(cover.right() + 12., header.top() + 3.),
                                header.max - egui::vec2(40., 0.),
                            ))
                            .layout(Layout::top_down(Align::Min)),
                    );
                    labels
                        .add(egui::Label::new(crate::title(&pack.title, 25.)).truncate())
                        .on_hover_text(&pack.title);
                    if !author(pack).is_empty() {
                        labels.label(RichText::new(author(pack)).size(16.));
                    }
                    let count = mod_count(pack);
                    labels.colored_label(
                        colors(ui).muted,
                        if pack.published() {
                            format!("Version {}  ·  {count}", pack.revision)
                        } else {
                            count
                        },
                    );
                    let mut right = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(header)
                            .layout(Layout::right_to_left(Align::Min)),
                    );
                    close = right
                        .add_sized([30., 27.], egui::Button::new("×"))
                        .on_hover_text("Close")
                        .clicked();
                    if !pack.description.trim().is_empty() {
                        crate::scroll::show(egui::ScrollArea::vertical()
                            .id_salt("pack description")
                            .max_height(62.), ui, |ui| {
                                ui.label(&pack.description);
                            });
                    }
                    ui.separator();
                    if self
                        .checked
                        .is_none_or(|when| when.elapsed() >= Duration::from_secs(2))
                    {
                        self.checked = Some(Instant::now());
                        self.downloaded.clear();
                    }
                    let height = (ctx.content_rect().height() - 314.).clamp(58., 350.);
                    crate::scroll::show(egui::ScrollArea::vertical()
                        .id_salt(("pack contents", &pack.key))
                        .max_height(height)
                        .auto_shrink([false, false]), ui, |ui| {
                            if pack.mods.is_empty() {
                                ui.colored_label(
                                    colors(ui).muted,
                                    "Add mods from their right-click menu.",
                                );
                            }
                            for (index, entry) in pack.mods.iter().enumerate() {
                                let (rect, r) = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), 56.),
                                    Sense::click(),
                                );
                                if !ui.is_rect_visible(rect) {
                                    continue;
                                }
                                let p = colors(ui);
                                ui.painter().rect_filled(
                                    rect,
                                    5,
                                    if r.hovered() { p.hover } else { p.base },
                                );
                                let icon = Rect::from_center_size(
                                    rect.left_center() + egui::vec2(32., 0.),
                                    Vec2::splat(42.),
                                );
                                self.member_icon(ui, entry, icon);
                                let downloaded =
                                    *self.downloaded.entry(index).or_insert_with(|| {
                                        super::apply::downloaded(root, profile, pack, entry)
                                    });
                                let mut labels = rect.shrink(6.);
                                labels.min.x = icon.right() + 12.;
                                if downloaded {
                                    labels.max.x -= 99.;
                                }
                                crate::reorder::row_labels(
                                    ui,
                                    labels,
                                    RichText::new(&entry.name).size(16.),
                                    entry.site.label(),
                                );
                                if downloaded {
                                    ui.painter().text(
                                        rect.right_center() - egui::vec2(12., 0.),
                                        egui::Align2::RIGHT_CENTER,
                                        "Downloaded",
                                        egui::FontId::proportional(13.),
                                        p.accent,
                                    );
                                }
                                r.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        true,
                                        &entry.name,
                                    )
                                });
                                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    *action = Some(Action::OpenMod(entry.clone()));
                                }
                            }
                        });
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        let ready = !busy && !pack.mods.is_empty();
                        if !acquired {
                            if ui
                                .add_enabled(ready, crate::primary(ui, "Get Modpack"))
                                .clicked()
                            {
                                *action = Some(Action::Get(pack.clone()));
                            }
                            return;
                        }
                        if ui
                            .add_enabled(
                                ready,
                                crate::primary(
                                    ui,
                                    if update {
                                        "Update in profile"
                                    } else {
                                        "Install into profile"
                                    },
                                ),
                            )
                            .clicked()
                        {
                            *action = Some(Action::Install(pack.clone()));
                            close = true;
                        }
                        if ui
                            .add_enabled(ready, egui::Button::new("Launch with these mods"))
                            .clicked()
                        {
                            *action = Some(Action::Launch(pack.clone()));
                            close = true;
                        }
                        if ui
                            .add_enabled(
                                ready && installed.is_some(),
                                egui::Button::new("Uninstall from profile"),
                            )
                            .clicked()
                        {
                            next = Some(Dialog::Uninstall(pack.clone()));
                        }
                        if ui
                            .add_enabled(ready, egui::Button::new("Share code"))
                            .clicked()
                        {
                            *action = Some(Action::Share(pack.clone()));
                            close = true;
                        }
                    });
                }
                Dialog::Edit(editor) => {
                    if let Some(recv) = &editor.loading {
                        match recv.try_recv() {
                            Ok(result) => {
                                match result {
                                    Ok(image) => editor.crop = Some(cover::Crop::new(ctx, image)),
                                    Err(reason) => editor.error = reason,
                                }
                                editor.loading = None;
                            }
                            Err(mpsc::TryRecvError::Disconnected) => editor.loading = None,
                            Err(mpsc::TryRecvError::Empty) => (),
                        }
                    }
                    if let Some(crop) = &mut editor.crop {
                        crop.show(ui);
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Back").clicked() {
                                editor.crop = None;
                            }
                            if ui.add(crate::primary(ui, "Use image")).clicked()
                                && let Some(crop) = &mut editor.crop
                            {
                                match crop.png() {
                                    Ok(bytes) => {
                                        // Save the original web address for the revision check. The new PNG takes priority.
                                        editor.pack.image_hash = crc32fast::hash(&bytes);
                                        editor.pack.image = bytes;
                                        self.local_pictures.remove(&editor.pack.key);
                                        editor.crop = None;
                                        editor.error.clear();
                                    }
                                    Err(reason) => editor.error = reason,
                                }
                            }
                        });
                    } else {
                        let p = colors(ui);
                        // Place the cover and its picker in a single column. The fields share the remaining width.
                        ui.horizontal_top(|ui| {
                            ui.allocate_ui_with_layout(
                                egui::vec2(135., 166.),
                                Layout::top_down(Align::Center),
                                |ui| {
                                    let (r, _) =
                                        ui.allocate_exact_size(Vec2::splat(106.), Sense::hover());
                                    self.paint_cover(ui, &editor.pack, r);
                                    if ui
                                        .add_enabled(
                                            editor.loading.is_none(),
                                            egui::Button::new("Choose cover")
                                                .min_size(egui::vec2(116., 30.)),
                                        )
                                        .clicked()
                                    {
                                        editor.select_cover(ctx);
                                    }
                                    if editor.loading.is_some() {
                                        ui.spinner();
                                    }
                                },
                            );
                            ui.vertical(|ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new("Title").size(16.));
                                crate::text_field(
                                    ui,
                                    [ui.available_width(), 34.],
                                    egui::TextEdit::singleline(&mut editor.pack.title)
                                        .font(egui::FontId::proportional(15.))
                                        .char_limit(80)
                                        .hint_text(RichText::new("Modpack title").color(p.muted))
                                        .vertical_align(Align::Center),
                                );
                                ui.label(RichText::new("Description").size(16.));
                                crate::text_field(
                                    ui,
                                    [ui.available_width(), 65.],
                                    egui::TextEdit::multiline(&mut editor.pack.description)
                                        .font(egui::FontId::proportional(15.))
                                        .char_limit(2000)
                                        .desired_rows(2)
                                        .hint_text(
                                            RichText::new("Optional description").color(p.muted),
                                        ),
                                );
                            });
                        });
                        ui.separator();
                        ui.label(crate::title(&mod_count(&editor.pack), 20.));
                        if editor.pack.mods.is_empty() {
                            ui.colored_label(p.muted, "Add mods from their right-click menu.");
                        } else {
                            let max_height = (ctx.content_rect().height() - 437.).clamp(66., 272.);
                            crate::scroll::show(egui::ScrollArea::vertical()
                                .id_salt("edit pack mods")
                                .max_height(max_height)
                                .auto_shrink([false, true]), ui, |ui| {
                                    if let Some(index) =
                                        editor.sort.rows(ui, true, |ui, index, icon, area| {
                                            let entry = &editor.pack.mods[index];
                                            self.member_icon(ui, entry, icon);
                                            crate::reorder::row_labels(
                                                ui,
                                                area,
                                                RichText::new(&entry.name).size(16.),
                                                entry.site.label(),
                                            );
                                        })
                                    {
                                        editor.pack.mods.remove(index);
                                    }
                                });
                        }
                        ui.separator();
                        let invalid = validate(&editor.pack, editor.publishing).err();
                        if editor.publishing
                            && let Some(reason) = invalid
                        {
                            ui.colored_label(colors(ui).muted, reason);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let label = if editor.publishing {
                                "Publish"
                            } else {
                                "Save modpack"
                            };
                            if ui
                                .add_enabled(
                                    !busy
                                        && editor.loading.is_none()
                                        && invalid.is_none()
                                        && (!editor.publishing || !steam.is_empty()),
                                    crate::primary(ui, label).min_size(egui::vec2(103., 32.)),
                                )
                                .on_disabled_hover_text(
                                    invalid.unwrap_or("Sign in with Steam to publish."),
                                )
                                .clicked()
                            {
                                *action = Some(if editor.publishing {
                                    Action::Publish(editor.prepared())
                                } else {
                                    Action::Save(editor.prepared())
                                });
                                close = true;
                            }
                            if editor.publishing
                                && ui
                                    .add_enabled(
                                        !busy && validate(&editor.pack, false).is_ok(),
                                        egui::Button::new("Save draft")
                                            .min_size(egui::vec2(90., 32.)),
                                    )
                                    .clicked()
                            {
                                *action = Some(Action::Save(editor.prepared()));
                                close = true;
                            }
                            if ui
                                .add_sized([80., 32.], egui::Button::new("Cancel"))
                                .clicked()
                            {
                                close = true;
                            }
                        });
                    }
                    if !editor.error.is_empty() {
                        ui.colored_label(colors(ui).error, &editor.error);
                    }
                    if close {
                        self.local_pictures.remove(&editor.pack.key);
                    }
                }
                Dialog::Moderate(pack, block) => {
                    ui.label(format!("Remove “{}” from public modpacks?", pack.title));
                    if *block {
                        ui.label(format!(
                            "This also blocks {} from publishing new modpacks or updates.",
                            author(pack)
                        ));
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                        let label = if *block {
                            "Remove and block uploads"
                        } else {
                            "Remove modpack"
                        };
                        if ui
                            .add_enabled(
                                !busy && steam == ADMIN && (!*block || pack.owner != ADMIN),
                                egui::Button::new(RichText::new(label).color(colors(ui).error)),
                            )
                            .clicked()
                        {
                            *action = Some(Action::Moderate(pack.clone(), *block));
                            close = true;
                        }
                    });
                }
                Dialog::Delete(pack) => {
                    ui.label(if pack.remote_id.is_empty() {
                        format!("Delete “{}” from My Modpacks?", pack.title)
                    } else {
                        format!("Delete “{}” from Browse and My Modpacks?", pack.title)
                    });
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                        if ui
                            .add_enabled(
                                !busy,
                                egui::Button::new(
                                    RichText::new("Delete modpack").color(colors(ui).error),
                                ),
                            )
                            .clicked()
                        {
                            *action = Some(Action::Delete(pack.clone()));
                            close = true;
                        }
                    });
                }
                Dialog::Uninstall(pack) => {
                    ui.label(format!(
                        "Remove mods installed by “{}” from the current profile?",
                        pack.title
                    ));
                    ui.label(
                        RichText::new(
                            "Keeps mods you installed separately or use in another pack.",
                        )
                        .color(colors(ui).muted),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Back").clicked() {
                            next = Some(Dialog::Details(pack.clone()));
                        }
                        if ui
                            .add_enabled(
                                !busy,
                                egui::Button::new(
                                    RichText::new("Uninstall from profile").color(colors(ui).error),
                                ),
                            )
                            .clicked()
                        {
                            *action = Some(Action::Uninstall(pack.clone()));
                            close = true;
                        }
                    });
                }
                Dialog::Import(code) => {
                    let response = crate::text_field(
                        ui,
                        [ui.available_width(), 34.],
                        egui::TextEdit::singleline(code)
                            .char_limit(96 * 1024)
                            .vertical_align(Align::Center)
                            .hint_text(
                                RichText::new("Paste a modpack share code").color(colors(ui).muted),
                            ),
                    );
                    let enabled = !code.trim().is_empty() && !busy;
                    if ui
                        .add_enabled(enabled, crate::primary(ui, "Import"))
                        .clicked()
                        || enabled
                            && response.lost_focus()
                            && ctx.input(|i| i.key_pressed(egui::Key::Enter))
                    {
                        *action = Some(Action::Import(code.trim().to_owned()));
                        close = true;
                    }
                }
            }
        });
        if next.is_some() {
            return next;
        }
        if close || modal.should_close() {
            // The cache may contain an image from a cancelled edit.
            if let Dialog::Edit(e) = &dialog {
                self.local_pictures.remove(&e.pack.key);
            }
            None
        } else {
            Some(dialog)
        }
    }
}
