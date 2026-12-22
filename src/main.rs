#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod deadlock;
mod discord_ipc;
mod invite_input;
mod invite_launch;
mod uninstall;
mod install;
mod recovery;
mod mod_config;
mod quick_chat;
mod community;
mod navigation;
mod online;
mod transfer;
mod online_images;
mod online_view;
mod party_clipboard;
mod presence;
mod profile;
mod interchange;
mod repairs;
mod account;
mod wardrobe;
mod mod_menu;
mod bookmarks;
#[path = "shared/model.rs"]
mod cloud;
mod review;
mod dropdown;
mod reorder;
mod performance;
mod scroll;
mod settings;
mod players;
mod modpacks;
mod tracking;
mod theme;
mod sound;
mod updates;
mod app_update;
mod vpk;
mod window;
mod skin_preview;

use deadlock::{Library, Processes, Profile};
use eframe::egui::{
    self, Align, Button, Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Frame,
    Layout, Margin, RichText, Stroke, TextEdit, Vec2, ViewportCommand,
};
use std::{
    collections::HashMap,
    env,
    fs::File,
    path::PathBuf,
    process::Command,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const BASE: Color32 = Color32::from_rgb(22, 24, 34);
const SIDE: Color32 = Color32::from_rgb(17, 18, 26);
const PANEL: Color32 = Color32::from_rgb(28, 31, 43);
const LINE: Color32 = Color32::from_rgb(55, 56, 69);
const GOLD: Color32 = Color32::from_rgb(232, 189, 125);
const IVORY: Color32 = Color32::from_rgb(248, 237, 219);
const MUTED: Color32 = Color32::from_rgb(168, 167, 184);
const RED: Color32 = Color32::from_rgb(244, 151, 142);
#[derive(Clone, Copy)]
struct Palette {
    primary: Color32,
    base: Color32,
    side: Color32,
    panel: Color32,
    control: Color32,
    line: Color32,
    text: Color32,
    muted: Color32,
    error: Color32,
    accent: Color32,
    hover: Color32,
    pressed: Color32,
    selected: Color32,
}
fn default_colors(dark: bool) -> Palette {
    let rgb = Color32::from_rgb;
    if dark {
        Palette {
            primary: GOLD,
            base: BASE,
            side: SIDE,
            panel: PANEL,
            control: rgb(53, 56, 72),
            line: LINE,
            text: IVORY,
            muted: MUTED,
            error: RED,
            accent: GOLD,
            hover: rgb(81, 72, 71),
            pressed: rgb(65, 53, 52),
            selected: rgb(65, 60, 73),
        }
    } else {
        Palette {
            primary: GOLD,
            base: rgb(246, 243, 237),
            side: rgb(235, 231, 223),
            panel: rgb(255, 253, 249),
            control: rgb(222, 215, 205),
            line: rgb(191, 185, 175),
            text: rgb(42, 37, 31),
            muted: rgb(95, 89, 82),
            error: rgb(155, 45, 38),
            accent: rgb(121, 77, 18),
            hover: rgb(211, 193, 165),
            pressed: rgb(200, 179, 148),
            selected: rgb(229, 213, 188),
        }
    }
}
fn colors(ui: &egui::Ui) -> Palette {
    palette(ui.ctx())
}

fn palette(ctx: &Context) -> Palette {
    default_colors(ctx.style().visuals.dark_mode)
}

const MOD_ACTION_SIZE: Vec2 = Vec2::new(132.0, 28.0);

struct Notice {
    text: String,
    error: bool,
    first_shown: Option<f64>,
}

impl Notice {
    fn new(text: String, error: bool) -> Self {
        Self { text, error, first_shown: None }
    }

    fn show(&mut self, ui: &mut egui::Ui) -> bool {
        let now = ui.input(|input| input.time);
        let elapsed = now - *self.first_shown.get_or_insert(now);
        let hold = 3.0;
        let fade = 0.45;
        if elapsed >= hold + fade {
            return false;
        }
        let opacity = if elapsed < hold {
            ui.ctx().request_repaint_after(Duration::from_secs_f64(hold - elapsed));
            1.0
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
            ((hold + fade - elapsed) / fade) as f32
        };
        let color = if self.error { colors(ui).error } else { colors(ui).muted };
        ui.add(egui::Label::new(RichText::new(&self.text).color(color.gamma_multiply(opacity))).truncate())
            .on_hover_text(&self.text);
        true
    }
}

fn main() -> eframe::Result {
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--quick-chat")) {
        if let (Some(pid), Some(log)) = (
            env::args_os().nth(2).and_then(|s| s.to_str()?.parse().ok()),
            env::args_os().nth(3),
        ) {
            quick_chat::run(pid, &PathBuf::from(log));
        }
        return Ok(());
    }
    if tracking::run_if_requested() { return Ok(()); }
    // Ignore the retired VPK's helper switch.
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--stat-tracker")) {
        return Ok(());
    }
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--discord-status")) {
        if let (Some(pid), Some(log)) = (
            env::args().nth(2).and_then(|s| s.parse().ok()),
            env::args_os().nth(3),
        ) {
            let _session = invite_launch::mark_helper(pid);
            presence::run(pid, &PathBuf::from(log));
        }
        return Ok(());
    }
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new(invite_launch::SWITCH)) {
        if let Ok(root) = invite_launch::data_dir()
            && let Err(error) = invite_launch::run(&root)
        {
            invite_launch::log_error(&root, &error);
        }
        return Ok(());
    }
    if install::run() { return Ok(()); }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/app-icon.png"))
        .expect("Invalid embedded app icon");
    let (restart, restarted) = mpsc::channel();
    let result = eframe::run_native(
        "lacrima",
        eframe::NativeOptions {
            window_builder: Some(Box::new(window::restore)),
            viewport: egui::ViewportBuilder::default()
                .with_decorations(false)
                .with_resizable(true)
                .with_icon(icon)
                .with_inner_size(window::DEFAULT_SIZE)
                .with_min_inner_size(window::MIN_SIZE),
            ..Default::default()
        },
        Box::new(|creation| {
            load_fonts(&creation.egui_ctx);
            let root = invite_launch::data_dir()?;
            let (lock, mut library) = deadlock::open_library(&root)?;
            if let Err(error) = invite_launch::register() {
                invite_launch::log_error(&root, &error);
            }
            theme::apply(&creation.egui_ctx, &library);
            let steam =
                deadlock::steam_root().ok_or("Steam is required to open lacrima.")?;
            if !library
                .install
                .as_deref()
                .is_some_and(deadlock::valid_install)
            {
                library.install = deadlock::detect(&steam);
            }
            if library.install.is_none() {
                return Err("Install Deadlock through Steam before opening lacrima.".into());
            }
            let brand = load_logo(&creation.egui_ctx, include_bytes!("../assets/lacrima-wordmark.png"));
            let native_window = window::install(creation)?;
            let mut app = App {
                recovery: Default::default(),
                install_retry: None,
                native_window,
                app_update: app_update::Updater::new(restart),
                _lock: lock,
                account: account::Panel::load(),
                tracking: Default::default(),
                wardrobe: Default::default(),
                modpacks: modpacks::Panel::default(),
                skin_preview: Default::default(),
                sound: Default::default(),
                root,
                library,
                steam: Some(steam),
                brand,
                settings_query: String::new(),
                query: String::new(),
                filter: Filter::All,
                page: Page::InstalledMods,
                history: Default::default(),
                online: online_view::Catalog::default(),
                presets: performance::Catalog::default(),
                installed_sources: Vec::new(),
                installed_media: online_view::InstalledMedia::default(),
                updates: updates::Updates::default(),
                repairs: Default::default(),
                review: Default::default(),
                reorder: None,
                installed_manifests: HashMap::new(),
                install_choices: None,
                pack_decision: None,
                config_mods: None,
                config_editor: None,
                focus_config: false,
                confirm_remove: None,
                new_profile: None,
                open_picker: false,
                profile_name: None,
                delete_profile: None,
                share_dialog: None,
                migration: None,
                notice: None,
                work: None,
                transfer: None,
                close_after_transfer: false,
                status: deadlock::processes().ok(),
                checked: Instant::now(),
            };
            app.restore_updated_page();
            Ok(Box::new(app))
        }),
    );
    if let Ok(launch) = restarted.try_recv() {
        launch.reopen();
    }
    if let Err(error) = &result {
        rfd::MessageDialog::new()
            .set_title("lacrima")
            .set_description(error.to_string())
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
    result
}

fn style(ctx: &Context) {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let mut settings = (*ctx.style_of(theme)).clone();
        let p = default_colors(theme == egui::Theme::Dark);
        settings.visuals = if theme == egui::Theme::Dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        settings.visuals.override_text_color = Some(p.text);
        settings.visuals.panel_fill = p.base;
        settings.visuals.window_fill = p.panel;
        settings.visuals.extreme_bg_color = p.side;
        settings.visuals.window_stroke = Stroke::new(1.0_f32, p.line);
        settings.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.line);
        settings.visuals.hyperlink_color = p.accent;
        settings.visuals.widgets.inactive.bg_fill = p.control;
        settings.visuals.widgets.inactive.weak_bg_fill = p.control;
        settings.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
        settings.visuals.widgets.open.bg_stroke = Stroke::NONE;
        settings.visuals.widgets.open.weak_bg_fill = p.hover;
        settings.visuals.widgets.open.bg_fill = p.hover;
        settings.visuals.widgets.hovered.bg_fill = p.hover;
        settings.visuals.widgets.hovered.weak_bg_fill = p.hover;
        settings.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        settings.visuals.widgets.active.bg_stroke = Stroke::NONE;
        settings.visuals.widgets.active.bg_fill = p.pressed;
        settings.visuals.widgets.active.weak_bg_fill = p.pressed;
        for widget in [
            &mut settings.visuals.widgets.inactive,
            &mut settings.visuals.widgets.hovered,
            &mut settings.visuals.widgets.active,
            &mut settings.visuals.widgets.open,
        ] {
            widget.expansion = 0.0;
        }
        settings.visuals.selection.bg_fill = p.selected;
        settings.spacing.item_spacing = Vec2::new(8.0, 9.0);
        settings.spacing.button_padding = Vec2::new(11.0, 6.0);
        ctx.set_style_of(theme, settings);
    }
}

fn load_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let heading = FontFamily::Name("Heading".into());
    let mut fallbacks = fonts.families[&FontFamily::Proportional].clone();
    if let Some(data) = env::var_os("WINDIR")
        .and_then(|dir| std::fs::read(PathBuf::from(dir).join("Fonts/georgia.ttf")).ok())
    {
        fonts
            .font_data
            .insert("georgia".into(), FontData::from_owned(data).into());
        fallbacks.insert(0, "georgia".into());
    }
    fonts.families.insert(heading, fallbacks);
    ctx.set_fonts(fonts);
}

fn title(text: &str, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, FontFamily::Name("Heading".into())))
}

fn primary<'a>(ui: &egui::Ui, text: &'a str) -> Button<'a> {
    Button::new(RichText::new(text).strong().color(SIDE)).fill(colors(ui).primary)
}

fn primary_action(ui: &mut egui::Ui, label: &str, size: Vec2, enabled: bool) -> egui::Response {
    ui.scope(|ui| {
        let fill = colors(ui).primary;
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = fill;
        widgets.hovered.weak_bg_fill = fill.lerp_to_gamma(egui::Color32::WHITE, 0.24);
        widgets.active.weak_bg_fill = fill.lerp_to_gamma(crate::SIDE, 0.14);
        ui.add_enabled(enabled, egui::Button::new(RichText::new(label).strong().color(crate::SIDE)).min_size(size))
    }).inner
}

#[derive(Clone, Copy, PartialEq)]
enum Filter {
    All,
    Enabled,
    Disabled,
}

impl Filter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Enabled => "Enabled",
            Self::Disabled => "Disabled",
        }
    }

    fn picker(&mut self, ui: &mut egui::Ui, width: f32) {
        dropdown::Dropdown::from_id_salt("mod status filter")
            .width(width)
            .selected_text(self.label())
            .show_ui(ui, |ui| {
                mod_menu::menu_style(ui, false);
                for filter in [Self::All, Self::Enabled, Self::Disabled] {
                    let selected = *self == filter;
                    let row = ui.add(mod_menu::row(filter.label()));
                    row.widget_info(|| egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel, row.enabled(), selected, filter.label(),
                    ));
                    if selected {
                        let center = row.rect.right_center() - egui::vec2(16., 0.);
                        let points = [(-5., 0.), (-1.5, 3.5), (5., -4.)]
                            .map(|(x, y)| center + egui::vec2(x, y));
                        ui.painter().add(egui::Shape::line(points.to_vec(), Stroke::new(1.8_f32, colors(ui).accent)));
                    }
                    if row.clicked() {
                        *self = filter;
                        ui.close();
                    }
                }
            });
    }
}

enum ShareDialog {
    File(bool),
    Export(bool),
    Import(String, Option<String>),
    Code(String),
}

enum NameAction {
    Rename,
    Duplicate,
    Import(profile::Incoming),
}
struct ProfileName {
    action: NameAction,
    index: usize,
    name: String,
}

enum WorkUpdate {
    ModLink(String),
    Modpacks(modpacks::Reply),
    Migration(interchange::Preview),
    Incoming(profile::Incoming),
    Shared(String),
    ImportFailed(String, String),
    Done(Option<Library>, String),
    Choose(online::Download),
    PackDecision(Box<modpacks::apply::Decision>),
}

type WorkResult = Result<WorkUpdate, String>;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Wardrobe,
    Modpacks,
    SoundEditor,
    PlayerLookup,
    Autoexec,
    Help,
    InstalledMods,
    OnlineMods,
    Settings,
    ConfigEditor,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::InstalledMods => "Installed Mods",
            Self::Wardrobe => "Wardrobe",
            Self::Modpacks => "Modpacks",
            Self::SoundEditor => "Sound Editor",
            Self::PlayerLookup => "Player lookup",
            Self::OnlineMods => "Online Mods",
            Self::Settings => "Settings",
            Self::Help => "Help",
            Self::ConfigEditor => "Config Editor",
            Self::Autoexec => "Autoexec",
        }
    }
}

struct App {
    recovery: recovery::Recovery,
    install_retry: Option<(online::Listing, Option<String>)>,
    native_window: window::NativeWindow,
    skin_preview: skin_preview::Viewer,
    app_update: app_update::Updater,
    wardrobe: wardrobe::Wardrobe,
    modpacks: modpacks::Panel,
    sound: sound::Editor,
    account: account::Panel,
    tracking: tracking::Panel,
    _lock: File,
    root: PathBuf,
    library: Library,
    steam: Option<PathBuf>,
    brand: egui::TextureHandle,
    settings_query: String,
    query: String,
    filter: Filter,
    page: Page,
    history: navigation::History,
    online: online_view::Catalog,
    presets: performance::Catalog,
    installed_sources: Vec<Option<online::Site>>,
    installed_media: online_view::InstalledMedia,
    updates: updates::Updates,
    repairs: repairs::Checks,
    review: review::Panel,
    reorder: Option<reorder::Draft>,
    installed_manifests: HashMap<String, Option<mod_config::Manifest>>,
    install_choices: Option<online::Download>,
    pack_decision: Option<Box<modpacks::apply::Decision>>,
    config_mods: Option<Vec<mod_config::Manifest>>,
    config_editor: Option<(String, Option<mod_config::Store>)>,
    focus_config: bool,
    confirm_remove: Option<usize>,
    new_profile: Option<String>,
    open_picker: bool,
    profile_name: Option<ProfileName>,
    delete_profile: Option<usize>,
    share_dialog: Option<ShareDialog>,
    migration: Option<interchange::Preview>,
    notice: Option<Notice>,
    work: Option<mpsc::Receiver<WorkResult>>,
    transfer: Option<transfer::Progress>,
    close_after_transfer: bool,
    status: Option<Processes>,
    checked: Instant,
}

impl App {
    fn start(&mut self, ctx: &Context, task: impl FnOnce() -> WorkResult + Send + 'static) {
        let (send, receive) = mpsc::channel();
        self.install_retry = None;
        self.work = Some(receive);
        self.transfer = None;
        self.notice = None;
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = send.send(task());
            ctx.request_repaint();
        });
    }

    fn start_transfer(&mut self, ctx: &Context, task: impl FnOnce(transfer::Progress) -> WorkResult + Send + 'static) {
        let progress = transfer::Progress::interactive();
        let worker = progress.clone();
        self.start(ctx, move || task(worker));
        self.transfer = Some(progress);
    }

    fn download(&mut self, ctx: &Context, listing: online::Listing) {
        let root = self.root.clone();
        let library = self.library.clone();
        let retry = listing.clone();
        self.start_transfer(ctx, move |progress| {
            let download = online::Download::fetch(listing, &library.profile().mods, &progress)
                .map_err(|error| error.to_string())?;
            if download.packages.len() == 1 {
                install_download(root, library, download, 0, &progress)
            } else {
                progress.installing().map_err(|e| e.to_string())?;
                Ok(WorkUpdate::Choose(download))
            }
        });
        self.install_retry = Some((retry,None));
    }

    fn choose_package(&mut self, ctx: &Context) {
        let Some(download) = &self.install_choices else {
            return;
        };
        let dialog = egui::Modal::new(egui::Id::new("download packages")).show(ctx, |ui| {
            ui.heading(&download.listing.name);
            ui.label("Choose a VPK to install.");
            let mut selected = None;
            crate::scroll::show(egui::ScrollArea::vertical()
                .max_height(300.0)
                , ui, |ui| {
                    for (index, package) in download.packages.iter().enumerate() {
                        if ui.button(package).clicked() {
                            selected = Some(index);
                        }
                    }
                });
            (selected, ui.button("Cancel").clicked())
        });
        if let Some(index) = dialog.inner.0 {
            let root = self.root.clone();
            let library = self.library.clone();
            let download = self.install_choices.take().unwrap();
            let retry = download.listing.clone();
            self.start_transfer(ctx, move |progress| {
                install_download(root, library, download, index, &progress)
            });
            self.install_retry = Some((retry,None));
        } else if dialog.inner.1 || dialog.should_close() {
            self.install_choices = None;
        }
    }

    fn import(&mut self, ctx: &Context) {
        if let Some(paths) = rfd::FileDialog::new().add_filter("Valve packages", &["vpk"]).pick_files() {
            self.import_files(ctx, paths);
        }
    }

    fn import_files(&mut self, ctx: &Context, paths: Vec<PathBuf>) {
        let root = self.root.clone();
        let mut library = self.library.clone();
        self.start(ctx, move || {
            let count = paths.len();
            let mut errors = Vec::new();
            for path in paths {
                let valid = path.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("vpk"));
                let result = if valid { deadlock::import(&root, &mut library, &path) } else { Err("Choose a VPK file.".into()) };
                if let Err(error) = result {
                    errors.push(format!(
                        "{}: {error}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ));
                }
            }
            let imported = count - errors.len();
            let message = if errors.is_empty() {
                format!(
                    "Added {imported} VPK{}.",
                    if imported == 1 { "" } else { "s" }
                )
            } else {
                format!("Added {imported} of {count} VPKs. {}", errors.join("\n"))
            };
            Ok(WorkUpdate::Done(Some(library), message))
        });
    }

    fn transfer_profile(&mut self, ctx: &Context, include_local: Option<bool>) {
        let root = self.root.clone();
        let mut library = self.library.clone();
        self.start(ctx, move || {
            let picker = rfd::FileDialog::new().add_filter("Deadlock profile ZIP", &["zip"]);
            if let Some(include_local) = include_local {
                if !include_local {
                    library.mods_mut().retain(|item| item.origin.is_some());
                }
                let Some(path) = picker.set_file_name("deadlock-profile.zip").save_file() else {
                    return Ok(WorkUpdate::Done(None, String::new()));
                };
                profile::export(&root, library.profile(), &path)
                    .map_err(|error| error.to_string())?;
                Ok(WorkUpdate::Done(
                    None,
                    format!("Exported {}.", library.profile().name),
                ))
            } else {
                let Some(path) = picker.pick_file() else {
                    return Ok(WorkUpdate::Done(None, String::new()));
                };
                profile::Incoming::open(path, None)
                    .map(WorkUpdate::Incoming)
                    .map_err(|e| e.to_string())
            }
        });
    }

    fn select_profile(&mut self, next: Library) {
        match deadlock::save(&self.root, &next) {
            Ok(()) => {
                self.library = next;
                self.confirm_remove = None;
                self.notice = None;
                if self.page == Page::ConfigEditor {
                    self.load_config_mods();
                }
            }
            Err(error) => {
                self.notice = Some(crate::Notice::new(error.to_string(), true));
            }
        }
    }

    fn footer(&mut self, ctx: &Context, busy: bool) {
        egui::TopBottomPanel::bottom("profiles")
            .frame(
                Frame::new()
                    .fill(palette(ctx).side)
                    .inner_margin(Margin::symmetric(17, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!busy && self.confirm_remove.is_none() && self.reorder.is_none(), |ui| {
                        let active = self.library.active;
                        let mut selected = active;
                        crate::dropdown::Dropdown::from_id_salt("profile picker")
                            .selected_text(&self.library.profile().name)
                            .width(147.0)
                            .truncate()
                            .show_ui(ui, |ui| {
                                for (index, profile) in self.library.profiles.iter().enumerate() {
                                    ui.selectable_value(&mut selected, index, &profile.name);
                                }
                                ui.separator();
                                if ui.button("New profile").clicked() {
                                    self.new_profile = Some(String::new());
                                    ui.memory_mut(|memory| {
                                        memory.request_focus(egui::Id::new("profile name"))
                                    });
                                    ui.close();
                                }
                            });
                        if selected != active {
                            let mut next = self.library.clone();
                            next.active = selected;
                            self.select_profile(next);
                        }
                        ui.separator();
                        crate::dropdown::menu(&ui.button("Export/Import profile")).show(|ui| {
                            if ui.button("Export as code").clicked() {
                                self.share_dialog = Some(ShareDialog::Export(false));
                                ui.close();
                            }
                            if ui.button("Import from code").clicked() {
                                self.share_dialog = Some(ShareDialog::Import(String::new(), None));
                                ui.close();
                            }
                            if ui.button("Export as file").clicked() {
                                ui.close();
                                self.share_dialog = Some(ShareDialog::File(true));
                            }
                            if ui.button("Import from file").clicked() {
                                ui.close();
                                self.transfer_profile(ctx, None);
                            }
                            if ui.button("Import from another manager").clicked() {
                                ui.close();
                                self.migration = Some(Default::default());
                            }
                        });
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.app_update_button(ui);
                        if busy {
                            if !self.transfer.as_ref().is_some_and(|p| p.show(ui)) {
                                ui.label("Working");
                                ui.spinner();
                            }
                        } else if !self.app_update.show_status(ui)
                            && let Some(notice) = &mut self.notice
                            && !notice.show(ui)
                        {
                            self.notice = None;
                        }
                    });
                });
            });
    }

    fn share_profile_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.share_dialog.take() else {
            return;
        };
        let mut submit = false;
        let response = profile_modal(ctx,"share profile").show(ctx, |ui| {
            profile_modal_size(ui);
            let title = match &dialog {
                ShareDialog::File(_) => "Export profile as a file",
                ShareDialog::Export(_) => "Export profile as a code",
                ShareDialog::Import(..) => "Import profile from a code",
                ShareDialog::Code(_) => "Profile code",
            };
            ui.heading(title);
            ui.separator();
            match &mut dialog {
                ShareDialog::File(local) => { ui.checkbox(local, "Include local mod files"); }
                ShareDialog::Export(local) => {
                    ui.label("Online mods download from their source on import.");
                    ui.checkbox(local, "Include local mod files");
                    ui.label("Anyone with the code can download this profile and its included files for 24 hours.");
                }
                ShareDialog::Import(code, error) => {
                    Frame::new().fill(colors(ui).side).corner_radius(4).inner_margin(Margin::symmetric(12,9)).show(ui, |ui| {
                        if ui.add(TextEdit::singleline(code).desired_width(ui.available_width()).frame(false)
                            .font(FontId::proportional(16.0))
                            .hint_text(RichText::new("Enter the profile code").font(FontId::proportional(15.0)).color(colors(ui).muted))
                            .char_limit(64)).changed() { *error = None; }
                    });
                    if !code.is_empty() && profile::normalize_code(code).is_none() {
                        ui.colored_label(colors(ui).error, "Invalid profile code format.");
                    } else if let Some(message) = error {
                        ui.colored_label(colors(ui).error, message.as_str());
                    }
                }
                ShareDialog::Code(code) => {
                    ui.monospace(&*code);
                    ui.label("Expires 24 hours after creation.");
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                match &dialog {
                    ShareDialog::Code(code) => {
                        if ui.button("Copy code").clicked() { ctx.copy_text(code.clone()); }
                    }
                    ShareDialog::Import(code, _) => submit = ui.add_enabled(profile::normalize_code(code).is_some(), primary(ui, "Import")).clicked(),
                    ShareDialog::File(_) => submit = ui.add(primary(ui, "Choose file")).clicked(),
                    ShareDialog::Export(_) => submit = ui.add(primary(ui, "Create code")).clicked(),
                }
                ui.button("Close").clicked()
            }).inner
        });
        if submit {
            if let ShareDialog::File(include_local) = dialog {
                self.transfer_profile(ctx, Some(include_local));
                return;
            }
            let root = self.root.clone();
            let library = self.library.clone();
            self.start(ctx, move || match dialog {
                ShareDialog::Export(local) => profile::share(&root, library.profile(), local)
                    .map(WorkUpdate::Shared)
                    .map_err(|e| e.to_string()),
                ShareDialog::Import(code, _) => match profile::receive(&code) {
                    Ok(incoming) => Ok(WorkUpdate::Incoming(incoming)),
                    Err(error) => Ok(WorkUpdate::ImportFailed(code, error.to_string())),
                },
                ShareDialog::File(_) | ShareDialog::Code(_) => unreachable!(),
            });
        } else if !response.inner && !response.should_close() {
            self.share_dialog = Some(dialog);
        }
    }

    fn name_dialog(&mut self, ctx: &Context) {
        let Some(mut edit) = self.profile_name.take() else {
            return;
        };
        let verb = match edit.action {
            NameAction::Rename => "Rename",
            NameAction::Duplicate => "Duplicate",
            NameAction::Import(_) => "Import",
        };
        let response = profile_modal(ctx, "name profile").show(ctx, |ui| {
            profile_modal_size(ui);
            ui.heading(format!("{verb} profile"));
            if !matches!(edit.action, NameAction::Import(_)) {
                let old = edit.index;
                ui.horizontal(|ui| {
                    dropdown::Dropdown::from_id_salt("Profile")
                        .selected_text(&self.library.profiles[edit.index].name)
                        .show_ui(ui, |ui| {
                            for (i, p) in self.library.profiles.iter().enumerate() {
                                ui.selectable_value(&mut edit.index, i, &p.name);
                            }
                        });
                    ui.label("Profile");
                });
                if old != edit.index {
                    let name = &self.library.profiles[edit.index].name;
                    edit.name = if matches!(edit.action, NameAction::Duplicate) {
                        profile::unique_name(&self.library, name)
                    } else {
                        name.clone()
                    };
                }
            }
            ui.label("Profile name");
            text_field(
                ui,
                [ui.available_width(), 32.0],
                TextEdit::singleline(&mut edit.name),
            );
            ui.horizontal(|ui| {
                (
                    ui.add_enabled(!edit.name.trim().is_empty(), primary(ui, verb))
                        .clicked(),
                    ui.button("Cancel").clicked(),
                )
            })
            .inner
        });
        if response.inner.0 {
            let mut library = self.library.clone();
            match edit.action {
                NameAction::Rename => {
                    library.profiles[edit.index].name.clear();
                    library.profiles[edit.index].name = profile::unique_name(&library, &edit.name);
                    self.select_profile(library);
                }
                action => {
                    let root = self.root.clone();
                    self.start_transfer(ctx, move |progress| {
                        match action {
                            NameAction::Duplicate => {
                                profile::duplicate(&root, &mut library, edit.index, &edit.name)
                            }
                            NameAction::Import(archive) => {
                                archive.install(&root, &mut library, &edit.name, &progress)
                            }
                            NameAction::Rename => unreachable!(),
                        }
                        .map_err(|e| e.to_string())?;
                        Ok(WorkUpdate::Done(Some(library), String::new()))
                    });
                }
            }
        } else if !response.inner.1 && !response.should_close() {
            self.profile_name = Some(edit);
        }
    }

    fn profile_picker(&mut self, ctx: &Context) {
        if !self.open_picker {
            return;
        }
        let dialog = profile_modal(ctx, "manage profiles").show(ctx, |ui| {
            profile_modal_size(ui);
            if let Some(index) = self.delete_profile {
                ui.heading("Delete profile");
                ui.label(format!(
                    "Delete {} and its installed mods?",
                    self.library.profiles[index].name
                ));
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        self.delete_profile = None;
                    }
                    if ui.add(primary(ui, "Delete profile")).clicked() {
                        self.delete_profile = None;
                        if let Err(e) =
                            deadlock::delete_profile(&self.root, &mut self.library, index)
                        {
                            self.notice = Some(crate::Notice::new(e.to_string(), true));
                        }
                    }
                });
                return;
            }
            ui.heading("Change Profile");
            ui.separator();
            let mut selected = None;
            crate::scroll::show(egui::ScrollArea::vertical()
                .max_height(ctx.content_rect().height() * 0.48)
                , ui, |ui| {
                    for (index, profile) in self.library.profiles.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui
                                .add_sized(
                                    [ui.available_width() - 82.0, 34.0],
                                    Button::selectable(index == self.library.active, &profile.name)
                                        .truncate(),
                                )
                                .clicked()
                            {
                                selected = Some(index);
                            }
                            if ui
                                .add_enabled(self.library.profiles.len() > 1, Button::new("Delete"))
                                .clicked()
                            {
                                self.delete_profile = Some(index);
                            }
                        });
                    }
                });
            if let Some(index) = selected {
                let mut next = self.library.clone();
                next.active = index;
                self.select_profile(next);
                self.open_picker = false;
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add(primary(ui, "Create Profile")).clicked() {
                    self.open_picker = false;
                    self.new_profile = Some(String::new());
                    ui.memory_mut(|m| m.request_focus(egui::Id::new("profile name")));
                }
                if ui.button("Close").clicked() {
                    self.open_picker = false;
                }
            });
        });
        if dialog.should_close() {
            self.open_picker = false;
            self.delete_profile = None;
        }
    }

    fn profile_dialog(&mut self, ctx: &Context) {
        let Some(name) = &mut self.new_profile else {
            return;
        };
        let dialog = profile_modal(ctx, "new profile").show(ctx, |ui| {
            profile_modal_size(ui);
            ui.heading("New profile");
            let input = text_field(
                ui,
                [ui.available_width(), 32.0],
                TextEdit::singleline(name)
                    .id(egui::Id::new("profile name"))
                    .hint_text("Profile name")
                    .char_limit(64),
            );
            let submit =
                input.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                let cancel = ui.button("Cancel").clicked();
                let valid = !name.trim().is_empty();
                let create =
                    ui.add_enabled(valid, primary(ui, "Create")).clicked() || (valid && submit);
                (cancel, create)
            })
            .inner
        });
        let (cancel, create) = dialog.inner;
        if cancel || dialog.should_close() {
            self.new_profile = None;
        } else if create {
            let mut next = self.library.clone();
            next.profiles.push(Profile {
                pack_revisions: Default::default(),
                saved_modpacks: Default::default(),
                sounds: Default::default(),
                graphics: Default::default(),
                autoexec: Default::default(),
                name: profile::unique_name(&self.library, name),
                mods: Vec::new(),
            });
            next.active = next.profiles.len() - 1;
            match deadlock::install_bundles(&self.root, &mut next) {
                Ok(()) => self.select_profile(next),
                Err(e) => {
                    self.notice = Some(crate::Notice::new(e.to_string(), true));
                    return;
                }
            }
            self.new_profile = None;
        }
    }
    fn launch(&mut self, ctx: &Context, modded: bool) {
        self.tracking.stop_full_history();
        let (Some(steam), Some(install)) = (self.steam.clone(), self.library.install.clone())
        else {
            self.page = Page::Settings;
            self.config_editor = None;
            return;
        };
        let profile = self.library.profile().clone();
        self.config_editor = None;
        let root = self.root.clone();
        self.start(ctx, move || {
            deadlock::launch(&root, &steam, &install, &profile, modded)
                .map_err(|error| error.to_string())?;
            Ok(WorkUpdate::Done(
                None,
                if modded {
                    "Started the modded session."
                } else if profile.autoexec.enabled_for_vanilla() {
                    "Started the vanilla session with Autoexec."
                } else {
                    "Sent the vanilla launch request to Steam."
                }
                .into(),
            ))
        });
    }

    fn save_install(&mut self, path: PathBuf) {
        if !deadlock::valid_install(&path) {
            self.notice = Some(crate::Notice::new(
                "Choose the Deadlock folder that contains the game folder.".into(),
                true,
            ));
            return;
        }
        let mut next = self.library.clone();
        next.install = Some(path);
        match deadlock::save(&self.root, &next) {
            Ok(()) => {
                self.library = next;
                self.notice = Some(crate::Notice::new("Saved the game folder.".into(), false));
            }
            Err(error) => self.notice = Some(crate::Notice::new(error.to_string(), true)),
        }
    }

    fn sidebar(&mut self, ctx: &Context, busy: bool, running: bool) {
        egui::SidePanel::left("sidebar")
            .exact_width(216.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(palette(ctx).side)
                    .inner_margin(Margin::symmetric(20, if ctx.available_rect().height() < 460. { 10 } else { 20 })),
            )
            .show(ctx, |ui| {
                if self.reorder.is_some() { ui.disable(); }
                let compact = ui.available_height() < 560.0;
                if compact {
                    ui.spacing_mut().item_spacing.y = 2.0;
                }
                let width = ui.available_width();
                let brand = self.brand.size_vec2();
                let brand = brand * (width.min(if compact { 122. } else { 176. }) / brand.x);
                let (space, region) =
                    ui.allocate_exact_size(Vec2::new(width, brand.y), egui::Sense::hover());
                region.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Image, true, "lacrima"));
                ui.painter().image(
                    self.brand.id(),
                    egui::Rect::from_center_size(space.center(), brand),
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    colors(ui).text,
                );
                ui.add_space((if compact { 10. } else { 20. }) - ui.spacing().item_spacing.y);
                ui.add_enabled_ui(!busy && !running && self.library.install.is_some(), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 1.0;
                        let (main, arrow) = ui
                            .scope(|ui| {
                                let fill = colors(ui).primary;
                                let widgets = &mut ui.visuals_mut().widgets;
                                widgets.inactive.bg_fill = fill;
                                widgets.inactive.weak_bg_fill = fill;
                                widgets.inactive.bg_stroke = Stroke::NONE;
                                widgets.hovered.bg_fill = fill.lerp_to_gamma(Color32::WHITE, 0.24);
                                widgets.hovered.weak_bg_fill = widgets.hovered.bg_fill;
                                widgets.active.bg_fill = fill.lerp_to_gamma(SIDE, 0.14);
                                widgets.active.weak_bg_fill = widgets.active.bg_fill;
                                let main = ui.add(
                                    Button::new(
                                        RichText::new("▶  Start modded")
                                            .size(14.0)
                                            .strong()
                                            .color(SIDE),
                                    )
                                    .min_size(Vec2::new(width - 39.0, 38.0))
                                    .corner_radius(
                                        egui::CornerRadius {
                                            nw: 6,
                                            sw: 6,
                                            ne: 0,
                                            se: 0,
                                        },
                                    ),
                                );
                                let arrow = ui
                                    .add(
                                        Button::new("")
                                            .min_size(Vec2::new(38.0, 38.0))
                                            .corner_radius(egui::CornerRadius {
                                                nw: 0,
                                                sw: 0,
                                                ne: 6,
                                                se: 6,
                                            }),
                                    )
                                    .on_hover_text("Launch options");
                                arrow.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        arrow.enabled(),
                                        "Launch options",
                                    )
                                });
                                let center = arrow.rect.center();
                                ui.painter().add(egui::Shape::convex_polygon(
                                    vec![
                                        center + Vec2::new(-4.5, -2.0),
                                        center + Vec2::new(4.5, -2.0),
                                        center + Vec2::new(0.0, 3.0),
                                    ],
                                    SIDE,
                                    Stroke::NONE,
                                ));
                                (main, arrow)
                            })
                            .inner;
                        if main.clicked() {
                            self.launch(ctx, true);
                        }
                        egui::Popup::menu(&arrow)
                            .align(egui::RectAlign::BOTTOM_END)
                            .frame(Frame::popup(ui.style()).inner_margin(0).stroke(Stroke::NONE))
                            .show(|ui| {
                                let width = arrow.rect.right() - main.rect.left();
                                ui.set_width(width);
                                if ui.add_sized([width, 36.0], Button::new("▶  Start vanilla")
                                    .corner_radius(6)).clicked() {
                                    ui.close();
                                    self.launch(ctx, false);
                                }
                            });
                    });
                });
                if compact {
                    // Leave room for the three fixed actions, even when the user zooms in.
                    crate::scroll::show(egui::ScrollArea::vertical()
                        .max_height((ui.available_height() - 88.).max(24.))
                        .min_scrolled_height(24.)
                        .auto_shrink([false, true])
                        , ui, |ui| self.sidebar_pages(ui));
                } else {
                    self.sidebar_pages(ui);
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    if sidebar_item(ui, "Settings", SidebarIcon::Gear, self.page == Page::Settings, true).clicked() {
                        self.page = Page::Settings;
                        self.config_editor = None;
                    }
                    if sidebar_item(ui, "Help", SidebarIcon::Help, self.page == Page::Help, true).clicked() {
                        self.page = Page::Help;
                        self.config_editor = None;
                    }
                    if sidebar_item(ui, self.account.label(), SidebarIcon::Account(self.account.photo(), self.account.attention()), self.account.open, !busy).on_hover_text(self.account.hint()).clicked() {
                        self.open_account(ctx);
                    }
                });
            });
    }

    fn sidebar_pages(&mut self, ui: &mut egui::Ui) {
        sidebar_section(ui, "Mods");
        let mod_update = self.page != Page::InstalledMods
            && !self.updates.available.is_empty() && !self.updates.dismissed;
        for (page, icon) in [
            (Page::InstalledMods, SidebarIcon::Installed(mod_update)),
            (Page::OnlineMods, SidebarIcon::Globe),
            (Page::Wardrobe, SidebarIcon::Wardrobe),
            (Page::Modpacks, SidebarIcon::Modpacks),
        ] {
            let mut item = sidebar_item(ui, page.title(), icon, self.page == page, true);
            if page == Page::InstalledMods && mod_update {
                item = item.on_hover_text(self.updates.label());
            }
            if item.clicked() {
                self.page = page;
                self.config_editor = None;
            }
        }
        sidebar_section(ui, "Tools");
        for (page, icon) in [
            (Page::ConfigEditor, SidebarIcon::Sliders),
            (Page::SoundEditor, SidebarIcon::Sound),
            (Page::PlayerLookup, SidebarIcon::Account(None, false)),
            (Page::Autoexec, SidebarIcon::Terminal),
        ] {
            if sidebar_item(ui, page.title(), icon, self.page == page, true).clicked()
                && self.page != page
            {
                self.page = page;
                self.config_editor = None;
                if page == Page::ConfigEditor {
                    self.load_config_mods();
                }
            }
        }
    }

    fn update_banner(&mut self, ctx: &Context, ui: &mut egui::Ui, busy: bool) {
        let count = self.updates.available.len();
        if count == 0 || self.updates.dismissed {
            self.updates.preview_open = false;
            return;
        }
        let mut updates = Vec::new();
        let label = self.updates.label();
        Frame::new()
            .fill(colors(ui).primary)
            .corner_radius(5)
            .inner_margin(Margin::symmetric(12, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 32.0),
                    Layout::left_to_right(Align::Center), |ui| {
                    let summary = ui.add(Button::new(RichText::new(label).color(SIDE).underline())
                        .frame(false).min_size(Vec2::new(0.0, 32.0)))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Show available updates");
                    if summary.clicked() {
                        self.updates.preview_open = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(Button::new(RichText::new("×").color(SIDE).size(17.0)).frame(false)
                                .min_size(Vec2::splat(24.0)))
                            .on_hover_text("Dismiss")
                            .clicked()
                        {
                            self.updates.dismissed = true;
                        }
                        if ui.add_enabled(!busy, Button::new("Update all")
                            .min_size(Vec2::new(94.0, 32.0)).corner_radius(5)).clicked() {
                            updates = self.updates.available.clone();
                        }
                    });
                });
            });
        ui.add_space(7.0);
        if self.updates.preview_open {
            let dialog = profile_modal(ctx, "mod updates").show(ctx, |ui| {
                profile_modal_size(ui);
                ui.horizontal(|ui| {
                    ui.heading("Available updates");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add_sized([30.0, 30.0], Button::new(RichText::new("×").size(19.0)))
                            .on_hover_text("Close").clicked() {
                            self.updates.preview_open = false;
                        }
                    });
                });
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.spacing_mut().scroll.floating = false;
                crate::scroll::show(egui::ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() * 0.58).min(520.0))
                    .auto_shrink([false, true])
                    , ui, |ui| {
                        for entry in &self.updates.available {
                            Frame::new().fill(colors(ui).base).corner_radius(5)
                                .inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                                ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 32.0),
                                    Layout::right_to_left(Align::Center), |ui| {
                                    if ui.add_enabled(!busy, Button::new("Update")
                                        .min_size(Vec2::new(84.0, 32.0))).clicked() {
                                        updates.push(entry.clone());
                                    }
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        ui.add(egui::Label::new(&entry.1.name).wrap());
                                    });
                                });
                            });
                        }
                    });
            });
            if dialog.should_close() || !updates.is_empty() {
                self.updates.preview_open = false;
            }
        }
        if !updates.is_empty() {
            let root = self.root.clone();
            let mut library = self.library.clone();
            self.start_transfer(ctx, move |progress| {
                recovery::capture(&root,library.profile(),"Before mod update").map_err(|e|e.to_string())?;
                let mut failures = Vec::new();
                let mut count = 0;
                for (folder, listing) in updates {
                    match deadlock::update_online(&root, &mut library, &folder, &listing, &progress) {
                        Ok(()) => count += 1,
                        Err(_) if progress.cancelled() => {
                            failures.push(transfer::CANCELLED.to_owned());
                            break;
                        }
                        Err(error) => failures.push(format!("{}: {error}", listing.name)),
                    }
                }
                let mut message = format!(
                    "Updated {count} {}.",
                    if count == 1 { "mod" } else { "mods" }
                );
                if !failures.is_empty() {
                    message.push('\n');
                    message.push_str(&failures.join("\n"));
                }
                Ok(WorkUpdate::Done(Some(library), message))
            });
        }
    }

    fn catalog_action(&mut self, ctx: &Context, action: Option<online_view::CatalogAction>) {
        match action {
            Some(online_view::CatalogAction::ResolveModLink(row)) => self.start(ctx, move || {
                online::details(&row)
                    .map_err(|error| error.to_string())?
                    .page
                    .filter(|url| online::is_https(url))
                    .map(WorkUpdate::ModLink)
                    .ok_or_else(|| "The source did not provide a link for this mod.".into())
            }),
            Some(online_view::CatalogAction::Rule(change)) => {
                let mut next = self.library.clone();
                change.apply(&mut next.rules);
                self.select_profile(next);
            }
            Some(online_view::CatalogAction::AddToPack(key, entry)) => self.add_to_pack(key, entry),
            Some(online_view::CatalogAction::Bookmark(row)) => {
                let mut next = self.library.clone();
                next.toggle_bookmark(row);
                self.select_profile(next);
            }
            Some(online_view::CatalogAction::FileBookmark(row, folder)) => {
                let mut next = self.library.clone();
                next.file_bookmark(&row, folder);
                self.select_profile(next);
            }
            Some(online_view::CatalogAction::Install(listing)) => self.download(ctx, listing),
            Some(online_view::CatalogAction::Uninstall(index)) => self.confirm_remove = Some(index),
            None => {}
        }
    }

    fn library_view(&mut self, ctx: &Context, ui: &mut egui::Ui, busy: bool) {
        ui.add_space(13.0);
        let catalog = online::crygup_catalog();
        let reordering = self.reorder.is_some();
        const FILTER_WIDTH: f32 = 108.0;
        const ACTION_WIDTH: f32 = 112.0;
        const ROW_HEIGHT: f32 = 34.0;
        let gap = ui.spacing().item_spacing.x;
        let actions_width = 2.0 * (ACTION_WIDTH + online_view::VIEW_WIDTH) + 3.0 * gap;
        let filters_width = FILTER_WIDTH + online_view::SOURCE_WIDTH + gap;
        let wide = ui.available_width() >= 160.0 + filters_width + actions_width + 2.0 * gap;
        let mut grid = false;
        let mut actions = |ui: &mut egui::Ui, app: &mut Self| {
            app.mod_tools_button(ui, Vec2::new(ACTION_WIDTH, ROW_HEIGHT), busy);
            if primary_action(ui, "+ Add Mods", Vec2::new(ACTION_WIDTH, ROW_HEIGHT), !busy).clicked() {
                app.import(ctx);
            }
            grid = online_view::view_picker(ui, "installed");
            app.reorder_button(ui, busy);
        };
        ui.horizontal(|ui| {
            if reordering { ui.disable(); }
            let width = ui.available_width()
                - filters_width
                - gap
                - if wide { actions_width + gap } else { 0.0 };
            ui.spacing_mut().interact_size.y = ROW_HEIGHT;
            text_field(
                ui,
                [width, ROW_HEIGHT],
                TextEdit::singleline(&mut self.query)
                    .vertical_align(Align::Center)
                    .margin(Margin::symmetric(10, 3))
                    .hint_text(
                        RichText::new("Search installed mods")
                            .size(16.0)
                            .color(colors(ui).muted),
                    ),
            );
            self.filter.picker(ui, FILTER_WIDTH);
            online_view::installed_sources(ui, &mut self.installed_sources);
            if wide {
                actions(ui, self);
            }
        });
        if !wide {
            ui.horizontal(|ui| {
                if reordering { ui.disable(); }
                ui.add_space((ui.available_width() - actions_width).max(0.0));
                actions(ui, self);
            });
        }
        ui.add_space(7.0);
        if self.reorder.is_some() {
            self.reorder_view(ui);
            return;
        }
        self.update_banner(ctx, ui, busy);
        let game = self.library.install.as_deref().unwrap_or(std::path::Path::new(""));
        self.repairs.poll(&self.root, game, &self.library.profile().mods, ctx);
        self.review_mods(ctx, ui, busy);
        ui.separator();

        if !self.library.profile().mods.iter().any(deadlock::Mod::available) {
            Frame::new()
                .fill(colors(ui).panel)
                .corner_radius(6)
                .inner_margin(Margin::same(26))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        ui.add_space(21.0);

                        ui.label(title("No installed mods yet", 24.0));
                        ui.label(
                            RichText::new(
                                "Drop a VPK here or browse for files. For split packages, choose the _dir.vpk file.",
                            )
                            .color(colors(ui).muted),
                        );
                        ui.add_space(9.0);
                        if ui
                            .add_enabled(!busy, ui_button(ui, "Browse files"))
                            .clicked()
                        {
                            self.import(ctx);
                        }
                        ui.add_space(21.0);
                    });
                });
            return;
        }

        let query = self.query.trim().to_lowercase();
        self.installed_media.update(ctx);
        let mut changed = None;
        let mut config_target = None;
        let mut repair_action = None;
        let mut menu_action=None;
        crate::scroll::show(egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            , ui, |ui| {
                let mut visible = Vec::new();
                for (index, item) in self.library.profile().mods.iter().enumerate().filter(|(_, m)| m.available()) {
                    if !self.installed_sources.is_empty() {
                        let matches = match &item.origin {
                            Some(origin) => self.installed_sources.contains(&Some(origin.site)),
                            None => self.installed_sources.contains(&None)
                                || self.installed_sources.contains(&Some(online::Site::Crygup))
                                && (catalog.rows.iter().any(|row| row.installed_as(item))
                                    || legacy_icon(item, self.installed_manifests
                                        .entry(item.folder.clone())
                                        .or_insert_with(|| mod_config::manifest(&self.root, item).ok().flatten())
                                        .as_ref()).is_some()),
                        };
                        if !matches { continue; }
                    }
                    if !item.name.to_lowercase().contains(&query)
                        && !item.filename.to_lowercase().contains(&query)
                    {
                        continue;
                    }
                    if (self.filter == Filter::Enabled && !item.enabled)
                        || (self.filter == Filter::Disabled && item.enabled)
                    {
                        continue;
                    }
                    visible.push(index);
                }
                use online_view::Card;
                online_view::cards(ui, grid, &visible, |ui, &index, kind| {
                    let item = &mut self.library.profiles[self.library.active].mods[index];
                    let manifest = self
                        .installed_manifests
                        .entry(item.folder.clone())
                        .or_insert_with(|| mod_config::manifest(&self.root, item).ok().flatten())
                        .as_ref();
                    let own = catalog.rows.iter().find(|r| r.installed_as(item));
                    ui.push_id(egui::Id::new(&item.folder), |ui| {
                        Frame::new()
                            .fill(colors(ui).panel)
                            .corner_radius(5)
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                let mut hit=None;
                                if kind == Card::Grid {
                                    let header = ui.vertical(|ui| {
                                        let rect = online_view::grid_image(ui);
                                        self.installed_media.paint_icon(
                                            ui,
                                            item,
                                            rect,
                                            installed_icon_id(item, own, manifest),
                                        );
                                        library_labels(
                                            ui,
                                            item,
                                            self.installed_media.author(&item.folder),
                                        );
                                    });
                                    let response=online_view::expand_hit_area(
                                        ui,
                                        header.response.rect,
                                        &item.name,
                                        self.installed_media.is_open(&item.folder),
                                    );
                                    hit=Some(response.clone());
                                    if response.clicked() {
                                        self.installed_media.toggle(&item.folder);
                                    }
                                }
                                ui.horizontal(|ui| {
                                    if kind == Card::List {
                                        let reserve = if self.repairs.has_control(item) {
                                            104.0
                                        } else {
                                            0.0
                                        };
                                        let width =
                                            (ui.available_width() - 169.0 - reserve).max(0.0);
                                        let header = ui.allocate_ui_with_layout(
                                            Vec2::new(width, 46.0),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.set_width(width);
                                                self.installed_media.icon(ui, item, installed_icon_id(item, own, manifest));
                                                ui.vertical(|ui| {
                                                    ui.set_max_width(
                                                        (ui.available_width() - 20.0).max(0.0),
                                                    );
                                                    library_labels(
                                                        ui,
                                                        item,
                                                        self.installed_media.author(&item.folder),
                                                    );
                                                });
                                            },
                                        );
                                        let response=online_view::expand_hit_area(
                                            ui,
                                            header.response.rect,
                                            &item.name,
                                            self.installed_media.is_open(&item.folder),
                                        );
                                        hit=Some(response.clone());
                                        if response.clicked() {
                                            self.installed_media.toggle(&item.folder);
                                        }
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if online_view::expand_arrow(
                                            ui,
                                            &item.name,
                                            self.installed_media.is_open(&item.folder),
                                        ) {
                                            self.installed_media.toggle(&item.folder);
                                        }
                                        if ui.add_enabled(!busy, Button::new("Uninstall")).clicked()
                                        {
                                            self.confirm_remove = Some(index);
                                        }
                                        if ui
                                            .add_enabled_ui(!busy, |ui| {
                                                settings::mod_switch(ui, &item.name, item.enabled)
                                            })
                                            .inner
                                        {
                                            item.enabled = !item.enabled;
                                            changed = Some(index);
                                        }
                                        if let Some(action) = self.repairs.control(ui, item, busy) {
                                            repair_action = Some(action);
                                        }
                                    });
                                });
                                if let Some(response)=hit {
                                    response.context_menu(|ui| {
                                        if let Some(row)=own.cloned().or_else(||self.installed_media.listing(item)){
                                            mod_menu::menu(ui,&row,&self.library.bookmarks, &self.library.bookmark_folders, &self.library.rules, &self.modpacks.mine,item.origin.as_ref().and_then(|o|o.package.as_deref()),busy,true,&mut menu_action);
                                        } else {
                                            ui.weak("This local mod has no online source.");
                                        }
                                    });
                                }
                                if self.installed_media.is_open(&item.folder) {
                                    let page = self.installed_media.page(&item.folder).map(str::to_owned);
                                    let host = egui::Id::new(("installed preview", self.library.active, &item.folder));
                                    let closed = kind.details(ui, &item.name, host, &mut self.skin_preview, |ui| {
                                        if let Some(row) = own {
                                            ui.label(
                                                catalog
                                                    .description(&row.origin.id)
                                                    .unwrap_or_default(),
                                            );
                                        } else {
                                            self.installed_media.show_details(ui, &item.folder);
                                        }
                                    }, |ui, viewer| {
                                        viewer.installed_details(ui, host, self.library.install.as_deref(), &self.root, item);
                                        if let Some(manifest) = manifest
                                            && ui
                                                .add_enabled(
                                                    !busy,
                                                    Button::new("Config Editor")
                                                        .min_size(MOD_ACTION_SIZE),
                                                )
                                                .clicked()
                                        {
                                            config_target = Some(manifest.id.clone());
                                        }
                                        open_file_location(
                                            ui,
                                            &self.root,
                                            item,
                                            busy,
                                            &mut self.notice,
                                        );
                                        if let Some(page) = page.as_deref() {
                                            online_view::open_page_button(ui, page);
                                        }
                                    });
                                    if closed || (kind == Card::Grid && config_target.is_some()) {
                                        self.installed_media.toggle(&item.folder);
                                    }
                                }
                            })
                    });
                });
                if visible.is_empty() {
                    ui.label(
                        RichText::new("No mods match the search and filter.")
                            .color(colors(ui).muted),
                    );
                }
            });
        if let Some(index) = changed
            && let Err(error) = deadlock::save(&self.root, &self.library)
        {
            let item = &mut self.library.mods_mut()[index];
            item.enabled = !item.enabled;
            self.notice = Some(crate::Notice::new(error.to_string(), true));
        }
        self.catalog_action(ctx,menu_action);
        if let Some(action) = repair_action {
            self.repair_mod(ctx, action);
        }
        if let Some(id) = config_target {
            self.open_mod_config(&id);
            ctx.request_repaint();
        }
    }

    fn load_config_mods(&mut self) {
        self.config_editor = None;
        self.focus_config = false;
        self.config_mods = match mod_config::manifests(&self.root, &self.library.profile().mods) {
            Ok(mods) => Some(mods),
            Err(error) => {
                self.notice = Some(crate::Notice::new(error.to_string(), true));
                None
            }
        };
    }

    fn open_mod_config(&mut self, id: &str) {
        self.page = Page::ConfigEditor;
        self.load_config_mods();
        if let Some(manifest) = self
            .config_mods
            .as_ref()
            .and_then(|mods| mods.iter().find(|manifest| manifest.id == id))
        {
            toggle_config(
                &self.root,
                manifest,
                false,
                &mut self.config_editor,
                &mut self.notice,
            );
            self.focus_config = true;
        }
    }

    fn config_view(&mut self, ui: &mut egui::Ui, can_edit: bool) {
        ui.add_space(12.0);
        let Some(mods) = &self.config_mods else {
            ui.label(RichText::new("Could not load mod settings.").color(colors(ui).muted));
            return;
        };
        if mods.is_empty() {
            ui.label(
                RichText::new("No supported settings found in this profile.")
                    .color(colors(ui).muted),
            );
            return;
        }
        self.installed_media.update(ui.ctx());
        let catalog = online::crygup_catalog();
        crate::scroll::show(egui::ScrollArea::vertical()
            .id_salt("config mods")
            .auto_shrink([false, false])
            , ui, |ui| {
                for item in mods {
                    ui.push_id(&item.id, |ui| {
                        let row = Frame::new()
                            .fill(colors(ui).panel)
                            .corner_radius(5)
                            .show(ui, |ui| {
                                let open = self
                                    .config_editor
                                    .as_ref()
                                    .is_some_and(|(id, _)| id == &item.id);
                                let header = config_header(ui, &item.name, open, true);
                                if let Some(installed) = self.library.profile().mods.get(item.mod_index) {
                                    let own = installed_icon_id(installed,
                                        catalog.rows.iter().find(|r| r.installed_as(installed)), Some(item));
                                    let rect = egui::Rect::from_center_size(
                                        header.rect.left_center() + Vec2::new(24.0, 0.0),
                                        Vec2::splat(30.0),
                                    );
                                    self.installed_media.paint_icon(ui, installed, rect, own);
                                }
                                if header.clicked() {
                                    toggle_config(
                                        &self.root,
                                        item,
                                        open,
                                        &mut self.config_editor,
                                        &mut self.notice,
                                    );
                                }
                                if let Some((id, state)) = &mut self.config_editor
                                    && *id == item.id
                                {
                                    Frame::new()
                                        .inner_margin(Margin::symmetric(12, 6))
                                        .show(ui, |ui| {
                                            edit_config(ui, &self.root, item, state, can_edit, &self.library.profile().autoexec, &mut self.notice);
                                        });
                                }
                            });
                        if self.focus_config
                            && self
                                .config_editor
                                .as_ref()
                                .is_some_and(|(id, _)| id == &item.id)
                        {
                            ui.scroll_to_rect(row.response.rect, Some(Align::Min));
                            self.focus_config = false;
                        }
                    });
                }
            });

    }
}

fn library_labels(ui: &mut egui::Ui, item: &deadlock::Mod, author: Option<&str>) {
    ui.add(egui::Label::new(RichText::new(&item.name).strong()).truncate());
    let details = [
        author,
        item.origin.as_ref().map(|origin| origin.site.label()),
        Some(item.filename.as_str()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("  ·  ");
    ui.add(egui::Label::new(RichText::new(details).size(12.0).color(colors(ui).muted)).truncate());
}

fn open_file_location(
    ui: &mut egui::Ui,
    root: &std::path::Path,
    item: &deadlock::Mod,
    busy: bool,
    notice: &mut Option<Notice>,
) {
    if ui
        .add_enabled(
            !busy,
            Button::new("Open File Location").min_size(MOD_ACTION_SIZE),
        )
        .clicked()
        && let Err(error) = deadlock::mod_folder(root, item)
            .and_then(|path| Ok(Command::new("explorer.exe").arg(path).spawn()?))
    {
        *notice = Some(crate::Notice::new(format!("Could not open the mod folder. {error}"), true));
    }
}

fn load_logo(ctx: &Context, png: &[u8]) -> egui::TextureHandle {
    let data = eframe::icon_data::from_png_bytes(png).expect("Invalid embedded logo");
    ctx.load_texture("wordmark",
        egui::ColorImage::from_rgba_unmultiplied([data.width as usize, data.height as usize], &data.rgba),
        egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)),
    )
}

fn install_download(
    root: PathBuf,
    mut library: Library,
    download: online::Download,
    index: usize,
    progress: &transfer::Progress,
) -> WorkResult {
    let path = download.unpack(index, progress).map_err(|error| error.to_string())?;
    progress.installing().map_err(|error| error.to_string())?;
    deadlock::import_online(
        &root,
        &mut library,
        &path,
        &download.listing,
        &download.packages[index],
    )
    .map_err(|error| error.to_string())?;
    Ok(WorkUpdate::Done(
        Some(library),
        format!("Installed {}.", download.listing.name),
    ))
}

fn legacy_icon<'a>(item: &deadlock::Mod, manifest: Option<&'a mod_config::Manifest>) -> Option<&'a str> {
    if item.origin.is_some() { return None; }
    let id = manifest?.id.strip_prefix("crygup_")?;
    online_images::has_mod_icon(id).then_some(id)
}

fn installed_icon_id<'a>(item: &'a deadlock::Mod, listing: Option<&'a online::Listing>,
    manifest: Option<&'a mod_config::Manifest>) -> Option<&'a str> {
    if let Some(origin) = &item.origin {
        return (origin.site == online::Site::Crygup).then_some(origin.id.as_str());
    }
    listing.map(|row| row.origin.id.as_str()).or_else(|| legacy_icon(item, manifest))
}

fn config_header(ui: &mut egui::Ui, name: &str, open: bool, can_edit: bool) -> egui::Response {
    ui.add_enabled_ui(can_edit || open, |ui| {
        ui.spacing_mut().button_padding.x = 48.0;
        let header = ui.add(
            Button::new(RichText::new(name).strong())
                .truncate()
                .min_size(Vec2::new(ui.available_width(), 42.0))
                .corner_radius(5),
        ).on_hover_cursor(egui::CursorIcon::PointingHand);
        header.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Button, header.enabled(), open, name)
        });
        let p = colors(ui);
        paint_gear(
            ui.painter(),
            header.rect.right_center() - Vec2::new(26.0, 0.0),
            Stroke::new(1.25_f32, if open { p.accent } else { p.text }),
        );
        header
    }).inner
}

fn toggle_config(
    root: &std::path::Path,
    item: &mod_config::Manifest,
    open: bool,
    editor: &mut Option<(String, Option<mod_config::Store>)>,
    notice: &mut Option<Notice>,
) {
    if open {
        *editor = None;
        return;
    }
    let state = match mod_config::Store::for_mod(root, item) {
        Ok(state) => Some(state),
        Err(error) => {
            *notice = Some(crate::Notice::new(error.to_string(), true));
            None
        }
    };
    *editor = Some((item.id.clone(), state));
}

fn edit_chat_words(ui: &mut egui::Ui, root: &std::path::Path, width: f32, notice: &mut Option<Notice>) {
    let id = ui.id().with(("chat filter words", root));
    let cached = ui.data(|data| data.get_temp::<(String, String)>(id));
    let (mut saved, mut draft) = match cached {
        Some(pair) => pair,
        None => match mod_config::chat_filter_words(root) {
            Ok(words) => (words.clone(), words),
            Err(error) => {
                ui.label(format!("Could not read the word list. {error}"));
                return;
            }
        },
    };
    ui.horizontal_wrapped(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(width, 32.), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_width(width);
            ui.label("Word list");
        });
        let field_width = (ui.available_width() - 100.0).clamp(100.0, 390.0);
        text_field(ui, [field_width, 34.0], TextEdit::singleline(&mut draft)
            .vertical_align(egui::Align::Center).margin(egui::Margin::symmetric(10, 3))
            .char_limit(mod_config::MAX_CHAT_WORDS_CHARS).hint_text(RichText::new("Words separated by commas or spaces").color(colors(ui).muted.gamma_multiply(0.7))));
        if ui.add_enabled(saved != draft, Button::new("Save words")).clicked() {
            match mod_config::save_chat_filter_words(root, &draft) {
                Ok(()) => saved.clone_from(&draft),
                Err(error) => *notice = Some(crate::Notice::new(error.to_string(), true)),
            }
        }
    });
    ui.data_mut(|data| data.insert_temp(id, (saved, draft)));
}

fn chat_history_count(ui: &mut egui::Ui, field: &mod_config::Field, before: usize) -> usize {
    let id = ui.make_persistent_id("message count");
    let draft = ui.data_mut(|data| data.remove_temp::<String>(id));
    let mut text = draft.filter(|_| ui.is_enabled() && ui.memory(|m| m.has_focus(id)))
        .unwrap_or_else(|| (before + 1).to_string());
    let input = text_field(ui, [68., 28.], TextEdit::singleline(&mut text)
        .id(id).interactive(ui.is_enabled())
        .horizontal_align(egui::Align::Center).vertical_align(egui::Align::Center))
        .on_hover_text(format!("Enter a message count from 1 to {}.", field.count()));
    ui.weak("messages");
    let value = text.trim().parse::<usize>().ok()
        .filter(|n| (1..=field.count()).contains(n));
    if input.has_focus() {
        ui.data_mut(|data| data.insert_temp(id, text));
    }
    if input.changed() && let Some(n) = value {
        return n - 1;
    }
    before
}

fn edit_config(
    ui: &mut egui::Ui,
    root: &std::path::Path,
    item: &mod_config::Manifest,
    state: &mut Option<mod_config::Store>,
    can_edit: bool,
    autoexec: &deadlock::Autoexec,
    notice: &mut Option<Notice>,
) {
    if can_edit
        && ui.input(|input| {
            input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::WindowFocused(true)))
        })
    {
        match mod_config::Store::for_mod(root, item) {
            Ok(latest) => {
                *state = Some(latest);
                *notice = None;
            }
            Err(error) => {
                *state = None;
                *notice = Some(crate::Notice::new(error.to_string(), true));
            }
        }
    }
    if item.fields.is_empty() {
        ui.label("Open Universal Mod Manager in Deadlock's pause menu.");
        return;
    }
    if item.fields[0].control.is_some() {
        ui.label("Override sets a value for this profile. Reset gives control back to the mod. Use the mod's menu for other settings.");
    }
    let search_id = ui.id().with("settings search");
    let mut search = String::new();
    let (fields, history_count) = item.editor_fields();
    if fields.len() > 12 {
        search = ui.data(|d| d.get_temp(search_id)).unwrap_or_default();
        if online_view::catalog_search(ui, ui.available_width().min(820.), &mut search, "Search settings").changed() {
            ui.data_mut(|d| d.insert_temp(search_id, search.clone()));
        }
    }
    let filter = search.trim().to_lowercase();
    if item.fields[0].control.is_some() || fields.len() > 12 {
        ui.separator();
    }
    ui.add_enabled_ui(can_edit, |ui| {
        if let Some(state) = state {
            let width = fields.iter().map(|field| {
                let label = field.checkbox_group().unwrap_or(&field.label);
                egui::WidgetText::from(label).into_galley(
                    ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body,
                ).size().x
            }).fold(0.0, f32::max).ceil().min(ui.available_width() * 0.5);
            let mut section = None;
            for row in fields.chunk_by(|a, b| a.checkbox_group().is_some() && a.checkbox_group() == b.checkbox_group()) {
                if let Some(title) = row[0].spec.get("section").and_then(|s| s.as_str()) {
                    section = Some(title);
                }
                let group = row[0].checkbox_group();
                let mut visible = row.iter().filter(|f| f.matches_filter(&filter)).peekable();
                if visible.peek().is_none() { continue; }
                if let Some(title) = section.take() {
                    settings::section(ui, title);
                }
                let reasons: Vec<_> = visible.clone().filter_map(|f| f.disabled_reason(item, state)).collect();
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(width, 32.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_width(width);
                            ui.add(egui::Label::new(group.unwrap_or(&row[0].label)).wrap());
                        },
                    );
                    let mut control = |ui: &mut egui::Ui, field: &mod_config::Field| {
                        ui.push_id(&field.key, |ui| {
                            let before = state.choice(item.key(), field);
                            let value = if history_count.is_some_and(|limit| limit.key == field.key) {
                                let reason = field.disabled_reason(item, state);
                                let entry = ui.add_enabled_ui(reason.is_none(), |ui| {
                                    chat_history_count(ui, field, before)
                                });
                                if let Some(reason) = reason {
                                    entry.response.on_disabled_hover_text(reason);
                                }
                                entry.inner
                            } else if group.is_some() {
                                let reason = field.disabled_reason(item, state);
                                let mut on = before == 1 && reason.is_none();
                                let checkbox = ui.add_enabled(reason.is_none(), egui::Checkbox::new(&mut on, field.option_label()));
                                if let Some(reason) = reason {
                                    checkbox.on_disabled_hover_text(reason);
                                } else {
                                    checkbox.on_hover_text(&field.label);
                                }
                                if reason.is_some() { before } else { usize::from(on) }
                            } else {
                                community::widget(ui, field, before)
                            };
                            if value != before {
                                match mod_config::Store::set_choice(root, item, field, value) {
                                    Ok(latest) => {
                                        *state = latest;
                                        *notice = None;
                                    }
                                    Err(error) => *notice = Some(crate::Notice::new(error.to_string(), true)),
                                }
                            }
                        });
                    };
                    if group.is_some() {
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                for field in visible { control(ui, field); }
                            });
                            for reason in reasons {
                                ui.weak(reason);
                            }
                        });
                    } else {
                        control(ui, &row[0]);
                        if row[0].key == "history" && let Some(field) = history_count {
                            control(ui, field);
                        }
                    }
                });
                if item.id == "crygup_chat_tools" && row[0].key == "censor_mode" {
                    edit_chat_words(ui, root, width, notice);
                }
            }
            if item.supports_quick_chat() && "quick chat message keybind team match".contains(&filter) {
                settings::section(ui, "Quick chat");
                quick_chat::editor(ui, root, item, state, autoexec, notice);
            }
        }
        if ui
            .button("Open config file")
            .on_hover_text("The file uses choice numbers starting at 0.")
            .clicked()
        {
            let result = mod_config::Store::open_config_path(root, item)
                .and_then(|path| Ok(Command::new("notepad.exe").arg(path).spawn()?));
            if let Err(error) = result {
                *notice = Some(crate::Notice::new(format!("Could not open the config file. {error}"), true));
            }
        }
    });
}

enum SidebarIcon {
    Modpacks,
    Wardrobe,
    Terminal,
    Sound,
    Account(Option<egui::TextureId>, bool),
    Help,
    Installed(bool),
    Globe,
    Gear,
    Sliders,
}

fn paint_shirt(painter: &egui::Painter, center: egui::Pos2, stroke: Stroke) {
    let points=[(-3.,-6.),(-7.,-3.),(-5.,0.),(-4.,-1.),(-4.,6.),(4.,6.),(4.,-1.),(5.,0.),(7.,-3.),(3.,-6.),(1.,-4.5),(-1.,-4.5)];
    painter.add(egui::Shape::closed_line(points.map(|(x,y)|center+Vec2::new(x,y)).to_vec(),stroke));
}

fn paint_gear(painter: &egui::Painter, center: egui::Pos2, stroke: Stroke) {
    painter.circle_stroke(center, 4.6, stroke);
    painter.circle_stroke(center, 1.6, stroke);
    for step in 0..8 {
        let direction = Vec2::angled(step as f32 * std::f32::consts::TAU / 8.0);
        painter.line_segment([center + direction * 4.6, center + direction * 6.5], stroke);
    }
}

fn sidebar_section(ui: &mut egui::Ui, heading: &str) {
    ui.add_space(if ui.spacing().item_spacing.y<=2. {2.}else{10.});
    ui.separator();
    ui.label(
        RichText::new(heading)
            .size(12.0)
            .strong()
            .color(colors(ui).muted),
    );
}

fn sidebar_item(
    ui: &mut egui::Ui,
    text: &str,
    icon: SidebarIcon,
    selected: bool,
    enabled: bool,
) -> egui::Response {
    let width = ui.available_width();
    let account = matches!(icon,SidebarIcon::Account(..));
    let height = if ui.spacing().item_spacing.y <= 2.0 {26.0} else {31.0};
    let item = ui.add_enabled(
        enabled,
        Button::new("")
            .frame(false)
            .min_size(Vec2::new(width, height)),
    );
    item.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, enabled, selected, text)
    });
    let painter = ui.painter();
    if selected || item.hovered() {
        let fill = match (selected, item.hovered()) {
            (true, true) => colors(ui).pressed,
            (true, false) => ui.visuals().selection.bg_fill,
            _ => colors(ui).panel,
        };
        painter.rect_filled(item.rect, 4, fill);
    }
    let color = if enabled {
        colors(ui).text
    } else {
        Color32::from_rgb(112, 113, 133)
    };
    let center = item.rect.left_center() + Vec2::new(15.0, 0.0);
    let stroke = Stroke::new(1.25_f32, color);
    let alert = matches!(icon, SidebarIcon::Account(_,true) | SidebarIcon::Installed(true));
    match icon {
        SidebarIcon::Modpacks => {
            for y in [-4.0, 0.0, 4.0] {
                let points = [(-7., y), (0., y+3.5), (7., y)].map(|(x,y)| center + Vec2::new(x,y));
                painter.add(egui::Shape::line(points.to_vec(), stroke));
            }
            painter.add(egui::Shape::line([(-7.,-4.),(0.,-7.5),(7.,-4.)].map(|(x,y)|center+Vec2::new(x,y)).to_vec(),stroke));
        }
        SidebarIcon::Wardrobe => paint_shirt(painter, center, stroke),
        SidebarIcon::Terminal => {
            painter.add(egui::Shape::line([(-6.,-4.),(-2.,0.),(-6.,4.)].map(|(x,y)|center+Vec2::new(x,y)).to_vec(),stroke));
            painter.hline(center.x..=center.x+6.,center.y+4.,stroke);
        }
        SidebarIcon::Account(Some(photo),_) => {
            let size=Vec2::splat(20.0);
            egui::Image::new((photo,size)).corner_radius(10).paint_at(ui,egui::Rect::from_center_size(center,size));
        }
        SidebarIcon::Account(None,_) => {
            painter.circle_stroke(center + Vec2::new(0.0, -3.6), 2.8, stroke);
            painter.add(egui::Shape::line(
                [(-6.,6.),(-5.6,3.4),(-3.,1.5),(3.,1.5),(5.6,3.4),(6.,6.)]
                    .map(|(x,y)| center + Vec2::new(x,y)).to_vec(), stroke));
        }
        SidebarIcon::Sound => {
            for (x, height) in [(-6.,2.), (-3.,4.), (0.,6.5), (3.,3.), (6.,5.)] {
                painter.vline(center.x+x, center.y-height..=center.y+height, stroke);
            }
        }
        SidebarIcon::Installed(_) => {
            let bounds = egui::Rect::from_center_size(center, Vec2::splat(13.0));
            painter.rect_stroke(bounds, 2, stroke, egui::StrokeKind::Inside);
            painter.line_segment(
                [center + Vec2::new(-3.0, 0.0), center + Vec2::new(-0.5, 2.5)],
                stroke,
            );
            painter.line_segment(
                [center + Vec2::new(-0.5, 2.5), center + Vec2::new(3.5, -2.5)],
                stroke,
            );
        }
        SidebarIcon::Globe => {
            painter.circle_stroke(center, 6.0, stroke);
            painter.add(egui::Shape::ellipse_stroke(
                center,
                Vec2::new(2.5, 6.0),
                stroke,
            ));
            painter.hline(center.x - 6.0..=center.x + 6.0, center.y, stroke);
        }
        SidebarIcon::Gear => paint_gear(painter, center, stroke),
        SidebarIcon::Help => {
            painter.circle_stroke(center, 6.5, stroke);
            painter.text(center, egui::Align2::CENTER_CENTER, "?", egui::FontId::proportional(11.0), color);
        }
        SidebarIcon::Sliders => {
            for (y, x) in [(-4.5, -2.5), (0.0, 2.5), (4.5, -0.5)] {
                painter.hline(center.x - 6.0..=center.x + 6.0, center.y + y, stroke);
                painter.vline(
                    center.x + x,
                    center.y + y - 1.7..=center.y + y + 1.7,
                    stroke,
                );
            }
        }
    }
    let mut bounds=item.rect;
    if alert {
        painter.circle_filled(bounds.right_center()-Vec2::new(11.,0.),3.5,colors(ui).accent);
        bounds.max.x-=21.;
    }
    painter.with_clip_rect(bounds.intersect(ui.clip_rect())).text(
        center + Vec2::new(if account {18.0}else{14.0}, 0.0),
        egui::Align2::LEFT_CENTER,
        text,
        FontId::proportional(14.0),
        color,
    );
    item
}

fn header(ui: &mut egui::Ui, heading: &str) {
    window::set_ui_zoom(ui.ctx().zoom_factor());
    let viewport = ui.ctx().content_rect();
    let maximized = ui.input(|input| input.viewport().maximized.unwrap_or(false));
    let control_size = Vec2::new(window::CONTROL_WIDTH, window::CONTROL_HEIGHT);
    let controls_right = viewport.right() - window::CONTROL_INSET;
    let controls_left = controls_right - 3.0 * control_size.x;
    let width = (controls_left - ui.cursor().left()).max(0.0);
    let (area, region) = ui.allocate_exact_size(Vec2::new(width, 42.0), egui::Sense::hover());
    region.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, heading));
    ui.painter().text(
        area.left_center(),
        egui::Align2::LEFT_CENTER,
        heading,
        FontId::new(35.0, FontFamily::Name("Heading".into())),
        colors(ui).text,
    );

    let maximize_label = if maximized { "Restore" } else { "Maximize" };
    for (index, (label, command)) in [
        ("Minimize", ViewportCommand::Minimized(true)),
        (maximize_label, ViewportCommand::Maximized(!maximized)),
        ("Close", ViewportCommand::Close),
    ]
    .into_iter()
    .enumerate()
    {
        let top_left = egui::pos2(
            controls_left + index as f32 * control_size.x,
            viewport.top() + window::CONTROL_INSET,
        );
        let rect = egui::Rect::from_min_size(top_left, control_size);
        let control = ui
            .interact(rect, ui.id().with(label), egui::Sense::click())
            .on_hover_text(label);
        control.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
        let painter = ui.painter();
        if control.hovered() {
            let fill = if index == 2 {
                if ui.visuals().dark_mode {
                    Color32::from_rgb(105, 46, 46)
                } else {
                    Color32::from_rgb(247, 197, 193)
                }
            } else {
                colors(ui).panel
            };
            painter.rect_filled(rect, 4, fill);
        }
        let center = rect.center();
        let stroke = Stroke::new(
            1.5_f32,
            if control.hovered() {
                colors(ui).text
            } else {
                colors(ui).muted
            },
        );
        match index {
            0 => {
                painter.hline(center.x - 5.0..=center.x + 5.0, center.y + 2.0, stroke);
            }
            1 => {
                let size = Vec2::splat(9.0);
                if maximized {
                    let back = egui::Rect::from_center_size(center + Vec2::new(2.0, -2.0), size);
                    painter.rect_stroke(back, 0, stroke, egui::StrokeKind::Inside);
                    let front = egui::Rect::from_center_size(center + Vec2::new(-1.0, 1.0), size);
                    painter.rect_filled(
                        front,
                        0,
                        if control.hovered() {
                            colors(ui).panel
                        } else {
                            colors(ui).base
                        },
                    );
                    painter.rect_stroke(front, 0, stroke, egui::StrokeKind::Inside);
                } else {
                    painter.rect_stroke(
                        egui::Rect::from_center_size(center, size),
                        0,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                }
            }
            _ => {
                painter.line_segment(
                    [center + Vec2::new(-4.0, -4.0), center + Vec2::new(4.0, 4.0)],
                    stroke,
                );
                painter.line_segment(
                    [center + Vec2::new(-4.0, 4.0), center + Vec2::new(4.0, -4.0)],
                    stroke,
                );
            }
        }
        if control.clicked() {
            ui.ctx().send_viewport_cmd(command);
        }
    }
}

fn profile_modal(ctx: &Context, id: &'static str) -> egui::Modal {
    egui::Modal::new(egui::Id::new(id)).frame(
        Frame::new()
            .fill(palette(ctx).panel)
            .stroke(Stroke::new(
                1.0_f32,
                palette(ctx).line,
            ))
            .corner_radius(6)
            .inner_margin(Margin::same(22)),
    )
}

fn dialog_heading(ui: &mut egui::Ui, label: &str) -> bool {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 36.), egui::Sense::hover());
    let mut heading = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(38., 0.)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    heading.add_sized(
        heading.available_size(),
        egui::Label::new(crate::title(label, 24.)).truncate(),
    );
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    right
        .add_sized([30., 27.], egui::Button::new("×"))
        .on_hover_text("Close")
        .clicked()
}

fn profile_modal_size(ui: &mut egui::Ui) {
    ui.set_width((ui.ctx().content_rect().width() - 72.0).clamp(160.0, 500.0));
    ui.spacing_mut().item_spacing = Vec2::new(10.0, 14.0);
    ui.spacing_mut().button_padding = Vec2::new(14.0, 8.0);
}

fn text_field(ui: &mut egui::Ui, size: [f32; 2], edit: TextEdit<'_>) -> egui::Response {
    ui.scope(|ui| {
        let border = Stroke::new(1.0_f32, colors(ui).line);
        let visuals = ui.visuals_mut();
        visuals.widgets.inactive.bg_stroke = border;
        visuals.widgets.hovered.bg_stroke = border;
        visuals.widgets.active.bg_stroke = border;
        visuals.selection.stroke = border;
        ui.add_sized(size, edit)
    })
    .inner
}

fn ui_button<'a>(ui: &egui::Ui, text: &'a str) -> Button<'a> {
    Button::new(RichText::new(text).color(colors(ui).accent))
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.native_window.save(storage);
    }

    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll_modpack_owner(ctx);
        self.tracking.update(&self.root, self.account.tracking_account(), self.work.is_some(), ctx);
        if let Some(work) = &self.work {
            match work.try_recv() {
                Ok(Ok(WorkUpdate::Modpacks(reply))) => { self.work = None; self.finish_modpack(ctx, reply); }
                Ok(Ok(WorkUpdate::ModLink(link))) => {
                    self.work = None;
                    ctx.copy_text(link);
                }
                Ok(Ok(WorkUpdate::Done(library, message))) => {
                    self.repairs = Default::default();

                    self.notice = (!message.is_empty()).then(|| Notice::new(message, false));
                    if let Some(library) = library {
                        self.library = library;
                        if self.page == Page::ConfigEditor {
                            self.load_config_mods();
                        }
                    }
                    self.work = None;
                    self.status = deadlock::processes().ok();
                }
                Ok(Ok(WorkUpdate::ImportFailed(code, error))) => {
                    self.work = None;
                    self.share_dialog = Some(ShareDialog::Import(code, Some(error)));
                }
                Ok(Ok(WorkUpdate::Incoming(incoming))) => {
                    self.work = None;
                    self.profile_name = Some(ProfileName {
                        index: self.library.active,
                        name: profile::unique_name(&self.library, &incoming.name),
                        action: NameAction::Import(incoming),
                    });
                }
                Ok(Ok(WorkUpdate::Migration(preview))) => {
                    self.work = None;
                    self.migration = Some(preview);
                }
                Ok(Ok(WorkUpdate::Shared(code))) => {
                    self.work = None;
                    self.share_dialog = Some(ShareDialog::Code(code));
                }
                Ok(Ok(WorkUpdate::PackDecision(decision))) => {
                    self.pack_decision = Some(decision);
                    self.work = None;
                }
                Ok(Ok(WorkUpdate::Choose(download))) => {
                    self.install_choices = Some(download);
                    self.work = None;
                }
                Ok(Err(error)) => {
                    if self.transfer.as_ref().is_some_and(|p| p.cancelled()) {
                        self.install_retry = None;
                    } else if let Some((_,reason)) = &mut self.install_retry {
                        *reason = Some(error.clone());
                    }
                    self.repairs = Default::default();
                    self.notice = if self.transfer.as_ref().is_some_and(|p| p.cancelled()) {
                        Some(Notice::new(transfer::CANCELLED.to_owned(), false))
                    } else { Some(Notice::new(error, true)) };
                    self.work = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.notice = Some(crate::Notice::new("The operation stopped before it finished.".into(), true));
                    self.work = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.checked.elapsed() >= Duration::from_secs(1) {
            self.expire_mod_previews();
            self.status = deadlock::processes().ok();
            self.checked = Instant::now();
        }
        ctx.request_repaint_after(Duration::from_secs(1));
        let busy = self.work.is_some();
        if !busy {
            self.transfer = None;
            if self.close_after_transfer {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
        } else if let Some(progress) = &self.transfer
            && ctx.input(|i| i.viewport().close_requested())
        {
            progress.cancel();
            self.close_after_transfer = true;
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        let running = self
            .status
            .as_ref()
            .is_some_and(|status| status.game.is_some());
        self.online.set_hide_nsfw(self.library.hide_nsfw);
        self.mouse_navigation(ctx);
        self.footer(ctx, busy);
        if self.work.is_none()
            && let Err(error) = self.updates.check(&self.root, &mut self.library, ctx)
        {
            self.notice = Some(Notice::new(format!("Could not save mod versions. {error}"), true));
        }
        self.sidebar(ctx, busy, running);
        self.account_view(ctx, busy);
        let busy = self.work.is_some();
        if self.page != Page::OnlineMods { self.online.leave(); }
        if self.page != Page::Modpacks { self.online.leave_pack_preview(); }
        if self.page != Page::Wardrobe { self.wardrobe.leave(); }
        if self.page != Page::SoundEditor { self.sound.stop(); }

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(palette(ctx).base)
                    .inner_margin(Margin::same(22)),
            )
            .show(ctx, |ui| {
                header(ui, self.page.title());
                match self.page {
                    Page::InstalledMods => self.library_view(ctx, ui, busy),
                    Page::Wardrobe => self.wardrobe_view(ui,busy),
                    Page::Modpacks => self.modpacks_view(ui,busy),
                    Page::OnlineMods => {
                        let action=self.online.show(ui,&self.library,&self.root,busy,&mut self.skin_preview,&self.modpacks.mine);
                        self.catalog_action(ctx,action);
                    },
                    Page::Settings => self.settings_view(ui, busy),
                    Page::Autoexec => self.autoexec_view(ui,busy),
                    Page::SoundEditor => self.sound_view(ui,busy),
                    Page::PlayerLookup => self.tracking.players.lookup(ui),
                    Page::Help => self.help_view(ui, busy),
                    Page::ConfigEditor => self.config_view(ui, !busy && !running),
                }
            });

        if self.page == Page::InstalledMods && !busy && self.reorder.is_none()
            && ctx.memory(|m| m.top_modal_layer().is_none()) && !egui::Popup::is_any_open(ctx) {
            let paths: Vec<_> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
            if !paths.is_empty() { self.import_files(ctx, paths); }
            if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
                egui::Area::new(egui::Id::new("local mod drop")).anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                    .order(egui::Order::Tooltip).show(ctx, |ui| {
                        Frame::popup(ui.style()).inner_margin(24).show(ui, |ui| {
                            ui.heading("Drop VPK files to add local mods");
                            ui.label("For split packages, drop the _dir.vpk file.");
                        });
                    });
            }
        }
        if let Some((row,Some(reason))) = &self.install_retry {
            let dialog = profile_modal(ctx,"failed mod install").show(ctx,|ui| {
                profile_modal_size(ui);
                ui.heading("Install failed");
                ui.strong(&row.name);
                ui.label(reason);
                ui.separator();
                ui.horizontal(|ui| (ui.add(primary(ui,"Retry")).clicked(),ui.button("Close").clicked())).inner
            });
            if dialog.inner.0 { self.download(ctx,row.clone()); }
            else if dialog.inner.1 || dialog.should_close() { self.install_retry = None; }
        }
        self.recovery_dialog(ctx);
        if let Some(progress) = &self.transfer { progress.failure_dialog(ctx); }
        self.choose_package(ctx);
        self.modpack_decision(ctx);
        self.name_dialog(ctx);
        self.profile_picker(ctx);
        self.profile_dialog(ctx);
        self.share_profile_dialog(ctx);
        if let Some(next) = self.online.folders.dialog(ctx, &self.library, self.work.is_some()) {
            self.select_profile(next);
        }
        self.migration_dialog(ctx);
        if let Some(index) = self.confirm_remove
            && let Some(item) = self.library.profile().mods.get(index)
        {
            let dialog = egui::Modal::new(egui::Id::new("uninstall mod"))
                .frame(Frame::popup(&ctx.style()).inner_margin(Margin::same(20)))
                .show(ctx, |ui| {
                    ui.set_min_width(300.0);
                    ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                    ui.heading("Uninstall mod");
                    ui.label(format!("Uninstall {} from this profile?", item.name));
                    if item.origin.is_none() {
                        ui.label(
                            RichText::new("Your original VPK stays where you imported it from.")
                                .color(colors(ui).muted),
                        );
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let size = Vec2::new(96.0, 34.0);
                        let cancel = ui
                            .add(
                                Button::new("Cancel")
                                    .min_size(size)
                                    .corner_radius(4),
                            )
                            .clicked();
                        let uninstall = ui
                            .scope(|ui| {
                                let fill = colors(ui).primary;
                                let widgets = &mut ui.visuals_mut().widgets;
                                widgets.inactive.weak_bg_fill = fill;
                                widgets.hovered.weak_bg_fill = fill.lerp_to_gamma(Color32::WHITE, 0.24);
                                widgets.active.weak_bg_fill = fill.lerp_to_gamma(SIDE, 0.14);
                                ui.add_enabled(
                                    !busy,
                                    Button::new(RichText::new("Uninstall").strong().color(SIDE))
                                        .min_size(size)
                                        .stroke(Stroke::new(1.0_f32, fill))
                                        .corner_radius(4),
                                )
                                .clicked()
                            })
                            .inner;
                        (cancel, uninstall)
                    })
                    .inner
                });
            let (cancel, uninstall) = dialog.inner;
            if uninstall {
                let (folder, name) = (item.folder.clone(), item.name.clone());
                let result = deadlock::remove(&self.root, &mut self.library, index);
                self.installed_media.remove(&folder);
                self.installed_manifests.remove(&folder);
                self.config_editor = None;

                self.notice = Some(match result {
                    Ok(()) => Notice::new(format!("Uninstalled {name}."), false),
                    Err(error) => Notice::new(error.to_string(), true),
                });
            }
            if cancel || uninstall || dialog.should_close() {
                self.confirm_remove = None;
            }
        }
        window::zoom_preview(ctx);
        self.poll_app_update(ctx);
        self.skin_preview.finish_frame(ctx);
    }
}
