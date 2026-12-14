mod auth;

pub(crate) fn forget_local_sign_in() -> bool {
    auth::remember("")
}
pub(crate) use auth::{pack_request, remembered as tracking_session, submit_reference, tracker_request};

use crate::{
    App, WorkUpdate,
    cloud::*,
    deadlock::{self, Library},
    mod_config,
    online::{Listing, Origin},
    performance::{Graphics, Preset},
    profile,
};
use eframe::egui::{self, Context, Id};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
mod identity;
pub(crate) use identity::{deadlock_hours, lookup_avatar, lookup_name};
mod sync;
use sync::{Action, Check};

static CHANGES: AtomicU64 = AtomicU64::new(0);
pub fn changed() {
    CHANGES.fetch_add(1, Ordering::Relaxed);
}

impl Link {
    pub fn listing(row: &Listing) -> Self {
        let mut link = Self::new(&row.origin, &row.name, row.safe_for_browse);
        link.author = row
            .author
            .clone()
            .filter(|a| !a.trim().is_empty() && a.len() <= 512 && !a.chars().any(char::is_control));
        link
    }
    fn new(o: &Origin, name: &str, safe_for_browse: bool) -> Self {
        Self {
            site: o.site,
            id: o.id.clone(),
            gamebanana: o.gamebanana,
            name: name.into(),
            author: None,
            safe_for_browse,
        }
    }
    pub fn origin(&self) -> Origin {
        Origin {
            site: self.site,
            id: self.id.clone(),
            gamebanana: self.gamebanana,
            installed_at: None,
            package: None,
        }
    }
}

fn snapshot(root: &Path, l: &Library, ctx: &Context) -> Result<Snapshot, String> {
    let mut profiles = vec![];
    for p in &l.profiles {
        let mut mods = vec![];
        for m in p.mods.iter().filter(|m| m.available()) {
            let Some(o) = &m.origin else { continue };
            let choices = mod_config::export_choices(root, m)
                .map_err(|e| format!("{}: {e}", m.name))?
                .unwrap_or_default();
            mods.push(Item {
                link: Link::new(o, &m.name, false),
                package: o.package.as_ref().unwrap_or(&m.filename).clone(),
                enabled: m.enabled,
                choices,
            });
        }
        let g = &p.graphics;
        profiles.push(Profile {
            autoexec: Some(p.autoexec.clone()),
            name: p.name.clone(),
            mods,
            preset: match &g.preset {
                Preset::Community(e) => e.id.clone(),
                other => other.label().into(),
            },
            skipped: g.skipped.clone(),
            particles: g.reduce_particle_lighting,
        });
    }
    let grid = |page: &str| {
        ctx.data_mut(|d| {
            d.get_persisted::<bool>(Id::new(("grid view", page)))
                .unwrap_or_default()
        })
    };
    let s = Snapshot {
        rules: l.rules.clone(),
        version: 2,
        profiles,
        active: l.active,
        bookmarks: l.bookmarks.iter().map(Link::listing).collect(),
        bookmark_folders: l.bookmark_folders.clone(),
        folder_styles: l.folder_styles.clone(),
        theme: l.appearance(),
        hide_nsfw: l.hide_nsfw,
        hide_crygup: l.hide_crygup_tab,
        installed_grid: grid("installed"),
        online_grid: grid("online"),
    };
    if !s.valid() {
        return Err("An unsupported name, source, or package prevents saving. Your account copy has not changed.".into());
    }
    Ok(s)
}

enum Reply {
    Login(String),
    Sync(Check),
    Deleted,
}
#[derive(Default, PartialEq, Hash)]
enum View {
    #[default]
    Main,
    Delete,
}
#[derive(Default)]
pub struct Panel {
    pub open: bool,
    token: String,
    check: Option<Check>,
    pending: Option<mpsc::Receiver<Result<Reply, String>>>,
    cancel: Option<mpsc::Sender<()>>,
    user: Option<identity::Identity>,
    photo_job: Option<mpsc::Receiver<identity::Identity>>,
    seen: u64,
    due: Option<Instant>,
    refresh: Option<Instant>,
    game: bool,
    focused: bool,
    error: String,
    view: View,
    attempted: Option<i64>,
}
impl Panel {
    pub(crate) fn tracking_account(&self) -> Option<u32> {
        if self.token.is_empty() { return None; }
        let steam = self.check.as_ref()?.info.steam.parse::<u64>().ok()?;
        u32::try_from(steam.checked_sub(76561197960265728)?).ok().filter(|&id| id != 0)
    }
    fn sign_in(&mut self, ctx: &Context) {
        let (tx, rx) = mpsc::channel();
        self.open = true;
        self.cancel = Some(tx);
        let browser = ctx.clone();
        self.run(ctx, move |_| auth::sign_in(&browser, rx).map(Reply::Login));
    }

    fn refresh(&mut self) {
        self.user = None;
        self.due = Some(Instant::now());
    }

    pub fn settings(&mut self, ui: &mut egui::Ui) {
        use crate::settings::action_group;
        use egui::{Button, vec2};
        if self.token.is_empty() {
            let mut row = action_group(ui, "Steam", "Sync your profiles, bookmarks and settings.", 160.);
            if row.add_enabled(!self.syncing(), Button::new("Sign in with Steam")
                .min_size(vec2(160., 38.))).clicked() {
                self.sign_in(ui.ctx());
            }
        } else {
            let detail = if self.attention() { self.hint() }
                else if self.syncing() { "Checking for changes…" }
                else { "Signed in with Steam" };
            let mut row = action_group(ui, self.label(), detail, 328.);
            let ready = !self.syncing();
            let can_delete = self.check.as_ref().is_some_and(|c| c.info.backup.data.is_some());
            if row.add_enabled(ready, Button::new("Refresh").min_size(vec2(83., 38.))).clicked() {
                self.refresh();
            }
            if row.add_enabled(ready, Button::new("Sign out").min_size(vec2(83., 38.))).clicked() {
                self.logout();
            }
            if row.add_enabled(ready && can_delete, Button::new("Delete cloud data")
                .min_size(vec2(146., 38.))).on_disabled_hover_text("No cloud data to delete.")
                .clicked() {
                self.open = true;
                self.view = View::Delete;
            }
        }
    }

    pub fn syncing(&self) -> bool {
        self.pending.is_some()
    }

    pub fn load() -> Self {
        Self {
            token: auth::remembered(),
            ..Self::default()
        }
    }
    pub fn label(&self) -> &str {
        if let Some(u) = &self.user {
            &u.name
        } else if self.token.is_empty() {
            "Sign in"
        } else {
            "Steam account"
        }
    }
    pub fn photo(&self) -> Option<egui::TextureId> {
        self.user.as_ref()?.image.as_ref().map(|h| h.id())
    }
    fn paused(&self) -> bool {
        self.check
            .as_ref()
            .is_some_and(|c| c.action != Action::Current)
    }
    pub fn attention(&self) -> bool {
        !self.error.is_empty() || self.paused()
    }
    pub fn hint(&self) -> &str {
        if !self.error.is_empty() {
            &self.error
        } else if self.paused() {
            "Account sync needs your review"
        } else {
            self.label()
        }
    }
    fn run(
        &mut self,
        ctx: &Context,
        job: impl FnOnce(String) -> Result<Reply, String> + Send + 'static,
    ) {
        let ctx = ctx.clone();
        let token = self.token.clone();
        let (tx, rx) = mpsc::channel();
        self.error.clear();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(job(token));
            ctx.request_repaint();
        });
    }
    fn poll(&mut self, ctx: &Context, steam: Option<&Path>) {
        if let Some(rx) = &self.photo_job
            && let Ok(user) = rx.try_recv()
        {
            self.user = Some(user);
            self.photo_job = None;
        }
        let Some(rx) = &self.pending else { return };
        let reply = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("Account request failed. Try again.".into()),
            Ok(r) => r,
        };
        self.pending = None;
        self.cancel = None;
        self.view = View::Main;
        self.refresh = Some(Instant::now());
        match reply {
            Ok(Reply::Login(token)) => {
                if !auth::remember(&token) {
                    self.error = "Windows could not remember the sign-in.".into();
                }
                self.token = token;
                self.due = Some(Instant::now());
            }
            Ok(Reply::Deleted) => self.logout(),
            Ok(Reply::Sync(check)) => {
                if self.check.as_ref().is_some_and(|c| c.info.steam != check.info.steam) {
                    self.user = None;
                    self.photo_job = None;
                    self.check = None;
                }
                if check.action != Action::Current
                    && !check.automatic
                    && (!self.paused()
                        || self.check.as_ref().is_some_and(|c| {
                            c.action != check.action
                                || c.info.backup.revision != check.info.backup.revision
                        }))
                {
                    self.open = true;
                }
                if self.user.is_none() && self.photo_job.is_none() {
                    let (tx, rx) = mpsc::channel();
                    self.photo_job = Some(rx);
                    let (c, id, steam) = (
                        ctx.clone(),
                        check.info.steam.clone(),
                        steam.map(Path::to_owned),
                    );
                    std::thread::spawn(move || {
                        let _ = tx.send(identity::Identity::load(&c, steam.as_deref(), &id));
                        c.request_repaint();
                    });
                }
                self.check = Some(check);
            }
            Err(e) => {
                if e == auth::EXPIRED {
                    self.logout();
                }
                self.check = None;
                // On a racing write, fetch again without permission to overwrite.
                if e.starts_with("Another device") {
                    self.due = Some(Instant::now());
                }
                self.error = e;
            }
        }
    }
    fn logout(&mut self) {
        let token = std::mem::take(&mut self.token);
        *self = Self {
            open: self.open,
            ..Default::default()
        };
        if !auth::remember("") {
            self.error = "Windows could not remove the saved sign-in.".into();
        }
        if !token.is_empty() {
            std::thread::spawn(move || {
                let _ = auth::request::<bool>("POST", "logout", &token, None);
            });
        }
    }
}

enum CopyChoice {
    Device,
    Cloud,
}

fn copy_card(
    ui: &mut egui::Ui, name: &str, detail: &str, counts: [usize; 3], button: &str, enabled: bool,
) -> egui::Response {
    let p = crate::colors(ui);
    let frame = egui::Frame::new().fill(p.base).corner_radius(6)
        .stroke(egui::Stroke::new(1.0_f32, p.line)).inner_margin(14);
    let width = ui.available_width() - frame.total_margin().sum().x;
    frame.show(ui, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 4.;
        ui.label(crate::title(name, 20.));
        ui.add(egui::Label::new(egui::RichText::new(detail).size(13.).color(p.muted)).truncate())
            .on_hover_text(detail);
        ui.add_space(5.);
        for (label, count) in ["Profiles", "Online mods", "Bookmarks"].into_iter().zip(counts) {
            ui.horizontal(|ui| {
                ui.label(label);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.strong(count.to_string());
                });
            });
        }
        ui.add_space(7.);
        let button = crate::ui_button(ui, button).min_size(egui::vec2(ui.available_width(), 32.));
        ui.add_enabled(enabled, button)
    }).inner
}

fn choose_copy(ui: &mut egui::Ui, l: &Library, check: &Check, busy: bool, game: bool) -> Option<CopyChoice> {
    let account = check.info.backup.data.as_ref();
    ui.label(crate::title(if account.is_some() { "Choose a copy to sync" } else { "Set up sync" }, 23.));
    let status = match check.action {
        Action::Conflict => "Both copies have changed.",
        Action::Incoming => "Another device updated the cloud copy.",
        Action::Deleted => "The cloud copy was deleted.",
        _ => "",
    };
    if !status.is_empty() { ui.weak(status); }
    ui.add_space(2.);
    let device = |ui: &mut egui::Ui| {
        let mods = l.profiles.iter().flat_map(|p| &p.mods).filter(|m| m.origin.is_some()).count();
        copy_card(ui, "This device", &format!("Active profile · {}", l.profile().name),
            [l.profiles.len(), mods, l.bookmarks.len()], "Use this device", !busy)
            .clicked().then_some(CopyChoice::Device)
    };
    let Some(s) = account else { return device(ui) };
    let cloud = |ui: &mut egui::Ui| {
        let date = chrono::DateTime::from_timestamp(check.info.saved, 0)
            .filter(|_| check.info.saved > 0)
            .map(|d| d.format("Saved %b %-d, %Y · %H:%M UTC").to_string()).unwrap_or_default();
        let button = copy_card(ui, "Cloud copy", &date,
            [s.profiles.len(), s.profiles.iter().map(|p| p.mods.len()).sum(), s.bookmarks.len()],
            "Use cloud copy", !busy && !game);
        if game { ui.weak("Close Deadlock to use the cloud copy."); }
        button.clicked().then_some(CopyChoice::Cloud)
    };
    if ui.available_width() >= 480. {
        ui.columns(2, |cols| device(&mut cols[0]).or(cloud(&mut cols[1])))
    } else {
        device(ui).or(cloud(ui))
    }
}

impl App {
    pub fn open_account(&mut self, _ctx: &Context) {
        self.account.open = true;
    }
    fn synchronize(&mut self, ctx: &Context, confirm: Option<sync::Base>) {
        let p = &mut self.account;
        let unchanged = if p.due.is_none() && !p.paused() {
            p.check.as_ref().map(|c| c.info.backup.revision)
        } else {
            None
        };
        p.due = None;
        let (root, l, c) = (self.root.clone(), self.library.clone(), ctx.clone());
        p.run(ctx, move |token| {
            sync::sync(&root, &l, &c, &token, unchanged, confirm).map(Reply::Sync)
        });
    }
    pub fn account_view(&mut self, ctx: &Context, busy: bool) {
        let p = &mut self.account;
        p.poll(ctx, self.steam.as_deref());
        let game = self.status.as_ref().is_some_and(|x| x.game.is_some());
        let now = Instant::now();
        let seen = CHANGES.load(Ordering::Relaxed);
        if seen != p.seen || p.game && !game {
            p.seen = seen;
            p.due = Some(now + Duration::from_millis(850));
        }
        p.game = game;
        let focus = ctx.input(|i| i.focused);
        let refresh = p.refresh.is_none_or(|t| {
            focus && t.elapsed() >= Duration::from_secs(if p.focused { 120 } else { 10 })
        });
        p.focused = focus;
        if !p.token.is_empty()
            && !busy
            && p.pending.is_none()
            && p.view == View::Main
            && p.due.map_or(refresh && !p.paused(), |t| now >= t)
        {
            self.synchronize(ctx, None);
        }
        let p = &mut self.account;
        let incoming = p
            .check
            .as_ref()
            .filter(|x| x.automatic && p.attempted != Some(x.info.backup.revision));
        if let Some(check) = incoming
            && !busy
            && !game
            && p.due.is_none()
            && p.pending.is_none()
            && self.reorder.is_none()
            && self.install_choices.is_none()
            && !self.sound.dirty()
            && !matches!(self.page, crate::Page::ConfigEditor | crate::Page::Autoexec)
            && p.view == View::Main
            && (p.open || ctx.memory(|m| m.top_modal_layer().is_none()))
        {
            let check = check.clone();
            self.apply_account(ctx, check);
            return;
        }
        if !p.open {
            return;
        }
        let (apply, overwrite) = p.dialog(ctx, &self.library, busy, game);
        if let Some(check) = apply {
            self.apply_account(ctx, check);
        } else if overwrite.is_some() {
            self.synchronize(ctx, overwrite);
        }
    }
    fn apply_account(&mut self, ctx: &Context, check: Check) {
        let p = &mut self.account;
        p.open = false;
        p.attempted = Some(check.info.backup.revision);
        p.due = Some(Instant::now());
        p.view = View::Main;
        let (root, l, c, token) = (
            self.root.clone(),
            self.library.clone(),
            ctx.clone(),
            p.token.clone(),
        );
        let presets = self
            .presets
            .entries
            .iter()
            .cloned()
            .map(Preset::Community)
            .collect();
        self.start_transfer(ctx, move |progress| {
            sync::apply(&root, l, &check, presets, &c, &token, &progress)
        });
    }
}

impl Panel {
    fn dialog(&mut self, ctx: &Context, library: &Library, busy: bool, game: bool)
        -> (Option<Check>, Option<sync::Base>)
    {
        let mut apply = None;
        let mut overwrite = None;
        let modal = crate::profile_modal(ctx, "steam account").show(ctx, |ui| {
            crate::profile_modal_size(ui);
            ui.set_width((ctx.content_rect().width() - 72.).clamp(160., 560.));
            ui.set_max_height((ctx.content_rect().height() - 64.).max(100.));
            ui.spacing_mut().item_spacing.y = 8.;
            let p = crate::colors(ui);
            ui.horizontal(|ui| {
                if let Some(photo) = self.photo() {
                    ui.add(egui::Image::new((photo, egui::Vec2::splat(44.))).corner_radius(22));
                }
                let width = (ui.available_width() - 46.).max(40.);
                ui.allocate_ui_with_layout(egui::vec2(width, 44.), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 1.;
                        let name = self.user.as_ref().filter(|_| !self.token.is_empty());
                        if name.is_some() {
                            ui.label(egui::RichText::new("Steam account").size(13.).color(p.muted));
                        }
                        let title = name.map_or("Steam account", |u| &u.name);
                        ui.add(egui::Label::new(crate::title(title, 23.)).truncate()).on_hover_text(title);
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("×").on_hover_text("Close").clicked() {
                        self.open = false;
                    }
                });
            });
            ui.separator();
            let footer = self.pending.is_none() && !self.token.is_empty() && self.view == View::Main;
            let footer_space = if footer {
                if ui.available_width() < 360. { 84. } else { 48. }
            } else { 0. };
            crate::scroll::show(egui::ScrollArea::vertical().id_salt(("account content", &self.view))
                .auto_shrink([false, true])
                .max_height((ui.available_height() - footer_space).max(60.))
                , ui, |ui| {
                    if self.pending.is_some() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(if self.cancel.is_some() { "Finish signing in on Steam in your browser." } else { "Syncing your account" });
                        });
                        return;
                    }
                    if !self.error.is_empty() {
                        ui.colored_label(p.error, &self.error);
                    }
                    if self.token.is_empty() {
                        ui.label("Sign in to sync profiles, online mods, bookmarks, settings and Autoexec.");
                        if ui.add(crate::primary(ui, "Sign in with Steam")).clicked() {
                            self.sign_in(ctx);
                        }
                        return;
                    }
                    if let Some(check) = &self.check {
                        match self.view {
                            View::Main => {
                                if check.action != Action::Current
                                    && let Some(choice) = choose_copy(ui, library, check, busy, game)
                                {
                                    match choice {
                                        CopyChoice::Device => overwrite = Some(check.copies.clone()),
                                        CopyChoice::Cloud => apply = Some(check.clone()),
                                    }
                                    self.open = false;
                                }
                            }
                            View::Delete => {
                                let revision = check.info.backup.revision;
                                ui.label(crate::title("Delete cloud data?", 23.));
                                ui.label("Deleting the cloud copy signs you out. Your local files stay on this device.");
                                ui.horizontal_wrapped(|ui| {
                                    if crate::navigation::back_link(ui, "Back") { self.view = View::Main; }
                                    if ui.add_enabled(!busy, crate::ui_button(ui, "Delete and sign out")).clicked() {
                                        self.run(ctx, move |token| {
                                            let body = serde_json::to_string(&Save { revision, data: None }).unwrap();
                                            auth::request::<Account>("PUT", "data", &token, Some(body)).map(|_| Reply::Deleted)
                                        });
                                    }
                                });
                            }
                        }
                    }
                });
            if footer {
                let can_delete = self.check.as_ref().is_some_and(|c| c.info.backup.data.is_some());
                if self.paused() || !self.error.is_empty() { ui.separator(); }
                let wide = ui.available_width() >= 360.;
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Refresh").clicked() { self.refresh(); }
                    if ui.button("Sign out").clicked() { self.logout(); return; }
                    if can_delete {
                        let mut delete = |ui: &mut egui::Ui| {
                            if ui.button(egui::RichText::new("Delete cloud data").color(p.error)).clicked() {
                                self.view = View::Delete;
                            }
                        };
                        if wide {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), delete);
                        } else { delete(ui); }
                    }
                });
            }
        });
        if modal.should_close() || !self.open {
            self.open = false;
            if self.cancel.take().is_some() {
                self.pending = None;
            }
            self.view = View::Main;
        }
        (apply, overwrite)
    }
}
