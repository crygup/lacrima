use crate::{
    MOD_ACTION_SIZE, colors,
    deadlock::{Library, Mod},
    online::{self, Details, Listing, Results, Search, Site, Sort},
    online_images::{Preview, Previews, filter_icon},
};
use eframe::egui::{
    self, Align, Frame, Layout, Margin, RichText, Sense, Stroke, TextEdit, Ui, Vec2,
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

pub const SOURCE_WIDTH: f32 = 124.0;
const DEBOUNCE: Duration = Duration::from_millis(400);
const INSTALL_WIDTH: f32 = 96.0;
const FILTER_WIDTH: f32 = 132.0;
pub const VIEW_WIDTH: f32 = 34.0;

pub fn view_picker(ui: &mut Ui, page: &str) -> bool {
    let id = egui::Id::new(("grid view", page));
    let mut grid = ui.data_mut(|d| d.get_persisted::<bool>(id).unwrap_or(false));
    let button = ui.add_sized(Vec2::splat(VIEW_WIDTH), egui::Button::new(""));
    if button.clicked() {
        grid = !grid;
        ui.data_mut(|d| d.insert_persisted(id, grid));
        crate::account::changed();
    }
    let label = if grid {
        "Switch to list view"
    } else {
        "Switch to grid view"
    };
    let button = button.on_hover_text(label);
    button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let color = colors(ui).text;
    let center = button.rect.center();
    if !grid {
        for y in [-4.0, 4.0] {
            for x in [-4.0, 4.0] {
                let tile = egui::Rect::from_center_size(center + Vec2::new(x, y), Vec2::splat(6.0));
                ui.painter().rect_filled(tile, 1, color);
            }
        }
    } else {
        for y in [-5.0, 0.0, 5.0] {
            ui.painter()
                .circle_filled(center + Vec2::new(-6.0, y), 1.2, color);
            ui.painter().hline(
                center.x - 2.0..=center.x + 7.0,
                center.y + y,
                Stroke::new(1.5_f32, color),
            );
        }
    }
    grid
}

#[derive(PartialEq, Clone, Copy)]
pub enum Card {
    List,
    Grid,
}

impl Card {
    // Grid cards keep their positions. Only the detail window scrolls.
    pub fn details(
        self,
        ui: &mut Ui,
        name: &str,
        host: egui::Id,
        viewer: &mut crate::skin_preview::Viewer,
        body: impl FnOnce(&mut Ui),
        actions: impl FnOnce(&mut Ui, &mut crate::skin_preview::Viewer),
    ) -> bool {
        let body = |ui: &mut Ui| {
            if let Some(font) = ui.style_mut().text_styles.get_mut(&egui::TextStyle::Body) {
                font.size = 16.0;
            }
            body(ui);
        };
        let key = ui.id().with("mod details");
        let footer = |ui: &mut Ui, viewer: &mut crate::skin_preview::Viewer| {
            ui.separator();
            ui.spacing_mut().interact_size.y = MOD_ACTION_SIZE.y;
            ui.horizontal_wrapped(|ui| actions(ui, viewer));
        };
        if self == Self::List {
            ui.separator();
            if viewer.show_page(ui, host) { return false; }
            crate::scroll::show(egui::ScrollArea::vertical()
                .id_salt(key)
                .max_height(ui.ctx().content_rect().height() * 0.55)
                , ui, body);
            ui.scope(|ui| footer(ui, viewer));
            return false;
        }
        let modal = crate::profile_modal(ui.ctx(), "mod details").show(ui.ctx(), |ui| {
            let size = (ui.ctx().content_rect().size() - Vec2::splat(72.0))
                .min(Vec2::new(1000.0, 760.0))
                .max(Vec2::splat(1.0));
            ui.set_width(size.x);
            ui.set_max_height(size.y);
            let close = ui
                .horizontal(|ui| {
                    // Reserve the same space on both sides of the title.
                    ui.allocate_space(Vec2::new(30.0, 1.0));
                    ui.add_sized(
                        [(ui.available_width() - 30.0 - ui.spacing().item_spacing.x).max(1.0), 34.0],
                        egui::Label::new(RichText::new(name).size(22.0).strong()).truncate(),
                    );
                    ui.add_sized([30.0, 30.0], egui::Button::new("×"))
                        .on_hover_text("Close details")
                        .clicked()
                })
                .inner;
            ui.separator();
            if viewer.show_page(ui, host) {
                return close;
            }
            // The actions can wrap when the window is narrow or the user zooms in.
            let footer_id = key.with("footer height");
            let footer_height = ui.data(|d| d.get_temp::<f32>(footer_id)).unwrap_or(48.0);
            crate::scroll::show(egui::ScrollArea::vertical()
                .id_salt(key)
                .max_height(
                    (ui.available_height() - footer_height - ui.spacing().item_spacing.y).max(1.0),
                )
                .auto_shrink([false, true])
                , ui, body);
            let actual = ui.scope(|ui| footer(ui, viewer)).response.rect.height();
            if (actual - footer_height).abs() > 0.5 {
                ui.data_mut(|d| d.insert_temp(footer_id, actual));
                ui.ctx().request_discard("mod details footer resized");
            }
            close
        });
        let close = modal.should_close() || back_from_preview(ui.ctx(), &modal);
        if close && !modal.inner && !modal.backdrop_response.clicked() && viewer.showing(host) {
            viewer.back();
            ui.ctx().request_repaint();
            return false;
        }
        modal.inner || close
    }
}

pub fn cards<T>(ui: &mut Ui, grid: bool, items: &[T], mut draw: impl FnMut(&mut Ui, &T, Card)) {
    if !grid {
        for item in items {
            draw(ui, item, Card::List);
        }
        return;
    }
    let gap = ui.spacing().item_spacing.x;
    let columns = (((ui.available_width() + gap) / (328.0 + gap)) as usize).max(1);
    for row in items.chunks(columns) {
        ui.columns(columns, |uis| {
            for (ui, item) in uis.iter_mut().zip(row) {
                draw(ui, item, Card::Grid);
            }
        });
    }
}

pub fn grid_image(ui: &mut Ui) -> egui::Rect {
    let width = ui.available_width();
    let size = Vec2::new(width, (width * 0.5625).min(176.0));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, 4, colors(ui).base);
    rect
}

fn paint_cover(ui: &Ui, rect: egui::Rect, image: &egui::TextureHandle) {
    let size = image.size_vec2();
    let scale = (rect.width() / size.x).min(rect.height() / size.y).min(1.0);
    let fitted = egui::Rect::from_center_size(rect.center(), size * scale);
    ui.painter().image(
        image.id(),
        fitted,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
}

pub fn installed_sources(ui: &mut Ui, selected: &mut Vec<Option<Site>>) {
    let [a, b, c] = Site::ALL;
    let choices = [None, Some(Site::Crygup), Some(a), Some(b), Some(c)];
    multi_picker(ui, "sources", &choices, selected, |s| {
        s.map_or("Local Mods", Site::label)
    });
}

fn multi_picker<T: Clone + PartialEq>(
    ui: &mut Ui,
    group: &str,
    options: &[T],
    selected: &mut Vec<T>,
    label: impl Fn(&T) -> &str,
) -> bool {
    let all = format!("All {group}");
    let title = match selected.as_slice() {
        [] => all.clone(),
        [one] => label(one).to_owned(),
        many => format!("{} {group}", many.len()),
    };
    let mut changed = false;
    crate::dropdown::Dropdown::from_id_salt(group)
        .width(if group == "sources" {
            SOURCE_WIDTH
        } else {
            FILTER_WIDTH
        })
        .height((ui.ctx().content_rect().height() * 0.5).min(400.0))
        .truncate()
        .selected_text(title)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            ui.set_min_width(190.0);
            let tick = Stroke::new(1.8_f32, colors(ui).accent);
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.fg_stroke = tick;
            widgets.hovered.fg_stroke = tick;
            widgets.active.fg_stroke = tick;
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.spacing_mut().interact_size.y = 30.0;
            ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                let mut unrestricted = selected.is_empty();
                if ui.checkbox(&mut unrestricted, all).changed() && unrestricted {
                    selected.clear();
                    changed = true;
                }
                ui.separator();
                if options.is_empty() {
                    ui.label("Hero list unavailable");
                }
                for choice in options {
                    let name = label(choice);
                    let mut checked = selected.contains(choice);
                    let response = if group == "categories" {
                        ui.checkbox(&mut checked, name)
                    } else {
                        ui.checkbox(&mut checked, (filter_icon(ui.ctx(), name), name))
                    };
                    if response.changed() {
                        if checked {
                            selected.push(choice.clone());
                        } else {
                            selected.retain(|v| v != choice);
                        }
                        changed = true;
                    }
                }
            });
        });
    changed
}

#[derive(Default, Clone, Copy, PartialEq, Hash)]
pub(super) enum Tab {
    #[default]
    Browse,
    Bookmarks,
    Crygup,
}

#[derive(Default)]
pub struct Catalog {
    sizes: DownloadSizes,
    hidden_open: bool,
    tab: Tab,
    crygup_query: String,
    crygup_open: bool,
    crygup_pending: Option<Receiver<bool>>,
    crygup_offline: bool,
    pub folders: crate::bookmarks::Browser,
    query: String,
    sites: Vec<Site>,
    filters: online::Filters,
    heroes: Vec<online::Hero>,
    sort: Sort,
    page: usize,
    revision: usize,
    results: Option<Results>,
    pages: BTreeMap<usize, Results>,
    search: Option<Search>,
    queued: Option<Instant>,
    pending: Option<Receiver<(Results, Option<Search>)>>,
    cancel_search: std::sync::Arc<std::sync::atomic::AtomicBool>,
    expanded: Option<Expanded>,
    pack_preview: Option<(Listing, Expanded)>,
    previews: Previews,
}

struct Expanded {
    preview_archive: online::PreviewArchive,
    archive_revision: Option<chrono::DateTime<chrono::Utc>>,
    preview_index: Option<online::preview_index::PreviewIndex>,
    sounds: Option<crate::sound::mod_preview::Preview>,
    site: Site,
    id: String,
    image: usize,
    enlarged: bool,
    details: DetailState,
}

pub enum CatalogAction {
    AddToPack(Option<String>,crate::modpacks::Entry),
    ResolveModLink(Listing),
    Rule(crate::mod_menu::Change),
    Bookmark(Listing),
    FileBookmark(Listing, usize),
    Install(Listing),
    Uninstall(usize),
}

#[derive(Default)]
pub struct InstalledMedia {
    details: HashMap<String, (Listing, Expanded)>,
    open: Option<String>,
    previews: Previews,
}

impl crate::App {
    pub(super) fn expire_mod_previews(&mut self) {
        // Use the last poll so visible cards survive a long sleep or a minimized window.
        self.online.previews.expire(self.checked);
        self.installed_media.previews.expire(self.checked);
    }
}

impl InstalledMedia {
    pub fn listing(&self, item: &Mod) -> Option<Listing> {
        let origin = item.origin.as_ref()?;
        let mut origin = origin.clone();
        origin.package = None;
        origin.installed_at = None;
        let mut row = Listing {
            origin,
            name: item.name.clone(),
            detail: String::new(),
            safe_for_browse: false,
            downloadable: true,
            author: self.author(&item.folder).map(str::to_owned),
            thumbnail: None,
            page: self.page(&item.folder).map(str::to_owned),
            updated: None,
            downloads: 0,
        };
        if let Some((_, detail)) = self.details.get(&item.folder)
            && let DetailState::Ready(d) = &detail.details
        {
            row.thumbnail = d.images.first().cloned();
        }
        Some(row)
    }

    pub fn update(&mut self, ctx: &egui::Context) {
        self.previews.update(ctx);
        for (_, detail) in self.details.values_mut() {
            detail.update();
        }
    }

    pub fn remove(&mut self, folder: &str) {
        self.details.remove(folder);
        if self.open.as_deref() == Some(folder) {
            self.open = None;
        }
    }

    pub fn icon(&mut self, ui: &mut Ui, item: &Mod, own: Option<&str>) {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
        self.paint_icon(ui, item, rect, own);
    }

    pub fn paint_icon(&mut self, ui: &mut Ui, item: &Mod, rect: egui::Rect, own: Option<&str>) {
        self.paint_origin_icon(ui, rect, &item.folder, &item.name, item.origin.as_ref(), own);
    }

    pub(crate) fn paint_origin_icon(&mut self, ui: &mut Ui, rect: egui::Rect, key: &str, name: &str,
        origin: Option<&crate::online::Origin>, own: Option<&str>) {
        if !ui.is_rect_visible(rect) {
            return;
        }
        if let Some(id) = own {
            let image = crate::online_images::crygup_icon(ui.ctx(), id);
            paint_cover(ui, rect, &image);
            return;
        }
        let in_flight = self
            .details
            .values()
            .filter(|(_, detail)| matches!(detail.details, DetailState::Loading(_)))
            .count();
        if in_flight < 4
            && let Some(origin) = origin
        {
            self.details.entry(key.to_owned()).or_insert_with(|| {
                let page = match origin.site {
                    Site::Deadlocker => Some(format!("https://deadlocker.net/mod/{}", origin.id)),
                    _ => origin
                        .gamebanana
                        .map(|id| format!("https://gamebanana.com/mods/{id}")),
                };
                let listing = Listing {
                    safe_for_browse: false,
                    origin: origin.clone(),
                    name: name.to_owned(),
                    detail: String::new(),
                    author: None,
                    thumbnail: None,
                    page,
                    downloadable: false,
                    updated: None,
                    downloads: 0,
                };
                let expanded = Expanded::open(ui, &listing);
                (listing, expanded)
            });
        }
        let preview =
            self.details
                .get(key)
                .and_then(|(_, detail)| match &detail.details {
                    DetailState::Ready(details) => details.images.first().map(String::as_str),
                    _ => None,
                });
        paint_thumbnail(ui, rect, preview, &mut self.previews);
    }

    pub fn author(&self, folder: &str) -> Option<&str> {
        let (_, detail) = self.details.get(folder)?;
        match &detail.details {
            DetailState::Ready(details) => details.author.as_deref(),
            _ => None,
        }
    }

    pub fn is_open(&self, folder: &str) -> bool {
        self.open.as_deref() == Some(folder)
    }

    pub fn toggle(&mut self, folder: &str) {
        self.open = (!self.is_open(folder)).then(|| folder.to_owned());
    }

    pub fn page(&self, folder: &str) -> Option<&str> {
        let (listing, detail) = self.details.get(folder)?;
        detail.page(listing)
    }

    pub fn show_details(&mut self, ui: &mut Ui, folder: &str) {
        if let Some((listing, detail)) = self.details.get_mut(folder) {
            detail.show(ui, listing, &mut self.previews);
        }
    }
}

enum DetailState {
    Loading(Receiver<Result<Details, String>>),
    Ready(Details),
    Failed(String),
}

type SizeKey = (Site, String, Option<i64>);

enum SizeStatus {
    Pending,
    Ready(Option<u64>),
}

#[derive(Default)]
struct DownloadSizes {
    ready: HashMap<SizeKey, (Instant, Option<u64>)>,
    pending: HashMap<SizeKey, Receiver<Option<u64>>>,
}

impl DownloadSizes {
    fn lookup(&mut self, ui: &Ui, row: &Listing) -> SizeStatus {
        let key = (row.origin.site, row.origin.id.clone(), row.updated.map(|d| d.timestamp()));
        self.pending.retain(|key, rx| match rx.try_recv() {
            Err(TryRecvError::Empty) => true,
            value => {
                self.ready.insert(key.clone(), (Instant::now(), value.ok().flatten()));
                false
            }
        });
        if let Some((at, value)) = self.ready.get(&key)
            && at.elapsed() < Duration::from_secs(if value.is_some() { 900 } else { 120 }) {
            return SizeStatus::Ready(*value);
        }
        if self.pending.len() < 3 && !self.pending.contains_key(&key) {
            if self.ready.len() >= 512
                && let Some(old) = self.ready.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone()) {
                self.ready.remove(&old);
            }
            let (tx, rx) = mpsc::channel();
            self.pending.insert(key, rx);
            let row = row.clone();
            let ctx = ui.ctx().clone();
            thread::spawn(move || {
                let _ = tx.send(online::package_bytes(&row).ok());
                ctx.request_repaint();
            });
        }
        SizeStatus::Pending
    }
}

fn download_size_text(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.;
    let value = if mb < 0.01 { "<0.01".into() }
        else if mb < 1. { format!("{mb:.2}").trim_end_matches('0').trim_end_matches('.').to_owned() }
        else { format!("{mb:.0}") };
    format!("{value}mb")
}

#[derive(Clone, Copy, PartialEq)]
enum InstallLocation { Catalog, Details }

fn catalog_install_button(sizes: &mut DownloadSizes, ui: &mut Ui, row: &Listing,
    installed: Option<usize>, busy: bool, location: InstallLocation) -> Option<CatalogAction> {
    let size = Vec2::new(INSTALL_WIDTH, 30.);
    if let Some(index) = installed {
        return ui.add_enabled(!busy, egui::Button::new("Uninstall").min_size(size))
            .clicked().then_some(CatalogAction::Uninstall(index));
    }
    if !row.downloadable {
        ui.add_enabled(false, egui::Button::new("Unavailable").min_size(size));
        return None;
    }
    let mut label = "Install".to_owned();
    if location == InstallLocation::Details
        && let SizeStatus::Ready(Some(bytes)) = sizes.lookup(ui, row) {
        label = format!("Install ({})", download_size_text(bytes));
    }
    let response = crate::primary_action(ui, &label, size, !busy);
    if location == InstallLocation::Catalog {
        egui::Tooltip::for_enabled(&response).show(|ui| {
            match sizes.lookup(ui, row) {
                SizeStatus::Pending => ui.label("Checking download size"),
                SizeStatus::Ready(Some(bytes)) => ui.label(download_size_text(bytes)),
                SizeStatus::Ready(None) => ui.label("Download size unavailable"),
            };
        });
    }
    response.clicked().then(|| CatalogAction::Install(row.clone()))
}

impl Catalog {
    pub(crate) fn open_pack_preview(&mut self, ui: &Ui, entry: crate::modpacks::Entry) {
        let mut origin = entry.origin();
        origin.gamebanana = (origin.site == Site::GameBanana).then(|| origin.id.parse().ok()).flatten();
        let row = Listing::from_origin(entry.name, origin);
        let detail = Expanded::open(ui, &row);
        self.pack_preview = Some((row, detail));
    }

    pub(crate) fn has_pack_preview(&self) -> bool { self.pack_preview.is_some() }

    pub(crate) fn show_pack_preview(&mut self, ui: &mut Ui, library: &Library, root: &std::path::Path, busy: bool, viewer: &mut crate::skin_preview::Viewer) -> Option<CatalogAction> {
        let (row, detail) = self.pack_preview.as_mut()?;
        detail.update();
        self.previews.update(ui.ctx());
        let mut action = None;
        if detail.detail_view(ui, Card::Grid, row, library, root, busy, viewer, &mut self.previews, &mut self.sizes, &mut action)
            || matches!(action, Some(CatalogAction::Install(_) | CatalogAction::Uninstall(_))) {
            self.pack_preview = None;
        }
        action
    }
}

impl Expanded {
    fn open(ui: &Ui, listing: &Listing) -> Self {
        let details = if listing.origin.site == Site::Crygup {
            match online::details(listing) {
                Ok(info) => DetailState::Ready(info),
                Err(error) => DetailState::Failed(error.to_string()),
            }
        } else {
            let (send, receive) = mpsc::channel();
            let ctx = ui.ctx().clone();
            let row = listing.clone();
            thread::spawn(move || {
                let _ = send.send(online::details(&row).map_err(|error| error.to_string()));
                ctx.request_repaint();
            });
            DetailState::Loading(receive)
        };
        Self {
            preview_archive: Default::default(),
            archive_revision: listing.updated,
            preview_index: None,
            sounds: None,
            site: listing.origin.site,
            id: listing.origin.id.clone(),
            image: 0,
            enlarged: false,
            details,
        }
    }

    fn matches(&self, row: &Listing) -> bool {
        self.site == row.origin.site && self.id == row.origin.id
    }

    fn detail_view(&mut self, ui: &mut Ui, kind: Card, row: &Listing, library: &Library,
        root: &std::path::Path, busy: bool, viewer: &mut crate::skin_preview::Viewer,
        previews: &mut Previews, sizes: &mut DownloadSizes, action: &mut Option<CatalogAction>) -> bool {
        let page = self.page(row).map(str::to_owned);
        let mods = &library.profile().mods;
        let installed = mods.iter().position(|item| row.installed_as(item));
        let host = egui::Id::new(("online preview", library.active, row.origin.site, &row.origin.id));
        let mut matching = mods.iter().filter(|item| row.installed_as(item));
        let local_item = matching.next().filter(|_| matching.next().is_none());
        let local = local_item.and_then(|item| crate::deadlock::mod_folder(root, item).ok())
            .map(|dir| dir.join("pak_dir.vpk"));
        if self.archive_revision != row.updated {
            self.sounds = None;
            self.preview_index = None;
            self.preview_archive = Default::default();
            self.archive_revision = row.updated;
        }
        if (installed.is_some() || row.downloadable) && self.preview_index.as_ref().is_none_or(|index| index.local != local || index.game != library.install) {
            self.preview_index = Some(online::preview_index::PreviewIndex::start(ui.ctx(), row, local.clone(), library.install.as_deref()));
        }
        let mut index = self.preview_index.take();
        let empty = online::preview_index::Packages::default();
        let packages = index.as_mut().map(|index| index.packages(ui)).unwrap_or(&empty);
        let shared = (local.is_none() && !packages.sounds.is_empty() && !packages.models.is_empty())
            .then(|| self.preview_archive.clone());
        let mut sounds = self.sounds.take();
        let mut sounds_open = sounds.is_some() && !viewer.showing(host);
        let closed = kind.details(ui, &row.name, host, viewer,
            |ui| self.show(ui, row, previews),
            |ui, viewer| {
                if let Some(result) = catalog_install_button(sizes, ui, row, installed, busy, InstallLocation::Details) {
                    *action = Some(result);
                }
                if !packages.sounds.is_empty() {
                    let button = ui.button("Preview sounds");
                    if button.clicked() { sounds_open = !sounds_open; }
                    egui::Popup::from_response(&button)
                        .id(host.with("sound files"))
                        .align(egui::RectAlign::TOP_END)
                        .gap(4.)
                        .open_bool(&mut sounds_open)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            ui.set_width(360_f32.min(ui.ctx().content_rect().width() - 24.).max(1.));
                            sounds.get_or_insert_with(|| {
                                crate::sound::mod_preview::Preview::open(row.clone(), local, packages.sounds.clone(), shared.clone())
                            }).show(ui);
                        });
                }
                viewer.online_button(ui, host, library.install.as_deref(), row, local_item.map(|item| (root, item)), &packages.models, shared.as_ref());
                if let Some(page) = page { open_page_button(ui, &page); }
                if let Some(result) = ui.add_enabled_ui(!busy, |ui| crate::mod_menu::bookmark_menu(ui, &library.bookmarks, &library.bookmark_folders, row, false)).inner {
                    *action = Some(result);
                }
            });
        self.preview_index = index;
        if sounds_open { self.sounds = sounds; }
        closed
    }

    fn page<'a>(&'a self, row: &'a Listing) -> Option<&'a str> {
        let page = match &self.details {
            DetailState::Ready(details) => details.page.as_deref(),
            _ => None,
        };
        page.or(row.page.as_deref())
            .filter(|url| online::is_https(url))
    }

    fn update(&mut self) {
        if let DetailState::Loading(receive) = &self.details {
            self.details = match receive.try_recv() {
                Ok(Ok(details)) => DetailState::Ready(details),
                Ok(Err(error)) => DetailState::Failed(error),
                Err(TryRecvError::Disconnected) => {
                    DetailState::Failed("The mod details could not be loaded.".into())
                }
                Err(TryRecvError::Empty) => return,
            };
        }
    }

    fn show(&mut self, ui: &mut Ui, row: &Listing, previews: &mut Previews) {
        if row.origin.site == Site::Crygup {
            let catalog = online::crygup_catalog();
            ui.add(
                egui::Label::new(
                    catalog
                        .description(&row.origin.id)
                        .unwrap_or("This mod is no longer in the catalog."),
                )
                .wrap()
                .selectable(true),
            );
            return;
        }
        match &self.details {
            DetailState::Loading(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading mod details…");
                });
            }
            DetailState::Failed(error) => {
                ui.label(RichText::new(error).color(colors(ui).error));
                if ui.button("Retry details").clicked() {
                    *self = Self::open(ui, row);
                }
            }
            DetailState::Ready(details) => {
                if let Some(url) = details.images.get(self.image) {
                    let preview = previews.get(ui.ctx(), url, 960);
                    let count = details.images.len();
                    let bounds = gallery_bounds(ui);
                    if gallery(ui, &preview, &mut self.image, count, bounds, false) {
                        self.enlarged = true;
                    }
                    if self.enlarged && image_modal(ui, &preview, &mut self.image, count) {
                        self.enlarged = false;
                    }
                    ui.add_space(5.0);
                }
                if details.description.is_empty() {
                    ui.label(RichText::new("No description provided.").color(colors(ui).muted));
                } else {
                    ui.add(
                        egui::Label::new(&details.description)
                            .wrap()
                            .selectable(true),
                    );
                }
            }
        }
    }
}

fn gallery_bounds(ui: &Ui) -> Vec2 {
    let width = ui.available_width().min(800.0);
    let height = (width * 0.5625)
        .min(420.0)
        .min(ui.ctx().content_rect().height() * 0.5);
    Vec2::new(width, height)
}

fn image_modal(parent: &Ui, preview: &Preview, index: &mut usize, count: usize) -> bool {
    let modal = egui::Modal::new(parent.id().with("enlarged image")).show(parent.ctx(), |ui| {
        let size = (ui.ctx().content_rect().size() * 0.8).min(Vec2::new(960.0, 640.0));
        ui.set_min_size(size);
        ui.set_max_size(size);
        let bounds = Vec2::new(
            size.x,
            (size.y - 2.0 * (28.0 + ui.spacing().item_spacing.y)).max(1.0),
        );
        let close = ui
            .allocate_ui_with_layout(
                Vec2::new(bounds.x, 28.0),
                Layout::right_to_left(Align::Center),
                |ui| ui.button("×").on_hover_text("Close preview").clicked(),
            )
            .inner;
        gallery(ui, preview, index, count, bounds, true);
        close
    });
    modal.inner || modal.should_close() || back_from_preview(parent.ctx(), &modal)
}

fn back_from_preview(ctx: &egui::Context, modal: &egui::ModalResponse<bool>) -> bool {
    modal.is_top_modal
        && !egui::Popup::is_any_open(ctx)
        && ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Extra1))
}

fn gallery(
    ui: &mut Ui,
    preview: &Preview,
    index: &mut usize,
    count: usize,
    bounds: Vec2,
    enlarged: bool,
) -> bool {
    let controls = if count > 1 {
        64.0 + 2.0 * ui.spacing().item_spacing.x
    } else {
        0.0
    };
    let max_width = (bounds.x - controls).max(1.0);
    let size = match preview {
        Preview::Ready(image) => {
            let native = image.size_vec2();
            let scale = (max_width / native.x).min(bounds.y / native.y);
            native * if enlarged { scale } else { scale.min(1.0) }
        }
        _ => Vec2::new(max_width.min(220.0), 60.0),
    };
    let row = if enlarged {
        egui::Rect::from_center_size(ui.max_rect().center(), bounds)
    } else {
        let available = ui
            .allocate_space(Vec2::new(ui.available_width(), bounds.y))
            .1;
        egui::Rect::from_center_size(available.center(), bounds)
    };
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(row)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            if count > 1 && arrow(ui, false, *index > 0, "Previous image") {
                *index -= 1;
            }
            let viewport = ui.allocate_space(Vec2::new(max_width, bounds.y)).1;
            let image_rect = egui::Rect::from_center_size(viewport.center(), size);
            let expand = match preview {
                Preview::Ready(image) => {
                    let widget = egui::Image::new((image.id(), size));
                    if enlarged {
                        widget.paint_at(ui, image_rect);
                        false
                    } else {
                        widget.paint_at(ui, image_rect);
                        ui.interact(image_rect, ui.id().with("enlarge"), Sense::click())
                            .on_hover_cursor(egui::CursorIcon::ZoomIn)
                            .on_hover_text("Enlarge image")
                            .clicked()
                    }
                }
                Preview::Loading => {
                    ui.put(
                        egui::Rect::from_center_size(viewport.center(), Vec2::splat(20.0)),
                        egui::Spinner::new(),
                    );
                    false
                }
                Preview::Unavailable => {
                    ui.put(image_rect, egui::Label::new("Could not load this image."));
                    false
                }
            };
            if count > 1 && arrow(ui, true, *index + 1 < count, "Next image") {
                *index += 1;
            }
            expand
        },
    )
    .inner
}

impl Catalog {
    pub fn browse_hero(&mut self, name: &str) {
        self.browse_world("");
        self.filters.heroes = vec![
            self.heroes
                .iter()
                .find(|h| h.name == name)
                .cloned()
                .unwrap_or_else(|| online::Hero::named(name)),
        ];
    }

    pub fn browse_world(&mut self, query: &str) {
        self.cancel_search
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.pending = None;
        self.tab = Tab::Browse;
        self.query = query.to_owned();
        self.sites.clear();
        self.filters.categories.clear();
        self.filters.heroes.clear();
        self.results = None;
        self.expanded = None;
        self.queued = Some(Instant::now());
    }

    pub fn leave_pack_preview(&mut self) {
        if let Some((_, details)) = &mut self.pack_preview { details.sounds = None; details.preview_archive = Default::default(); }
    }
    pub fn leave(&mut self) {
        if let Some(details) = &mut self.expanded { details.sounds = None; details.preview_archive = Default::default(); }
        self.crygup_open = false;
    }

    pub(super) fn position(&self) -> (Tab, usize, usize) {
        (
            self.tab,
            match self.tab {
                Tab::Browse => self.page.max(1),
                Tab::Bookmarks => self.folders.view,
                Tab::Crygup => 1,
            },
            self.revision,
        )
    }

    pub(super) fn revisit(&mut self, tab: Tab, page: usize, revision: usize) {
        self.tab = tab;
        self.expanded = None;
        if tab == Tab::Bookmarks && self.folders.view != page {
            self.folders.view = page;
            self.folders.query.clear();
        }
        if tab == Tab::Browse
            && revision == self.revision
            && self.page != page
            && self.pending.is_none()
            && self.queued.is_none()
            && let Some(results) = self.pages.get(&page)
        {
            self.page = page;
            self.results = Some(results.clone());
        }
    }

    pub fn set_hide_nsfw(&mut self, hide: bool) {
        if self.filters.hide_nsfw != hide {
            self.filters.hide_nsfw = hide;
            self.pages.clear();
            self.results = None;
            self.expanded = None;
            self.cancel_search
                .store(true, std::sync::atomic::Ordering::Relaxed);
            self.pending = None;
            self.queued = Some(Instant::now());
        }
    }

    fn request(&mut self, ui: &Ui, page: usize, reset: bool) {
        if reset {
            self.pages.clear();
            self.revision += 1;
            self.search = Some(Search::new(
                &self.sites,
                self.query.trim().to_owned(),
                self.filters.clone(),
                self.sort,
            ));
        }
        self.page = page;
        self.expanded = None;
        self.queued = None;
        self.results = self.pages.get(&page).cloned();
        if self.results.is_some() {
            ui.ctx().request_repaint();
            return;
        }
        let Some(mut search) = self.search.take() else {
            return;
        };
        let (send, receive) = mpsc::channel();
        let ctx = ui.ctx().clone();
        self.cancel_search = search.cancel.clone();
        let landing = (reset
            && page == 1
            && self.sort == Sort::Recommended
            && self.query.trim().is_empty()
            && self.sites.is_empty()
            && self.filters.categories.is_empty()
            && self.filters.heroes.is_empty())
        .then_some(if self.filters.hide_nsfw {
            "safe-v1"
        } else {
            "browse-v1"
        });
        thread::spawn(move || {
            let mut cold = landing.is_some();
            if let Some(key) = landing
                && let Some(data) = crate::online_images::cached(key, 86400)
                && let Ok(rows) = serde_json::from_slice::<Vec<Listing>>(&data)
            {
                cold = false;
                let _ = send.send((
                    Results {
                        rows,
                        more: false,
                        errors: vec![],
                        heroes: vec![],
                    },
                    None,
                ));
                ctx.request_repaint();
            }
            let show_first = |rows: &[Listing]| {
                let _ = send.send((
                    Results {
                        rows: rows.to_vec(),
                        more: false,
                        errors: vec![],
                        heroes: vec![],
                    },
                    None,
                ));
                ctx.request_repaint();
            };
            let results = search.load_page(if cold { Some(&show_first) } else { None });
            if let Some(key) = landing
                && results.errors.is_empty()
                && !results.rows.is_empty()
                && !search.cancel.load(std::sync::atomic::Ordering::Relaxed)
                && let Ok(bytes) = serde_json::to_vec(&results.rows)
            {
                crate::online_images::remember(key, &bytes);
            }
            let _ = send.send((results, Some(search)));
            ctx.request_repaint();
        });
        self.pending = Some(receive);
    }

    fn filter_pickers(&mut self, ui: &mut Ui) -> bool {
        let categories = multi_picker(
            ui,
            "categories",
            online::CATEGORIES,
            &mut self.filters.categories,
            |c| c.label,
        );
        let heroes = multi_picker(ui, "heroes", &self.heroes, &mut self.filters.heroes, |h| {
            &h.name
        });
        let before_sort = self.sort;
        crate::dropdown::Dropdown::from_id_salt("online sort")
            .width(FILTER_WIDTH)
            .truncate()
            .selected_text(self.sort.label())
            .show_ui(ui, |ui| {
                for sort in Sort::ALL {
                    ui.selectable_value(&mut self.sort, sort, sort.label());
                }
            });
        categories || heroes || before_sort != self.sort
    }

    pub fn show(&mut self, ui: &mut Ui, library: &Library, root: &std::path::Path, busy: bool, viewer: &mut crate::skin_preview::Viewer, packs: &[crate::modpacks::Pack]) -> Option<CatalogAction> {
        let profile = library.profile();
        let bookmarks = library.bookmarks.as_slice();
        if library.hide_crygup_tab && self.tab == Tab::Crygup {
            self.tab = Tab::Browse;
        }
        ui.add_space(13.0);
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Browse, "Browse");
            ui.selectable_value(&mut self.tab, Tab::Bookmarks, "Bookmarks");
            if !library.hide_crygup_tab {
                ui.selectable_value(&mut self.tab, Tab::Crygup, "crygup's mods");
            }
            if !library.rules.empty()
                && ui
                    .button("Hidden")
                    .on_hover_text("Manage hidden mods and blocked authors")
                    .clicked()
            {
                self.hidden_open = true;
            }
            if let Some(pending) = &self.crygup_pending {
                if let Ok(ok) = pending.try_recv() {
                    self.crygup_offline = !ok;
                    self.crygup_pending = None;
                }
            }
            if self.tab == Tab::Crygup {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let idle = self.crygup_pending.is_none();
                    let refresh = ui.add_enabled(idle, egui::Button::new("Refresh")).clicked();
                    if idle && (refresh || !self.crygup_open) {
                        let (send, receive) = mpsc::channel();
                        self.crygup_pending = Some(receive);
                        let ctx = ui.ctx().clone();
                        thread::spawn(move || {
                            let _ = send.send(online::refresh_crygup(true).is_ok());
                            ctx.request_repaint();
                        });
                    }
                    if self.crygup_pending.is_some() {
                        ui.spinner();
                    } else if self.crygup_offline {
                        ui.label("Showing saved list");
                    }
                });
            }
            self.crygup_open = self.tab == Tab::Crygup;
        });
        if self.hidden_open
            && let Some(change) =
                crate::mod_menu::manage(ui.ctx(), &mut self.hidden_open, &library.rules, busy)
        {
            return Some(CatalogAction::Rule(change));
        }
        let mut grid = false;
        if self.tab != Tab::Browse {
            let folders = self.tab == Tab::Bookmarks;
            let before = self.folders.view;
            if folders {
                self.folders.back_link(ui, &library.bookmark_folders);
            }
            let toolbar_width = self.folders.toolbar_width();
            let wide = ui.available_width() >= toolbar_width + 240.;
            ui.horizontal(|ui| {
                let (query, hint) = if self.tab == Tab::Crygup {
                    (&mut self.crygup_query, "Search crygup's mods")
                } else {
                    (&mut self.folders.query, "Search bookmarks")
                };
                let gap = ui.spacing().item_spacing.x;
                let mut width = ui.available_width() - VIEW_WIDTH - gap;
                if folders && wide {
                    width -= toolbar_width + gap;
                }
                catalog_search(ui, width, query, hint);
                if folders && wide {
                    self.folders.toolbar(ui, library, busy);
                }
                grid = view_picker(ui, "online");
            });
            if folders && !wide {
                ui.horizontal_wrapped(|ui| self.folders.toolbar(ui, library, busy));
            }
            if self.folders.view != before {
                self.expanded = None;
                self.folders.query.clear();
            }
        } else {
            let wide = ui.available_width() >= 810.0;
            let mut changed = ui
                .horizontal(|ui| {
                    let height = 34.0;
                    ui.spacing_mut().interact_size.y = height;
                    let spacing = ui.spacing().item_spacing.x;
                    let mut width =
                        ui.available_width() - SOURCE_WIDTH - VIEW_WIDTH - 2.0 * spacing;
                    if wide {
                        width -= 3.0 * (FILTER_WIDTH + spacing);
                    }
                    let edited =
                        catalog_search(ui, width, &mut self.query, "Search mods or paste a mod link").changed();
                    let switched =
                        multi_picker(ui, "sources", &Site::ALL, &mut self.sites, |s| s.label());
                    let filters = wide && self.filter_pickers(ui);
                    grid = view_picker(ui, "online");
                    edited || switched || filters
                })
                .inner;
            if !wide {
                changed |= ui
                    .horizontal(|ui| {
                        ui.spacing_mut().interact_size.y = 34.0;
                        self.filter_pickers(ui)
                    })
                    .inner;
            }
            if changed {
                self.cancel_search
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                self.queued = Some(Instant::now() + DEBOUNCE);
                self.results = None;
                self.expanded = None;
            }
        }
        ui.add_space(7.0);
        ui.separator();
        if self.tab == Tab::Browse {
            if let Some(receive) = &self.pending {
                match receive.try_recv() {
                    Ok((results, None)) => {
                        if self.queued.is_none() {
                            self.results = Some(results);
                        }
                        ui.ctx().request_repaint();
                    }
                    Ok((mut results, Some(search))) => {
                        if !results.heroes.is_empty() {
                            self.heroes = std::mem::take(&mut results.heroes);
                        }
                        if self.queued.is_none() {
                            if results.rows.is_empty()
                                && !results.errors.is_empty()
                                && let Some(cached) = self.results.take()
                            {
                                results.rows = cached.rows;
                                results
                                    .errors
                                    .push("Showing the last saved results.".into());
                            }
                            self.pages.insert(self.page, results.clone());
                            self.results = Some(results);
                            self.search = Some(search);
                        }
                        self.pending = None;
                    }
                    Err(TryRecvError::Disconnected) => {
                        self.pending = None;
                        self.results = Some(Results {
                            rows: Vec::new(),
                            more: false,
                            errors: vec!["The catalog search stopped before it finished.".into()],
                            heroes: Vec::new(),
                        });
                    }
                    Err(TryRecvError::Empty) => {}
                }
            }
            if self.pending.is_none() {
                match self.queued {
                    Some(at) if at <= Instant::now() => self.request(ui, 1, true),
                    Some(at) => ui
                        .ctx()
                        .request_repaint_after(at.saturating_duration_since(Instant::now())),
                    None if self.results.is_none() => self.request(ui, 1, true),
                    None => {}
                }
            }
        }
        let loading = self.pending.is_some() || self.queued.is_some();
        self.previews.update(ui.ctx());
        if let Some(expanded) = &mut self.expanded {
            expanded.update();
        }
        let mut install = None;
        let mut retry = false;
        let catalog = online::crygup_catalog();
        let Some((mut rows, errors, more)) = (if self.tab != Tab::Browse {
            let (rows, query) = if self.tab == Tab::Crygup {
                (catalog.rows.as_slice(), &self.crygup_query)
            } else {
                (bookmarks, &self.folders.query)
            };
            let query = query.trim().to_lowercase();
            let folders = &library.bookmark_folders;
            let branch = (self.tab == Tab::Bookmarks && self.folders.view != 0)
                .then(|| folders.branch(self.folders.view));
            let rows: Vec<_> = rows
                .iter()
                .filter(|row| row.origin.available())
                .filter(|row| branch.as_ref().is_none_or(|ids| ids.contains(&folders.location(row))))
                .map(|row| {
                    if self.tab == Tab::Bookmarks && row.origin.site == Site::Crygup {
                        catalog
                            .rows
                            .iter()
                            .find(|r| r.origin.matches(&row.origin))
                            .unwrap_or(row)
                    } else {
                        row
                    }
                })
                .filter(|row| {
                    (!self.filters.hide_nsfw || row.safe_for_browse)
                        && (query.is_empty() || row.name.to_lowercase().contains(&query))
                })
                .collect();
            Some((rows, &[][..], false))
        } else {
            self.results
                .as_ref()
                .map(|r| (r.rows.iter().collect(), r.errors.as_slice(), r.more))
        }) else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Loading online mods…");
            });
            return None;
        };
        if !library.rules.empty() {
            rows.retain(|row| !crate::mod_menu::excluded(&library.rules, row));
        }
        let pagination = if self.tab == Tab::Browse { 37. } else { 0. };
        crate::scroll::show(egui::ScrollArea::vertical()
            .id_salt(("online mods", self.tab, self.revision, self.position().1))
            .max_height((ui.available_height() - pagination).max(0.0))
            .auto_shrink([false, false])
            , ui, |ui| {
                let before = self.folders.view;
                let has_folders = self.tab == Tab::Bookmarks && self.folders.cards(ui, library, grid, busy);
                if self.folders.view != before {
                    self.expanded = None;
                }
                if has_folders && !rows.is_empty() {
                    ui.separator();
                }
                if !errors.is_empty() {
                    for error in errors {
                        ui.label(RichText::new(error).color(colors(ui).error));
                    }
                    retry = ui
                        .add_enabled(!loading, egui::Button::new("Retry search"))
                        .clicked();
                } else if rows.is_empty() && !has_folders {
                    ui.label(
                        RichText::new(if self.tab == Tab::Bookmarks && self.folders.query.is_empty() {
                            "No bookmarks here. Right-click a mod to add it to a folder."
                        } else if self.tab == Tab::Bookmarks {
                            "No bookmarks found."
                        } else {
                            "No online mods match the search."
                        })
                        .color(colors(ui).muted),
                    );
                }
                cards(ui, grid, &rows, |ui, &row, kind| {
                    let marked = self.tab == Tab::Bookmarks || bookmarks.iter().any(|b| b.origin.matches(&row.origin));
                    let bookmark_label = if marked {
                        "Remove bookmark"
                    } else {
                        "Bookmark"
                    };
                    let installed = profile.mods.iter().position(|item| row.installed_as(item));

                    ui.push_id((row.origin.site, &row.origin.id), |ui| {
                        Frame::new()
                            .fill(colors(ui).panel)
                            .corner_radius(5)
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                let is_open = self
                                    .expanded
                                    .as_ref()
                                    .is_some_and(|details| details.matches(row));
                                let mut toggled = false;
                                if kind == Card::Grid {
                                    let top = ui.vertical(|ui| {
                                        let rect = grid_image(ui);
                                        if row.origin.site == Site::Crygup {
                                            let icon = crate::online_images::crygup_icon(ui.ctx(), &row.origin.id);
                                            paint_cover(ui, rect, &icon);
                                        } else {
                                            paint_thumbnail(
                                                ui,
                                                rect,
                                                row.thumbnail.as_deref(),
                                                &mut self.previews,
                                            );
                                        }
                                        ui.vertical(|ui| {
                                            ui.set_min_height(54.0);
                                            online_labels(
                                                ui,
                                                row,
                                                self.expanded
                                                    .as_ref()
                                                    .filter(|details| details.matches(row)),
                                            );
                                        });
                                    });
                                    let header =
                                        expand_hit_area(ui, top.response.rect, &row.name, is_open);
                                    toggled = header.clicked();
                                    header.context_menu(|ui| {
                                        crate::mod_menu::menu(
                                            ui,
                                            row,
                                            bookmarks, &library.bookmark_folders, &library.rules, packs, None,
                                            busy,
                                            installed.is_some(),
                                            &mut install,
                                        )
                                    });
                                }
                                ui.horizontal(|ui| {
                                    let expanded = self
                                        .expanded
                                        .as_ref()
                                        .filter(|details| details.matches(row));
                                    let header_width = (ui.available_width()
                                        - INSTALL_WIDTH
                                        - 24.0
                                        - 2.0 * ui.spacing().item_spacing.x)
                                        .max(0.0);
                                    let center = if kind == Card::Grid {
                                        let page = expanded
                                            .and_then(|details| details.page(row))
                                            .or_else(|| {
                                                row.page
                                                    .as_deref()
                                                    .filter(|url| online::is_https(url))
                                            });
                                        let page_width = if page.is_some() {
                                            MOD_ACTION_SIZE.x + ui.spacing().item_spacing.x
                                        } else {
                                            0.0
                                        };
                                        let (rect, _) = ui.allocate_exact_size(
                                            Vec2::new(header_width - page_width, 32.0),
                                            Sense::hover(),
                                        );
                                        if let Some(url) = page {
                                            open_page_button(ui, url);
                                        }
                                        rect.left_center() + Vec2::new(12.0, 0.0)
                                    } else {
                                        let header = ui.allocate_ui_with_layout(
                                            Vec2::new(header_width, 54.0),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.set_width(header_width);
                                                if row.origin.site == Site::Crygup {
                                                    let icon = crate::online_images::crygup_icon(ui.ctx(), &row.origin.id);
                                                    ui.image((icon.id(), Vec2::splat(46.0)));
                                                } else {
                                                    thumbnail(
                                                        ui,
                                                        row.thumbnail.as_deref(),
                                                        &mut self.previews,
                                                    );
                                                }
                                                ui.vertical(|ui| {
                                                    ui.set_max_width(
                                                        (ui.available_width() - 28.0).max(0.0),
                                                    );
                                                    online_labels(ui, row, expanded);
                                                });
                                            },
                                        );
                                        let response = expand_hit_area(
                                            ui,
                                            header.response.rect,
                                            &row.name,
                                            is_open,
                                        );
                                        toggled = response.clicked();
                                        response.context_menu(|ui| {
                                            crate::mod_menu::menu(
                                                ui,
                                                row,
                                                bookmarks, &library.bookmark_folders, &library.rules, packs, None,
                                                busy,
                                                installed.is_some(),
                                                &mut install,
                                            )
                                        });
                                        header.response.rect.right_center() - Vec2::new(12.0, 0.0)
                                    };
                                    let mark = ui
                                        .interact(
                                            egui::Rect::from_center_size(
                                                center,
                                                Vec2::new(22.0, 26.0),
                                            ),
                                            ui.id().with("bookmark"),
                                            Sense::click(),
                                        )
                                        .on_hover_ui(|ui| {
                                            ui.label(bookmark_label);
                                            if let Some(saved) = bookmarks.iter().find(|b| b.origin.matches(&row.origin)) {
                                                let folders = &library.bookmark_folders;
                                                ui.weak(folders.label(folders.location(saved)));
                                            }
                                            ui.weak("Right-click to choose a folder.");
                                        });
                                    mark.context_menu(|ui| {
                                        crate::mod_menu::menu(ui, row, bookmarks, &library.bookmark_folders, &library.rules, packs, None, busy, installed.is_some(), &mut install);
                                    });
                                    if !busy && mark.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                        ui.painter().rect_filled(
                                            mark.rect,
                                            5,
                                            colors(ui).accent.gamma_multiply(0.15),
                                        );
                                    }
                                    paint_bookmark(ui, center, marked);
                                    if !busy && mark.clicked() {
                                        install = Some(CatalogAction::Bookmark(row.clone()));
                                    }
                                    if let Some(action) = catalog_install_button(&mut self.sizes, ui, row, installed, busy, InstallLocation::Catalog) {
                                        install = Some(action);
                                    }
                                    if expand_arrow(ui, &row.name, is_open)
                                        || (toggled && !mark.clicked())
                                    {
                                        self.expanded = if is_open {
                                            None
                                        } else {
                                            Some(Expanded::open(ui, row))
                                        };
                                    }
                                });
                                if let Some(expanded) = self
                                    .expanded
                                    .as_mut()
                                    .filter(|details| details.matches(row))
                                {
                                    let closed = expanded.detail_view(ui, kind, row, library, root, busy, viewer, &mut self.previews, &mut self.sizes, &mut install);
                                    if closed
                                        || (kind == Card::Grid
                                            && matches!(
                                                install,
                                                Some(
                                                    CatalogAction::Install(_)
                                                        | CatalogAction::Uninstall(_)
                                                        | CatalogAction::FileBookmark(_, _)
                                                )
                                            ))
                                    {
                                        self.expanded = None;
                                    }
                                }
                            })
                    });
                });
            });
        if self.tab != Tab::Browse {
            return install;
        }
        let mut target = self.page;
        ui.horizontal(|ui| {
            if page_arrow(ui, false, !loading && self.page > 1) {
                target -= 1;
            }
            ui.label(format!("Page {}", self.page.max(1)));
            if page_arrow(ui, true, !loading && more) {
                target += 1;
            }
        });
        if retry {
            self.request(ui, 1, true);
        } else if target != self.page {
            self.request(ui, target, false);
        }
        install
    }
}

fn online_labels(ui: &mut Ui, row: &Listing, expanded: Option<&Expanded>) {
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.add(egui::Label::new(RichText::new(&row.name).strong()).truncate());
    if let Some(updated) = row.updated {
        let date = format!("Updated {}", updated.format("%b %-d, %Y"));
        ui.add(
            egui::Label::new(RichText::new(&date).size(12.0).color(colors(ui).muted)).truncate(),
        )
        .on_hover_text(date);
    }
    let author = expanded
        .and_then(|expanded| match &expanded.details {
            DetailState::Ready(details) => details.author.as_deref(),
            _ => None,
        })
        .or(row.author.as_deref());
    let info = [
        author.filter(|author| !author.is_empty()),
        (row.origin.site != Site::Crygup).then_some(row.origin.site.label()),
        Some(row.detail.as_str()).filter(|detail| !detail.is_empty()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("  ·  ");
    ui.add(egui::Label::new(RichText::new(info).size(12.0).color(colors(ui).muted)).truncate());
}
pub(super) fn catalog_search(
    ui: &mut Ui,
    width: f32,
    query: &mut String,
    hint: &str,
) -> egui::Response {
    crate::text_field(
        ui,
        [width, 34.0],
        TextEdit::singleline(query)
            .vertical_align(Align::Center)
            .margin(Margin::symmetric(10, 3))
            .hint_text(RichText::new(hint).size(16.0).color(colors(ui).muted))
            .char_limit(128),
    )
}

fn page_arrow(ui: &mut Ui, next: bool, enabled: bool) -> bool {
    let label = if next { "Next page" } else { "Previous page" };
    arrow(ui, next, enabled, label)
}

pub(super) fn arrow(ui: &mut Ui, next: bool, enabled: bool, label: &str) -> bool {
    let button = ui
        .add_enabled(
            enabled,
            egui::Button::new("").min_size(Vec2::new(32.0, 28.0)),
        )
        .on_hover_text(label);
    button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let x = if next { 1.0 } else { -1.0 };
    let center = button.rect.center();
    ui.painter().add(egui::Shape::line(
        vec![
            center + Vec2::new(-3.0 * x, -5.0),
            center + Vec2::new(3.0 * x, 0.0),
            center + Vec2::new(-3.0 * x, 5.0),
        ],
        ui.style().interact(&button).fg_stroke,
    ));
    button.clicked()
}

pub fn expand_hit_area(ui: &mut Ui, rect: egui::Rect, name: &str, open: bool) -> egui::Response {
    let header = ui
        .interact(rect, ui.id().with("details"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    header.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, open, name));
    header
}

pub fn expand_arrow(ui: &mut Ui, name: &str, open: bool) -> bool {
    let (rect, header) = ui.allocate_exact_size(Vec2::new(24.0, 32.0), Sense::click());
    let header = header.on_hover_cursor(egui::CursorIcon::PointingHand);
    header.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, open, name));
    let center = rect.center();
    if header.hovered() || header.has_focus() {
        ui.painter().rect_filled(rect, 4, colors(ui).hover);
    }
    let points = if open {
        [
            Vec2::new(-4.0, -2.0),
            Vec2::new(0.0, 2.0),
            Vec2::new(4.0, -2.0),
        ]
    } else {
        [
            Vec2::new(-2.0, -4.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(-2.0, 4.0),
        ]
    };
    ui.painter().add(egui::Shape::line(
        points.map(|point| center + point).to_vec(),
        Stroke::new(1.3_f32, colors(ui).muted),
    ));
    header.clicked()
}

fn paint_bookmark(ui: &Ui, center: egui::Pos2, marked: bool) {
    let color = if marked {
        colors(ui).accent
    } else {
        colors(ui).muted
    };
    let points = [
        (-4.5, -6.0),
        (4.5, -6.0),
        (4.5, 6.0),
        (0.0, 3.0),
        (-4.5, 6.0),
        (-4.5, -6.0),
    ]
    .map(|(x, y)| center + Vec2::new(x, y));
    if marked {
        let mut mesh = egui::Mesh::default();
        for &point in &points[..5] {
            mesh.colored_vertex(point, color);
        }
        mesh.indices.extend_from_slice(&[0, 1, 3, 1, 2, 3, 0, 3, 4]);
        ui.painter().add(mesh);
    }
    ui.painter().add(egui::Shape::line(
        points.to_vec(),
        Stroke::new(1.4_f32, color),
    ));
}

pub fn open_page_button(ui: &mut Ui, page: &str) {
    if icon_action(ui, "Open Mod Page", None) {
        ui.ctx().open_url(egui::OpenUrl::new_tab(page));
    }
}

pub(crate) fn icon_action(ui: &mut Ui, label: &str, bookmark: Option<bool>) -> bool {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(label.into(), font, egui::Color32::PLACEHOLDER);
    let icon_width = 12.0;
    let gap = 8.0;
    let label_size = galley.size();
    let width = (icon_width + gap + label_size.x + 20.0).max(MOD_ACTION_SIZE.x);
    let button = ui
        .add(egui::Button::new("").min_size(Vec2::new(width, MOD_ACTION_SIZE.y)))
        .on_hover_text(if bookmark.is_some() {
            label
        } else {
            "Open in your browser"
        });
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, button.enabled(), label)
    });
    let stroke = ui.style().interact(&button).fg_stroke;
    let painter = ui.painter();
    let content_left = button.rect.center().x - (icon_width + gap + label_size.x) / 2.0;
    let center = egui::pos2(content_left + 5.0, button.rect.center().y + 1.0);
    if let Some(marked) = bookmark {
        paint_bookmark(
            ui,
            egui::pos2(content_left + icon_width / 2.0, button.rect.center().y),
            marked,
        );
    } else {
        let point = |x, y| center + Vec2::new(x, y);
        ui.painter().add(egui::Shape::line(
            vec![
                point(0.0, -5.0),
                point(-5.0, -5.0),
                point(-5.0, 5.0),
                point(5.0, 5.0),
                point(5.0, 0.0),
            ],
            stroke,
        ));
        ui.painter()
            .line_segment([point(-1.0, 1.0), point(7.0, -7.0)], stroke);
        ui.painter().add(egui::Shape::line(
            vec![point(2.0, -7.0), point(7.0, -7.0), point(7.0, -2.0)],
            stroke,
        ));
    }
    painter.galley(
        egui::pos2(
            content_left + icon_width + gap,
            button.rect.center().y - label_size.y / 2.0,
        ),
        galley,
        stroke.color,
    );
    button.clicked()
}

fn thumbnail(ui: &mut Ui, url: Option<&str>, previews: &mut Previews) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
    paint_thumbnail(ui, rect, url, previews);
}

fn paint_thumbnail(ui: &Ui, rect: egui::Rect, url: Option<&str>, previews: &mut Previews) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let cover = rect.width() > 96.0;
    let image = url
        .and_then(
            |url| match previews.get(ui.ctx(), url, if cover { 530 } else { 96 }) {
                Preview::Ready(image) => Some(image),
                _ => None,
            },
        )
        .unwrap_or_else(|| previews.fallback(ui.ctx()));
    if cover {
        paint_cover(ui, rect, &image);
        return;
    }
    let size = image.size_vec2();
    let uv_size = Vec2::splat(size.x.min(size.y)) / size;
    let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), uv_size);
    ui.painter()
        .image(image.id(), rect, uv, egui::Color32::WHITE);
}
